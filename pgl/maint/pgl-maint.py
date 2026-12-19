#!/usr/bin/env python3
"""Обслуживание сервера PGL-RUDesk. Запускается от root таймером раз в минуту.

- проверяет службы (systemd + порт), перезапускает упавшую после 3 неудачных проверок подряд;
- если ID-сервер или ретранслятор не поднимается и после перезапусков — перезагружает сервер
  (не чаще раза в 6 часов и не раньше чем через 30 минут после загрузки);
- плановая перезагрузка по расписанию из админки;
- выполняет кнопки админки «Перезапустить службы» / «Перезагрузить сервер».

Настройки и команды пишет веб-служба (без прав root) в INBOX; здесь они только читаются и проверяются.
"""
import datetime as dt
import json
import os
import re
import socket
import subprocess
import time
import urllib.request

STATE_DIR = "/var/lib/pgl-maint"
INBOX = os.path.join(STATE_DIR, "inbox")
STATE = os.path.join(STATE_DIR, "state.json")
STATUS = os.path.join(STATE_DIR, "status.json")

FAILS_TO_RESTART = 3
RESTARTS_TO_REBOOT = 3
RESTART_WINDOW = 3600
AUTO_REBOOT_GAP = 6 * 3600
MIN_UPTIME_FOR_AUTO_REBOOT = 1800
MAX_EVENTS = 100

# (unit, название, проверка, важная служба)
SERVICES = [
    ("pgl-rudesk-hbbs", "ID-сервер (hbbs)", ("tcp", 21116), True),
    ("pgl-rudesk-hbbr", "Ретранслятор (hbbr)", ("tcp", 21117), True),
    ("pgl-rudesk-api", "Кабинет и админка", ("tcp", 21124), False),
    ("pgl-rudesk-mail", "Почта восстановления пароля", ("http", "http://127.0.0.1:21125/api/pgl/health"), False),
    ("nginx", "Сайт (nginx)", ("tcp", 443), False),
]

DEFAULT_CONFIG = {"watchdog": True, "reboot": {"enabled": False, "time": "04:30", "days": [1, 2, 3, 4, 5, 6, 7]}}


def now():
    return int(time.time())


def read_json(path, default, max_size=65536, nofollow=False):
    try:
        flags = os.O_RDONLY | (os.O_NOFOLLOW if nofollow else 0)
        fd = os.open(path, flags)
        with os.fdopen(fd, "rb") as f:
            data = f.read(max_size + 1)
        if len(data) > max_size:
            return default
        return json.loads(data)
    except (OSError, ValueError):
        return default


def write_json(path, obj, mode=0o644):
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(obj, f, ensure_ascii=False)
    os.chmod(tmp, mode)
    os.replace(tmp, path)


def clean_config(raw):
    cfg = json.loads(json.dumps(DEFAULT_CONFIG))
    if not isinstance(raw, dict):
        return cfg
    if isinstance(raw.get("watchdog"), bool):
        cfg["watchdog"] = raw["watchdog"]
    r = raw.get("reboot")
    if isinstance(r, dict):
        if isinstance(r.get("enabled"), bool):
            cfg["reboot"]["enabled"] = r["enabled"]
        t = r.get("time")
        if isinstance(t, str) and re.fullmatch(r"([01]\d|2[0-3]):[0-5]\d", t):
            cfg["reboot"]["time"] = t
        d = r.get("days")
        if isinstance(d, list) and all(isinstance(x, int) and 1 <= x <= 7 for x in d):
            cfg["reboot"]["days"] = sorted(set(d))
    return cfg


def unit_exists(unit):
    r = subprocess.run(["systemctl", "cat", unit], capture_output=True)
    return r.returncode == 0


def is_active(unit):
    r = subprocess.run(["systemctl", "is-active", unit], capture_output=True, text=True)
    return r.stdout.strip() == "active"


def probe(check):
    kind, target = check
    try:
        if kind == "tcp":
            with socket.create_connection(("127.0.0.1", target), timeout=3):
                return True
        if kind == "http":
            with urllib.request.urlopen(target, timeout=5) as r:
                return r.status < 500
    except Exception:  # noqa: BLE001
        return False
    return False


def systemctl(*args):
    r = subprocess.run(["systemctl", *args], capture_output=True, text=True)
    return r.returncode == 0, (r.stderr or r.stdout).strip()[:300]


def boot_id():
    try:
        with open("/proc/sys/kernel/random/boot_id") as f:
            return f.read().strip()
    except OSError:
        return ""


def uptime():
    try:
        with open("/proc/uptime") as f:
            return int(float(f.read().split()[0]))
    except OSError:
        return 0


def meminfo():
    out = {}
    try:
        with open("/proc/meminfo") as f:
            for line in f:
                k, v = line.split(":", 1)
                out[k] = int(v.split()[0]) * 1024
    except OSError:
        pass
    return out


def next_reboot(cfg, base):
    r = cfg["reboot"]
    if not r["enabled"] or not r["days"]:
        return None
    hh, mm = map(int, r["time"].split(":"))
    for i in range(0, 8):
        day = base + dt.timedelta(days=i)
        cand = day.replace(hour=hh, minute=mm, second=0, microsecond=0)
        if cand.isoweekday() in r["days"] and cand > base:
            return cand
    return None


class Agent:
    def __init__(self):
        self.state = read_json(STATE, {})
        self.state.setdefault("fails", {})
        self.state.setdefault("restarts", {})
        self.state.setdefault("events", [])
        self.events = self.state["events"]

    def event(self, level, text):
        self.events.append({"t": now(), "level": level, "text": text})
        del self.events[:-MAX_EVENTS]
        print(f"[{level}] {text}", flush=True)

    def reboot(self, reason, kind):
        self.state["pending_reboot"] = {"t": now(), "reason": reason, "kind": kind}
        if kind == "auto":
            self.state["last_auto_reboot"] = now()
        self.event("warn", f"Перезагрузка сервера: {reason}")
        self.save()
        subprocess.Popen(["systemctl", "reboot"])

    def note_boot(self):
        bid = boot_id()
        if bid and self.state.get("boot_id") != bid:
            if self.state.get("boot_id"):
                pend = self.state.pop("pending_reboot", None)
                if pend:
                    self.event("info", f"Сервер загрузился после перезагрузки ({pend.get('reason', '')})")
                else:
                    self.event("warn", "Сервер загрузился после перезагрузки, которую не запускала автоматика "
                                       "(перезагрузка хостингом, сбой питания или вручную)")
            self.state["boot_id"] = bid

    def handle_request(self):
        path = os.path.join(INBOX, "request.json")
        if os.path.islink(path):
            os.unlink(path)
            return False
        req = read_json(path, None, max_size=4096, nofollow=True)
        if req is None:
            return False
        try:
            os.unlink(path)
        except OSError:
            pass
        if not isinstance(req, dict) or not isinstance(req.get("t"), int) or now() - req["t"] > 600:
            return False
        who = str(req.get("by", ""))[:64]
        action = req.get("action")
        if action == "restart":
            self.event("info", f"Перезапуск служб из админки ({who})")
            for unit, title, _, _ in SERVICES:
                if unit_exists(unit):
                    ok, err = systemctl("restart", unit)
                    if not ok:
                        self.event("error", f"{title}: не перезапустилась — {err}")
            return False
        if action == "reboot":
            self.reboot(f"кнопка в админке ({who})", "manual")
            return True
        return False

    def scheduled(self, cfg, local):
        r = cfg["reboot"]
        if not r["enabled"] or local.isoweekday() not in r["days"]:
            return False
        if local.strftime("%H:%M") != r["time"]:
            return False
        key = local.strftime("%Y-%m-%d")
        if self.state.get("last_scheduled") == key:
            return False
        if uptime() < 600:
            return False
        self.state["last_scheduled"] = key
        self.reboot(f"по расписанию в {r['time']}", "scheduled")
        return True

    def check_services(self, cfg):
        rows = []
        core_down = []
        for unit, title, check, core in SERVICES:
            if not unit_exists(unit):
                continue
            active = is_active(unit)
            port_ok = probe(check) if active else False
            healthy = active and port_ok
            fails = 0 if healthy else self.state["fails"].get(unit, 0) + 1
            hist = [t for t in self.state["restarts"].get(unit, []) if now() - t < RESTART_WINDOW]
            if not healthy and fails == 1:
                self.event("warn", f"{title}: не отвечает" if active else f"{title}: служба остановлена")
            if healthy and self.state["fails"].get(unit, 0) >= 1:
                self.event("info", f"{title}: снова работает")
            if not healthy and cfg["watchdog"] and fails >= FAILS_TO_RESTART:
                ok, err = systemctl("restart", unit)
                hist.append(now())
                self.event("warn" if ok else "error",
                           f"{title}: перезапущена автоматикой" + ("" if ok else f" — ошибка: {err}"))
                fails = 0
                if core and len(hist) >= RESTARTS_TO_REBOOT:
                    core_down.append(title)
            self.state["fails"][unit] = fails
            self.state["restarts"][unit] = hist
            rows.append({"unit": unit, "title": title, "active": active, "ok": healthy, "core": core,
                         "restarts_hour": len(hist)})
        return rows, core_down

    def auto_reboot(self, cfg, core_down):
        if not cfg["watchdog"] or not core_down:
            return False
        if uptime() < MIN_UPTIME_FOR_AUTO_REBOOT:
            return False
        if now() - self.state.get("last_auto_reboot", 0) < AUTO_REBOOT_GAP:
            self.event("error", f"{', '.join(core_down)}: не поднимается после перезапусков, "
                                "автоперезагрузка уже была меньше 6 часов назад")
            return False
        for unit, _, _, core in SERVICES:
            if core:
                self.state["restarts"][unit] = []
        self.reboot(f"{', '.join(core_down)} не поднимается после {RESTARTS_TO_REBOOT} перезапусков", "auto")
        return True

    def write_status(self, cfg, rows, local):
        mem = meminfo()
        st = os.statvfs("/")
        try:
            load = os.getloadavg()
        except OSError:
            load = (0, 0, 0)
        nxt = next_reboot(cfg, local)
        write_json(STATUS, {
            "checked": now(),
            "server_time": local.strftime("%Y-%m-%d %H:%M"),
            "tz": local.strftime("%Z") or "UTC",
            "uptime": uptime(),
            "load": [round(x, 2) for x in load],
            "cpus": os.cpu_count() or 1,
            "mem_total": mem.get("MemTotal", 0),
            "mem_avail": mem.get("MemAvailable", 0),
            "disk_total": st.f_blocks * st.f_frsize,
            "disk_free": st.f_bavail * st.f_frsize,
            "services": rows,
            "next_reboot": nxt.strftime("%Y-%m-%d %H:%M") if nxt else None,
            "config": cfg,
            "events": self.events[-50:][::-1],
        })

    def save(self):
        write_json(STATE, self.state, mode=0o600)

    def run(self):
        self.note_boot()
        cfg = clean_config(read_json(os.path.join(INBOX, "config.json"), None, nofollow=True))
        if self.handle_request():
            return
        local = dt.datetime.now().astimezone()
        if self.scheduled(cfg, local):
            return
        rows, core_down = self.check_services(cfg)
        if self.auto_reboot(cfg, core_down):
            return
        self.write_status(cfg, rows, local)
        self.save()


if __name__ == "__main__":
    os.makedirs(STATE_DIR, exist_ok=True)
    Agent().run()

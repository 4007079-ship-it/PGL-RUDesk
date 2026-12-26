"""Пробуждение компьютеров из админки (Wake-on-LAN).

Компьютеры с PGL-RUDesk раз в 30 секунд сообщают сюда свои MAC-адреса (poll). Админ выбирает
компьютер и нажимает «Разбудить» (wake): задание отдаётся компьютерам, которые выходят в интернет
с того же внешнего IP, что и спящий, и они рассылают «волшебный пакет» в свою сеть.
"""
import json
import os
import re
import threading
import time
import urllib.parse
import urllib.request

ONLINE_SEC = 90
JOB_TTL = 180
MAX_MACS = 8
ID_RE = re.compile(r"[0-9A-Za-z_-]{3,32}")
MAC_RE = re.compile(r"[0-9a-f]{2}(:[0-9a-f]{2}){5}")

_lock = threading.Lock()
_macs = {}    # id -> {"macs": [...], "ip": str, "t": int}  (t: последний опрос самого компьютера)
_jobs = {}    # id -> {"macs": [...], "ip": str, "t": int, "by": str, "helpers": [id, ...]}
_store_path = None
_saved_at = 0


def init(state_dir):
    global _store_path
    _store_path = os.path.join(state_dir, "wol.json")
    try:
        with open(_store_path, encoding="utf-8") as f:
            data = json.load(f)
        for k, v in (data.get("macs") or {}).items():
            if ID_RE.fullmatch(k) and isinstance(v, dict):
                _macs[k] = {"macs": clean_macs(v.get("macs")), "ip": str(v.get("ip") or "")[:64],
                            "t": int(v.get("t") or 0)}
    except (OSError, ValueError, TypeError):
        pass


def _save(force=False):
    global _saved_at
    now = time.time()
    if not _store_path or (not force and now - _saved_at < 60):
        return
    _saved_at = now
    tmp = _store_path + ".tmp"
    try:
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump({"macs": _macs}, f)
        os.replace(tmp, _store_path)
    except OSError:
        pass


def clean_macs(macs):
    out = []
    for m in macs if isinstance(macs, list) else []:
        m = str(m).strip().lower().replace("-", ":")
        if MAC_RE.fullmatch(m) and m != "00:00:00:00:00:00" and m not in out:
            out.append(m)
    return out[:MAX_MACS]


def poll(data, ip):
    """Опрос от компьютера: запомнить его MAC и отдать MAC тех, кого надо разбудить в его сети."""
    pid = str(data.get("id") or "") if isinstance(data, dict) else ""
    if not ID_RE.fullmatch(pid) or not ip:
        return None
    macs = clean_macs(data.get("macs"))
    now = int(time.time())
    wake = []
    with _lock:
        changed = _macs.get(pid, {}).get("macs") != macs or _macs.get(pid, {}).get("ip") != ip
        if macs:
            _macs[pid] = {"macs": macs, "ip": ip, "t": now}
        for tid, job in list(_jobs.items()):
            if now - job["t"] > JOB_TTL:
                del _jobs[tid]
                continue
            if tid == pid:
                job["woke"] = now
                continue
            if job["ip"] == ip and pid not in job["helpers"]:
                job["helpers"].append(pid)
                wake += [m for m in job["macs"] if m not in wake]
        _save(force=changed)
    return {"code": 0, "wake": wake}


def _peers(token, api_url):
    url = api_url + "/api/admin/peer/list?" + urllib.parse.urlencode({"page": 1, "page_size": 2000})
    req = urllib.request.Request(url, headers={"api-token": token})
    with urllib.request.urlopen(req, timeout=15) as r:
        d = json.loads(r.read())
    if d.get("code") != 0:
        raise RuntimeError(d.get("message") or "peer list failed")
    return (d.get("data") or {}).get("list") or []


def devices(token, api_url):
    now = int(time.time())
    peers = _peers(token, api_url)
    with _lock:
        polled = {k: dict(v) for k, v in _macs.items()}
        jobs = {k: dict(v) for k, v in _jobs.items() if now - v["t"] <= JOB_TTL}
    out = []
    for p in peers:
        pid = str(p.get("id") or "")
        if not pid:
            continue
        mine = polled.get(pid) or {}
        ip = mine.get("ip") or str(p.get("last_online_ip") or "")
        last = max(int(p.get("last_online_time") or 0), int(mine.get("t") or 0))
        helpers = [k for k, v in polled.items()
                   if k != pid and v.get("ip") == ip and now - int(v.get("t") or 0) <= ONLINE_SEC]
        job = jobs.get(pid)
        out.append({
            "id": pid,
            "hostname": p.get("hostname") or "",
            "alias": p.get("alias") or "",
            "username": p.get("username") or "",
            "os": p.get("os") or "",
            "version": p.get("version") or "",
            "ip": ip,
            "last": last,
            "online": now - last <= ONLINE_SEC,
            "macs": mine.get("macs") or [],
            "helpers": len(helpers),
            "job": {"t": job["t"], "by": job["by"], "helpers": len(job["helpers"]),
                    "woke": job.get("woke")} if job else None,
        })
    out.sort(key=lambda d: (not d["online"], d["ip"], (d["alias"] or d["hostname"]).lower()))
    return {"now": now, "devices": out}


def wake(data, who, token, api_url):
    tid = str(data.get("id") or "") if isinstance(data, dict) else ""
    if not ID_RE.fullmatch(tid):
        return 400, {"code": 1, "message": "Неверный ID"}
    with _lock:
        mine = dict(_macs.get(tid) or {})
    if not mine.get("macs"):
        return 400, {"code": 1, "message": "MAC-адрес компьютера неизвестен: он ещё ни разу не выходил "
                                           "на связь с новой версией PGL-RUDesk"}
    ip = mine.get("ip") or ""
    if not ip:
        for p in _peers(token, api_url):
            if str(p.get("id")) == tid:
                ip = str(p.get("last_online_ip") or "")
    now = int(time.time())
    with _lock:
        helpers = [k for k, v in _macs.items()
                   if k != tid and v.get("ip") == ip and now - int(v.get("t") or 0) <= ONLINE_SEC]
        _jobs[tid] = {"macs": mine["macs"], "ip": ip, "t": now, "by": who, "helpers": []}
    return 200, {"code": 0, "data": {"helpers": len(helpers)}}

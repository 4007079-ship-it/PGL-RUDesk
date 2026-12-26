#!/usr/bin/env python3
"""Веб-часть раздела «Сервер» в админке PGL-RUDesk (работает без прав root).

  GET  /api/pgl/maint/health
  GET  /api/pgl/maint/status            (заголовок api-token админа)
  POST /api/pgl/maint/config  {...}     (заголовок api-token админа)
  POST /api/pgl/maint/action  {"action": "restart"|"reboot"}

Настройки и команды кладутся в папку inbox; применяет их служба pgl-maint (root) раз в минуту.

Пробуждение компьютеров (pgl_wol.py):
  POST /api/pgl/maint/wol/poll    {"id", "macs"}  (опрос от PGL-RUDesk, без входа)
  GET  /api/pgl/maint/wol/devices                 (api-token админа)
  POST /api/pgl/maint/wol/wake    {"id"}          (api-token админа)
"""
import json
import os
import re
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pgl_wol

LISTEN = os.environ.get("PGL_MAINT_LISTEN", "127.0.0.1:21126")
API_URL = os.environ.get("PGL_API_INTERNAL", "http://127.0.0.1:21124")
STATE_DIR = "/var/lib/pgl-maint"
INBOX = os.path.join(STATE_DIR, "inbox")
DEFAULT_CONFIG = {"watchdog": True, "reboot": {"enabled": False, "time": "04:30", "days": [1, 2, 3, 4, 5, 6, 7]}}


def current_admin(token):
    if not token:
        return None
    req = urllib.request.Request(API_URL + "/api/admin/user/current", headers={"api-token": token})
    try:
        with urllib.request.urlopen(req, timeout=10) as r:
            d = json.loads(r.read())
    except Exception:  # noqa: BLE001
        return None
    data = d.get("data") or {}
    if d.get("code") == 0 and "*" in (data.get("route_names") or []):
        return str(data.get("username") or "admin")[:64]
    return None


def read_json(path, default):
    try:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return default


def write_inbox(name, obj):
    path = os.path.join(INBOX, name)
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(obj, f, ensure_ascii=False)
    os.replace(tmp, path)


def valid_config(data):
    if not isinstance(data, dict) or not isinstance(data.get("watchdog"), bool):
        return None
    r = data.get("reboot")
    if not isinstance(r, dict) or not isinstance(r.get("enabled"), bool):
        return None
    t, days = r.get("time"), r.get("days")
    if not isinstance(t, str) or not re.fullmatch(r"([01]\d|2[0-3]):[0-5]\d", t):
        return None
    if not isinstance(days, list) or not all(isinstance(x, int) and 1 <= x <= 7 for x in days):
        return None
    if r["enabled"] and not days:
        return None
    return {"watchdog": data["watchdog"], "reboot": {"enabled": r["enabled"], "time": t, "days": sorted(set(days))}}


class Handler(BaseHTTPRequestHandler):
    server_version = "pgl-maint"

    def _send(self, status, obj):
        body = json.dumps(obj, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _deny(self):
        self._send(403, {"code": 403, "message": "Только для администратора"})

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path == "/api/pgl/maint/health":
            return self._send(200, {"code": 0})
        if path == "/api/pgl/maint/status":
            if not current_admin(self.headers.get("api-token", "")):
                return self._deny()
            st = read_json(os.path.join(STATE_DIR, "status.json"), {})
            st["config"] = (valid_config(read_json(os.path.join(INBOX, "config.json"), None))
                            or st.get("config") or DEFAULT_CONFIG)
            st["pending"] = read_json(os.path.join(INBOX, "request.json"), None)
            st["now"] = int(time.time())
            return self._send(200, {"code": 0, "data": st})
        if path == "/api/pgl/maint/wol/devices":
            return self._wol_devices()
        self._send(404, {"code": 404, "message": "not found"})

    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0)
        if n > 4096:
            return self._send(413, {"code": 1, "message": "too large"})
        try:
            data = json.loads(self.rfile.read(n) or b"{}")
        except ValueError:
            return self._send(400, {"code": 1, "message": "Неверный запрос"})
        path = self.path.split("?", 1)[0]
        if path.startswith("/api/pgl/maint/wol/"):
            return self._wol_post(path, data)
        if path not in ("/api/pgl/maint/config", "/api/pgl/maint/action"):
            return self._send(404, {"code": 404, "message": "not found"})
        who = current_admin(self.headers.get("api-token", ""))
        if not who:
            return self._deny()
        if path == "/api/pgl/maint/config":
            cfg = valid_config(data)
            if cfg is None:
                return self._send(400, {"code": 1, "message": "Неверные настройки"})
            write_inbox("config.json", cfg)
            return self._send(200, {"code": 0, "data": cfg})
        action = data.get("action") if isinstance(data, dict) else None
        if action not in ("restart", "reboot"):
            return self._send(400, {"code": 1, "message": "Неизвестное действие"})
        write_inbox("request.json", {"action": action, "by": who, "t": int(time.time())})
        return self._send(200, {"code": 0})

    def _wol_devices(self):
        token = self.headers.get("api-token", "")
        if not current_admin(token):
            return self._deny()
        try:
            return self._send(200, {"code": 0, "data": pgl_wol.devices(token, API_URL)})
        except Exception:  # noqa: BLE001
            return self._send(502, {"code": 1, "message": "Не удалось получить список устройств"})

    def _wol_post(self, path, data):
        if path == "/api/pgl/maint/wol/poll":
            reply = pgl_wol.poll(data, self.headers.get("X-Real-IP", "")[:64])
            return self._send(200, reply) if reply else self._send(400, {"code": 1, "message": "bad request"})
        if path != "/api/pgl/maint/wol/wake":
            return self._send(404, {"code": 404, "message": "not found"})
        token = self.headers.get("api-token", "")
        who = current_admin(token)
        if not who:
            return self._deny()
        try:
            status, reply = pgl_wol.wake(data, who, token, API_URL)
        except Exception:  # noqa: BLE001
            return self._send(502, {"code": 1, "message": "Не удалось получить список устройств"})
        return self._send(status, reply)

    def log_message(self, *a):
        pass


def main():
    host, port = LISTEN.rsplit(":", 1)
    pgl_wol.init(INBOX)
    ThreadingHTTPServer((host, int(port)), Handler).serve_forever()


if __name__ == "__main__":
    main()

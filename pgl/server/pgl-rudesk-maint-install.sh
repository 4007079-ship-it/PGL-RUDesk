#!/usr/bin/env bash
# =====================================================================
#  Раздел «Сервер» в админке PGL-RUDesk: автоперезапуск служб при сбое,
#  плановая перезагрузка по расписанию и кнопки «Перезапустить службы» /
#  «Перезагрузить сервер». Ubuntu / Debian.
#
#  Нужен уже установленный сервер аккаунтов (pgl-rudesk-api-install.sh).
#  Запуск:  bash pgl-rudesk-maint-install.sh
#  Повторный запуск = обновление (настройки и журнал сохраняются).
#  После переустановки сервера аккаунтов запустите этот скрипт ещё раз,
#  чтобы вернуть кнопку «Сервер» в админку.
# =====================================================================
set -euo pipefail

MAINT_DIR="/opt/pgl-maint"
STATE_DIR="/var/lib/pgl-maint"
API_DIR="/opt/pgl-rudesk-api"
SVC_USER="pgl-maint"
PORT=21126

green() { echo -e "\e[32m$*\e[0m"; }
red()   { echo -e "\e[31m$*\e[0m"; }

[[ $EUID -eq 0 ]] || { red "Запустите от root:  bash $0"; exit 1; }
[[ -f "$API_DIR/resources/admin/index.html" ]] || { red "Не найден сервер аккаунтов ($API_DIR) — сначала pgl-rudesk-api-install.sh"; exit 1; }
command -v python3 >/dev/null || DEBIAN_FRONTEND=noninteractive apt-get install -y -qq python3 >/dev/null

green "==> Файлы"
install -d "$MAINT_DIR"
echo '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' | base64 -d | tar -xz -C "$MAINT_DIR"
chown -R root:root "$MAINT_DIR"; chmod 755 "$MAINT_DIR"; chmod 644 "$MAINT_DIR"/*
cp "$MAINT_DIR/pgl-server.html" "$API_DIR/resources/admin/pgl-server.html"

id "$SVC_USER" >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin "$SVC_USER"
install -d -o root -g root -m 755 "$STATE_DIR"
install -d -o "$SVC_USER" -g "$SVC_USER" -m 750 "$STATE_DIR/inbox"

green "==> Службы"
cat > /etc/systemd/system/pgl-maint.service <<EOF
[Unit]
Description=PGL-RUDesk server checks (auto restart, scheduled reboot)

[Service]
Type=oneshot
ExecStart=/usr/bin/python3 ${MAINT_DIR}/pgl-maint.py
TimeoutStartSec=120
EOF

cat > /etc/systemd/system/pgl-maint.timer <<EOF
[Unit]
Description=PGL-RUDesk server checks every minute

[Timer]
OnBootSec=60
OnCalendar=*-*-* *:*:00
AccuracySec=5s

[Install]
WantedBy=timers.target
EOF

cat > /etc/systemd/system/pgl-maint-web.service <<EOF
[Unit]
Description=PGL-RUDesk admin «Server» page backend
After=network-online.target pgl-rudesk-api.service

[Service]
User=${SVC_USER}
Environment=PGL_MAINT_LISTEN=127.0.0.1:${PORT}
Environment=PGL_API_INTERNAL=http://127.0.0.1:21124
ExecStart=/usr/bin/python3 ${MAINT_DIR}/pgl-maint-web.py
Restart=always
RestartSec=5
NoNewPrivileges=yes
ProtectSystem=strict
ReadWritePaths=${STATE_DIR}/inbox
ProtectHome=yes
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
EOF

mkdir -p /etc/systemd/system/nginx.service.d
cat > /etc/systemd/system/nginx.service.d/pgl-restart.conf <<EOF
[Service]
Restart=on-failure
RestartSec=5
EOF

systemctl daemon-reload
systemctl enable --now pgl-maint.timer >/dev/null
systemctl enable pgl-maint-web >/dev/null
systemctl restart pgl-maint-web

green "==> Маршрут /api/pgl/maint/ в nginx"
python3 - <<'PYNGINX'
from pathlib import Path
loc = ("    location /api/pgl/maint/ {\n"
       "        proxy_pass http://127.0.0.1:21126;\n"
       "        proxy_set_header Host $host;\n"
       "        proxy_set_header X-Real-IP $remote_addr;\n"
       "    }\n")
for name in ["pgl-rudesk", "pgl-rudesk-api"]:
    p = Path("/etc/nginx/sites-available") / name
    if not p.is_file():
        continue
    s = p.read_text()
    if "location /api/pgl/maint/" in s:
        continue
    anchor = "    location /_admin { return 404; }\n"
    if anchor in s:
        p.write_text(s.replace(anchor, anchor + loc))
        print("  добавлено в", p)
PYNGINX
nginx -t -q && systemctl reload nginx

green "==> Кнопка «Сервер» в админке"
python3 - "$API_DIR/resources/admin/index.html" <<'PYBTN'
import re, sys
from pathlib import Path
p = Path(sys.argv[1])
s = p.read_text(encoding="utf-8")
s = re.sub(r'\s*<script id="pgl-maint-js">.*?</script>', "", s, flags=re.S)
js = ("(function(){function add(){var h=document.querySelector('.app-header');"
      "if(!h||document.getElementById('pgl-maint-btn'))return;var a=document.createElement('a');"
      "a.id='pgl-maint-btn';a.href='./pgl-server.html';a.textContent='\\u2699 \\u0421\\u0435\\u0440\\u0432\\u0435\\u0440';"
      "a.style.cssText='display:inline-flex;align-items:center;align-self:center;height:30px;line-height:30px;"
      "margin-right:12px;color:#f64af6;text-decoration:none;font-weight:600;border:1px solid #f64af6;"
      "border-radius:8px;padding:0 12px;font-size:14px;white-space:nowrap';"
      "var r=h.lastElementChild;r.insertBefore(a,r.firstChild)}"
      "fetch('/api/pgl/maint/health').then(function(r){if(r.ok){add();setInterval(add,1000)}}).catch(function(){})})();")
s = s.replace("</head>", f'  <script id="pgl-maint-js">{js}</script>\n  </head>', 1)
p.write_text(s, encoding="utf-8")
PYBTN

green "==> Проверка"
systemctl start pgl-maint.service
for _ in $(seq 1 15); do
  curl -fs -o /dev/null "http://127.0.0.1:${PORT}/api/pgl/maint/health" && break; sleep 1
done
if curl -fs -o /dev/null "http://127.0.0.1:${PORT}/api/pgl/maint/health" && [[ -s "$STATE_DIR/status.json" ]]; then
  green "  Всё работает"
else
  red "  Что-то не запустилось. Логи:  journalctl -u pgl-maint -u pgl-maint-web -n 50"; exit 1
fi

echo
green "================================================================"
green "  Раздел «Сервер» установлен"
green "================================================================"
echo "  Админка → кнопка «Сервер» в шапке"
echo "  Автоперезапуск служб при сбое: включён"
echo "  Плановая перезагрузка: выключена (включается в админке)"
echo "  Логи: journalctl -u pgl-maint -f"
green "================================================================"

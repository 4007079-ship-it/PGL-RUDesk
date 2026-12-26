#!/usr/bin/env bash
# =====================================================================
#  Раздел «Сервер» в админке PGL-RUDesk: автоперезапуск служб при сбое,
#  плановая перезагрузка по расписанию и кнопки «Перезапустить службы» /
#  «Перезагрузить сервер». Раздел «Устройства»: список всех компьютеров
#  сервера и пробуждение по сети (Wake-on-LAN). Ubuntu / Debian.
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
echo '__PAYLOAD__' | base64 -d | tar -xz -C "$MAINT_DIR"
chown -R root:root "$MAINT_DIR"; chmod 755 "$MAINT_DIR"; chmod 644 "$MAINT_DIR"/*
cp "$MAINT_DIR/pgl-server.html" "$API_DIR/resources/admin/pgl-server.html"
cp "$MAINT_DIR/pgl-wol.html" "$API_DIR/resources/admin/pgl-wol.html"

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
      "var r=h.lastElementChild;r.insertBefore(a,r.firstChild);"
      "var w=a.cloneNode();w.id='pgl-wol-btn';w.href='./pgl-wol.html';w.textContent='\\u23FB \\u0423\\u0441\\u0442\\u0440\\u043e\\u0439\\u0441\\u0442\\u0432\\u0430';"
      "r.insertBefore(w,a)}"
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
echo "  Админка → кнопки «Устройства» и «Сервер» в шапке"
echo "  Автоперезапуск служб при сбое: включён"
echo "  Плановая перезагрузка: выключена (включается в админке)"
echo "  Логи: journalctl -u pgl-maint -f"
green "================================================================"

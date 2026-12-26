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
echo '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' | base64 -d | tar -xz -C "$MAINT_DIR"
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

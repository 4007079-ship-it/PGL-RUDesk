## Что нового — 4 декабря 2026

- **Вход в кабинет больше не ломает подключение.** Раньше после входа любое подключение падало с ошибкой «Failed to secure tcp: deadline has elapsed». Теперь подключение работает и с входом, и без него.
- **Mac на Apple M1–M4 снова обновляется.** GitHub перестал выдавать машины с macOS 14, на которых шла эта сборка, поэтому версия для Apple M застряла на октябрьской. Теперь она собирается на macOS 15 и получает все новые функции, включая режим приложения и доступ ИИ.

## 30 ноября 2026

### Режим приложения
Подключайтесь не ко всему рабочему столу, а к окну одной программы.

- В сеансе: меню **⚡ → «Режим приложения»** → выберите окно в списке.
- Передаётся только это окно, поэтому отклик при наборе текста быстрее, а трафика меньше.
- При выборе окна сами включаются «Оптимизировать время отклика» и кодек VP8. **«Весь рабочий стол»** возвращает прежние настройки.
- Окно можно двигать и менять его размер: картинка подстраивается за секунду.
- Работает при подключении к компьютерам с **Windows** и **Linux (X11)**.
- Обновить нужно обе стороны: и компьютер, к которому подключаетесь, и тот, с которого.

### Доступ ИИ-ассистента к терминалу (MCP)
- Новый режим `pgl-rudesk --mcp`. Claude Desktop, Claude Code и другие MCP-клиенты открывают терминал удалённого компьютера через обычное зашифрованное соединение и выполняют команды.
- Удалённый компьютер может быть на Windows (PowerShell или cmd), Linux или macOS.
- На каждом устройстве есть галочка **Настройки → Безопасность → Разрешения → «Разрешить доступ ИИ к терминалу»**. **По умолчанию она выключена**: без неё ИИ не пустят даже с верным паролем, а обычный терминал для людей работает как раньше.
- Сеанс ИИ подписан «[AI]» в окне подключений.
- Как подключить — в [pgl/MCP.md](https://github.com/4007079-ship-it/PGL-RUDesk/blob/master/pgl/MCP.md).

### Сайт
- На [pgl-rudesk.ddns.info](https://pgl-rudesk.ddns.info/) для macOS теперь отдельные кнопки: **Apple M1–M4** и **Intel**, плюс подсказка, как узнать процессор.

### Известные ограничения
- Режим приложения: диалоги программы за пределами её окна не видны. Если к компьютеру подключены несколько человек, режим у всех общий.
- На Linux с Wayland режим приложения недоступен, нужен X11.

## Скачать
| Система | Файл |
|---|---|
| Windows | [PGL-RUDesk-x86_64.exe](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-x86_64.exe) · [.msi](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-x86_64.msi) |
| Android | [PGL-RUDesk-universal.apk](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-universal.apk) |
| Linux (Ubuntu / Debian) | [PGL-RUDesk-x86_64.deb](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-x86_64.deb) |
| Linux (Fedora / RHEL) | [PGL-RUDesk.x86_64.rpm](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk.x86_64.rpm) |
| macOS (Intel) | [PGL-RUDesk-x86_64.dmg](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-x86_64.dmg) |
| macOS (Apple M1–M4) | [PGL-RUDesk-aarch64.dmg](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-aarch64.dmg) |

Остальные файлы (ARM, .rpm, AppImage, Flatpak) — ниже в списке.

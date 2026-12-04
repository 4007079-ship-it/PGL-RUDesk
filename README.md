<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="pgl/banner-dark.png">
    <img src="pgl/banner-light.png" alt="PGL-RUDesk" height="96">
  </picture><br><br>
  Удалённый доступ к компьютерам и телефонам через собственный сервер
</p>

## Возможности

- Управление компьютером и телефоном на расстоянии: экран, мышь, клавиатура, буфер обмена
- Передача файлов в обе стороны
- Сквозное шифрование соединения
- Свой сервер подключений — данные не проходят через чужие сервисы
- Прямое подключение по IP в локальной сети, без сервера
- **Режим приложения**: подключение к окну одной программы вместо всего рабочего стола (Windows и Linux X11)
- **Доступ ИИ-ассистента к терминалу** через MCP (`pgl-rudesk --mcp`), с отдельным разрешением на каждом устройстве — [подробнее](pgl/MCP.md)
- Тёмная тема по умолчанию

## Что нового

**4 декабря 2026**
- Вход в кабинет больше не ломает подключение (ошибка «Failed to secure tcp: deadline has elapsed»).
- Mac на Apple M1–M4 снова получает обновления.

**30 ноября 2026**
- Режим приложения: в сеансе **⚡ → «Режим приложения»** → выберите окно. Передаётся только оно, поэтому отклик быстрее; качество «Оптимизировать время отклика» и кодек VP8 включаются сами.
- Доступ ИИ к терминалу (MCP) и галочка **«Разрешить доступ ИИ к терминалу»** в настройках безопасности. По умолчанию выключена.
- На сайте — отдельные загрузки macOS для Apple M и Intel.

Полный список изменений — в [описании релиза](https://github.com/4007079-ship-it/PGL-RUDesk/releases/tag/pgl-rudesk) и в [pgl/RELEASE_NOTES.md](pgl/RELEASE_NOTES.md).

## Скачать

| Система | Скачать |
|---|---|
| Windows | [PGL-RUDesk-x86_64.exe](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-x86_64.exe) · [.msi](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-x86_64.msi) |
| Android | [PGL-RUDesk-universal.apk](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-universal.apk) |
| Linux (Ubuntu / Debian) | [PGL-RUDesk-x86_64.deb](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-x86_64.deb) |
| Linux (Fedora / RHEL) | [PGL-RUDesk.x86_64.rpm](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk.x86_64.rpm) |
| macOS (Apple M1–M4) | [PGL-RUDesk-aarch64.dmg](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-aarch64.dmg) |
| macOS (Intel) | [PGL-RUDesk-x86_64.dmg](https://github.com/4007079-ship-it/PGL-RUDesk/releases/download/pgl-rudesk/PGL-RUDesk-x86_64.dmg) |

Все файлы, включая версии для ARM, — в разделе [Releases](https://github.com/4007079-ship-it/PGL-RUDesk/releases/tag/pgl-rudesk).

macOS: при первом запуске откройте Системные настройки → Конфиденциальность и безопасность → «Всё равно открыть».

## Сервер

Клиент уже настроен на сервер PGL-RUDesk, после установки ничего вписывать не нужно.
При переезде на другой сервер адрес и ключ меняются в настройках: **Настройки → Сеть → ID/Relay сервер**.

## Сборка

Вкладка **Actions** → **PGL-RUDesk Build** → **Run workflow**. Сборка всех платформ занимает 1–2 часа.

Все изменения внешнего вида (название, иконки, цвета, окно «О программе») собраны в папке `pgl/`.
После обновления исходного кода их можно применить заново:

```bash
python3 pgl/pgl-rebrand.py
```

## Автор

<img src="pgl/avatar.png" alt="SMV" width="96" align="left">

**SMV**<br>
[4007079@gmail.com](mailto:4007079@gmail.com)<br>
[github.com/4007079-ship-it](https://github.com/4007079-ship-it)

<br clear="left">

## Лицензия

Распространяется под лицензией **GNU AGPL-3.0** (файл `LICENCE`).
Основан на открытом проекте RustDesk © Purslane Tech Pte. Ltd.

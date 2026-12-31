# Zapret UI

VPN-подобная GUI-оболочка для [Flowseal/zapret-discord-youtube](https://github.com/Flowseal/zapret-discord-youtube) (MIT).
Приложение выглядит как современный VPN-клиент, но вместо серверов — стратегии обхода DPI
(`general*.bat`), а «Подключиться» устанавливает и запускает Windows-службу `zapret` ровно так же,
как оригинальный `service.bat`. Сам обход выполняет `winws2.exe` в службе (LocalSystem) и
продолжается после закрытия GUI — приложение только пульт управления.

## Возможности

- Большая кнопка-«питание» с анимацией состояний: Отключено / Подключение / Защищено / Ошибка.
- Экран «Стратегии»: поиск, теги из имён файлов, избранное, бейджи результатов тестов,
  закреплённый «⚡ Авто — умный подбор».
- Служба создаётся с именем `zapret`, `binPath` и значение реестра
  `HKLM\System\CurrentControlSet\Services\zapret\zapret-discord-youtube` полностью совместимы
  с оригинальным `service.bat` (инструменты взаимозаменяемы).
- Смена стратегии — одна транзакция stop → delete → create → start через один helper.
- Привилегированный helper постоянный (`--broker`): запускается один раз за сессию приложения
  с одним UAC-запросом и дальше обслуживает все операции (подключение, тесты, диагностика,
  обновления) без повторных запросов.
- Нативный тестер на Rust: запускает `winws2.exe` дочерним процессом через helper, проверяет
  цели из `utils\targets.txt` (HTTPS/TLS + ICMP ping), кэширует результаты per-стратегия.
  Стратегия считается рабочей, если ответила хотя бы половина HTTPS-целей: неудачные пробы
  повторяются, а единичный сброс/нерезолвящийся хост больше не помечает стратегию как
  нерабочую. Вердикты старого кэша пересчитываются автоматически. Хосты целей резолвятся через
  DNS-over-HTTPS (Cloudflare/Google), поэтому отравленный системный DNS не делает YouTube
  «недоступным»; проверка доступности YouTube/Discord на главном экране использует тот же DoH,
  перебирает все DoH-адреса последовательно с коротким connect-таймаутом и Windows-native TLS
  (Schannel), т.к. отдельные IP YouTube периодически отвечают таймаутом, а rustls-соединения
  режутся DPI. Параллельные проверки объединяются кэшем, чтобы не создавать лишнюю нагрузку.
  Автоподбор централизован в `autoselect.rs`: единый ранжированный список (рабочие избранные →
  рабочие по доле успешных целей → непроверенные → нерабочие), перебор до первой рабочей
  стратегии через один helper-сеанс; его используют кнопка «Авто», онбординг и watchdog.
  Собственные стратегии Zapret UI (`Zapret UI++ (Новая стратегия).bat`,
  `Zapret UI++ (YouTube).bat`, `Zapret UI++ (Discord).bat`) встроены в exe
  и автоматически пересоздаются при запуске и после обновления пака — обновления их не удаляют.
  QUIC-проверка нативно не выполняется (требует генерации валидных QUIC Initial-пакетов);
  QUIC-трафик обрабатывается самими стратегиями. Fallback — оригинальный
  `utils\test zapret.ps1` с парсингом отчёта (кнопка PS1 на экране стратегий).
- Watchdog: мониторинг службы, автоперезапуск (N попыток), уведомление, опциональное
  автопереключение на следующую рабочую стратегию. Счётчик попыток сбрасывается только
  после 30 секунд непрерывной работы службы — crash-loop не создаёт бесконечные UAC-запросы.
- Диагностика: BFE, TCP timestamps, системный прокси, конфликты (Adguard, Killer, Intel
  Connectivity, Check Point, SmartByte, GoodbyeDPI, discordfix_zapret, winws1/2, VPN),
  зависший WinDivert, отсутствие WinDivert64.sys, кириллица/OneDrive в пути, Secure DNS/DoH,
  записи YouTube в hosts, кэш Discord — с кнопками «Исправить».
- Настройки движка пишутся в те же файлы, что и оригинал: `utils\game_filter.enabled`,
  `utils\youtube_ws.enabled`, `utils\check_updates.enabled`, `lists\ipset-all.txt`
  (режимы none/loaded/any через `.backup`), замена `ACTIVE_*.bin`.
- В настройках есть раздел «Списки»: показывает доступные `lists\*.txt` с кнопкой
  «Редактировать», которая открывает файл в системном редакторе по умолчанию, а если окно с
  файлом так и не появилось (например, сломанная ассоциация) — в Блокноте.
- Экран «Трафик»: мониторинг TCP/UDP-трафика по процессам (Discord, браузеры и т. д.) через
  WinDivert в sniff-режиме (пакеты не изменяются и не задерживаются). Показывает текущие скорости
  и накопленный объём по каждому процессу; мониторинг работает только пока открыт экран.
- Раздел «Производительность» в настройках: приоритет `winws2.exe` (High) с отключением EcoQoS
  и опциональная привязка к P-ядрам на гибридных CPU. Это настройки планировщика Windows —
  на трафик и стратегии они не влияют.
- Обновления: пак (zip с GitHub releases, снятие Zone.Identifier, атомарная замена с
  сохранением `*-user.txt` и флагов), IPSet, hosts (diff + копирование + применение),
  само приложение через `tauri-plugin-updater`.
- Трей с меню и сменой иконки по состоянию, сворачивание в трей при закрытии, single-instance,
  автозапуск, тёмная/светлая тема, RU/EN.
- Онбординг: скачать пак или выбрать существующую папку → UAC → антивирус → Secure DNS →
  авто-подбор.
- Без телеметрии: сеть только к GitHub и тестовым таргетам.

## Архитектура

```
GUI (asInvoker, Tauri v2 + React) ──JSON──▶ UAC-helper (тот же exe, --helper)
        │                                        │
        │ read-only статус: SCM API,             │ sc / netsh / reg / taskkill,
        │ реестр, Toolhelp32 (без админ-прав)    │ файлы, тесты winws2, hosts
        ▼                                        ▼
   React-экраны                            helper.log (каждая команда)
```

- Все **привилегированные мутации** выполняются только helper-процессом, который запускается
  через `ShellExecuteW("runas")` один раз за сессию (`--broker`, idle-выход через ~45 с после
  закрытия GUI) и обменивается JSON-файлами запроса/ответа во временной папке.
  Каждая команда логируется в `%LOCALAPPDATA%\ZapretUI\logs\helper.log`.
- **Чтение статуса** (состояние службы, имя стратегии из реестра, процессы, uptime) выполняется
  в GUI напрямую через Windows API без прав администратора — иначе watchdog и трей вызывали бы
  UAC каждые несколько секунд.
- Rust-модули: `strategies` (парсер bat, повторяющий `service.bat`), `service` / `service_ops`
  (SCM-чтение и транзакции), `autoselect` (единый автоподбор стратегий),
  `elevation` + `helper` (UAC-протокол и постоянный helper), `doh` (DNS-over-HTTPS), `engine_settings`,
  `diagnostics`, `tester`, `updater`, `watchdog`, `tray`, `ipc`, `config`, `paths`, `logging`.

## Сборка

Требования: Windows 10/11 x64, Rust stable MSVC, Node 20+, pnpm.

```bat
pnpm install
pnpm tauri dev      :: разработка (hot-reload фронтенда + Rust)
pnpm tauri build    :: релизный NSIS-установщик в src-tauri\target\release\bundle\nsis
```

Иконки генерируются скриптом (уже включены в репозиторий):

```bat
node scripts\gen-icons.mjs
pnpm tauri icon src-tauri/icons/icon-source.png
```

### Подпись обновлений приложения

Канал обновлений — GitHub Releases этого репозитория:
`https://github.com/ReblazeMX/zapret-ui/releases/latest/download/latest.json`.
Ключ подписи сгенерирован; приватная часть хранится только локально
(`%USERPROFILE%\.tauri\zapret-ui.key`, в репозиторий не коммитится), публичная прописана
в `src-tauri/tauri.conf.json` → `plugins.updater.pubkey`. Сборка с подписью:

```bat
set TAURI_SIGNING_PRIVATE_KEY=%USERPROFILE%\.tauri\zapret-ui.key
pnpm tauri build
```

`createUpdaterArtifacts` включён, поэтому рядом с установщиком появляется `.sig`.
Для релиза версия поднимается в `package.json`, `src-tauri/Cargo.toml`,
`src-tauri/tauri.conf.json`; установщик и `latest.json` (с сигнатурой) загружаются
в GitHub Release с тегом `vX.Y.Z`. Приложение проверяет обновления при каждом запуске
(и раз в час, если включена автопроверка) и показывает окно «Доступно обновление» с описанием
изменений и кнопками «Обновить», «Позже» и «Не напоминать». Пропущенная версия сохраняется
в `ignoredUpdateVersion` конфига; ручная проверка в настройках показывает обновление всегда.
Установка обновления на Windows идёт в silent-режиме (`installMode: "quiet"`): окно установщика
не появляется, после подтверждения в приложении обновление скачивается и ставится в фоне,
приложение само перезапускается.

### Подпись exe и установщика (антивирус Windows / SmartScreen)

Неподписанные сборки могут вызывать ложные срабатывания Microsoft Defender или предупреждение
SmartScreen «Неизвестный издатель» — это вопрос репутации и подписи, а не кода приложения.
В `tauri.conf.json` включён хук `bundle.windows.signCommand` (`scripts/sign-windows.ps1`),
который подписывает `zapret-ui.exe` и NSIS-установщик через `signtool` (Windows SDK).
Без настроенного сертификата хук ничего не делает и сборка остаётся неподписанной.

Как включить подпись после получения сертификата кода (OV/EV, обычный или Azure Trusted Signing):

```powershell
# вариант 1: сертификат установлен в хранилище CurrentUser\My
$env:ZAPRET_UI_CERT_THUMBPRINT = "<SHA1 отпечаток сертификата>"
# вариант 2: PFX-файл
$env:ZAPRET_UI_PFX_PATH = "C:\path\to\cert.pfx"
$env:ZAPRET_UI_PFX_PASSWORD = "<пароль>"
# необязательно: свой RFC3161 timestamp-сервер
$env:ZAPRET_UI_TIMESTAMP_URL = "http://timestamp.digicert.com"
pnpm tauri build
```

После сборки подпись можно проверить: `Get-AuthenticodeSignature <файл>` (статус `Valid`).
Ложное срабатывание Defender также можно отправить на проверку в Microsoft:
<https://www.microsoft.com/en-us/wdsi/filesubmission>. Учтите, что Defender может ругаться и на
сторонний `winws2.exe`/WinDivert из папки zapret — тогда это вопрос к пакету Flowseal, а не к
Zapret UI.

## Совместимость с service.bat

- Парсинг стратегии повторяет алгоритм `:service_install`: захват после `winws2.exe` в строке
  `start`, склейка переносов `^`, пропуск пустых строк (как `for /f`), подстановка
  `%BIN%`→`.\`, `%LISTS%`→`..\lists\`, `%LUA%`→`..\lua\`, `%GameFilter*%`, `%YoutubeWS*%`,
  префикс `--chdir`.
- **Отличие от оригинала (осознанное):** кавычки в `binPath` НЕ экранируются в `\"`.
  Текущая cygwin-сборка winws2 неверно разбирает `\"` в командной строке службы
  (весь хвост аргументов склеивается в один токен, процесс падает, SCM показывает 1067).
  С обычными кавычками winws2 получает тот же argv, что и при запуске из bat, — служба
  работает (проверено: RUNNING, Discord/YouTube HTTP 200 через службу). Имя стратегии
  в реестре и формат `sc create` сохранены, `service.bat → Check Status` видит стратегию.
- `sc create zapret binPath= "\"<путь>\bin\winws2.exe\" <args>" DisplayName= "zapret" start= auto`
  + `sc description` + запись имени стратегии (без `.bat`) в реестр.
- Удаление: `net stop zapret` → `sc delete zapret` → `taskkill winws.exe/winws2.exe` →
  остановка и удаление `WinDivert` и `WinDivert14`.
- Службу, установленную оригинальным `service.bat`, приложение подхватывает: читает реестр,
  показывает стратегию, умеет переустановить и удалить.

## Деинсталляция

NSIS-хук (`src-tauri/nsis/hooks.nsi`) при деинсталляции предлагает остановить и удалить службы
`zapret`, `WinDivert`, `WinDivert14` и процессы `winws.exe`/`winws2.exe`.

## Лицензия

MIT. Атрибуция: Flowseal/zapret-discord-youtube, bol-van/zapret, WinDivert (basil00).

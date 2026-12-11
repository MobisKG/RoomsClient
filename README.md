# RoomsClient

Фоновая программа Rooms KG для компьютера ресепшна. Сейчас она работает со сканером паспортов Plustek SecureScan X50: снимает кадр с UVC-камеры сканера и отправляет его в Rooms KG. Исходное ТЗ — `docs/scanner-agent-prompt.md`.

Исполняемый файл — `RoomsClient.exe` (на macOS и Linux — `RoomsClient`). Внутри один бинарник, установка не нужна: рантайм C на Windows вшит в `.exe`.

## Подключение к отелю

1. В кабинете: «Подключить устройство» — кабинет покажет код вида `K7QM-4XPA` (действует 10 минут).
2. На компьютере: `RoomsClient pair K7QM-4XPA` — код меняется на токен, он сохраняется в `agent-state.json`.
3. `RoomsClient run` — работа в фоне: heartbeat раз в 5 минут, приём команд, отправка сканов, автообновление.

Компьютер не открывает ни одного порта. Команды приходят по исходящему соединению (SSE) к сервису `stream/` бэкенда. Схема описана в `docs/SPECIFICATION.md` §2.25 главного проекта.

## Команды

```bash
RoomsClient pair <код>                   # привязка к отелю
RoomsClient run                          # фоновая работа
RoomsClient update                       # проверить и поставить новую версию сейчас
RoomsClient devices                      # камеры, форматы, контролы
RoomsClient diagnose                     # отчёт для разработчика + тестовый кадр diagnose.jpg
RoomsClient scan --out doc.jpg           # один скан в файл
RoomsClient record --seconds 30 --fps 5  # поток кадров в ./recording (для детектора крышки)
RoomsClient --fake-camera ./recording run   # без сканера: кадры из папки
```

Команды от сервера (только из белого списка): `scan`, `status`, `update`, `restart`. Сканы ждут отправки в `./queue` и переживают перезапуск. При ошибке сети или 5xx отправка повторяется с паузой от 30 секунд до часа; ответ 4xx не повторяется.

Конфиг — `RoomsClient.toml` (пример — `RoomsClient.example.toml`). Без файла берутся значения по умолчанию. Логи пишутся в `./logs`.

## Что найдено на реальном X50 (Windows 11, Media Foundation)

- Устройство `USB 2.0 Scanner`, путь `usb#vid_07b3&pid_1505&mi_00`, находится по VID/PID.
- Форматы только YUYV: 2048x1536 при 4 fps, 1600x1200 при 15 fps, 640x480 при 30 fps. MJPEG нет.
- Контролы: Brightness, Contrast, Hue, Saturation, Sharpness, Gamma, WhiteBalance (авто), BacklightComp, Iris. **Exposure и Gain драйвер не отдаёт.**
- Скан 2048x1536 (10 кадров прогрева и 3 для усреднения) занимает около 5,4 с.
- nokhwa падает с access violation, когда освобождает камеру на Media Foundation. Поэтому на Windows хэндл не освобождается (`capture::release`), а камера держится открытой всё время работы.

## Сборка и релиз

```bash
cargo test
cargo build --release --target x86_64-pc-windows-gnu   # с Mac, нужен mingw-w64
```

Релиз: тег `v*` на `main` запускает GitHub Actions. Он собирает Windows, Linux и macOS (arm64, x86_64) и публикует архивы `RoomsClient-<версия>-<target>`. Агент сам находит в релизе архив своей платформы и обновляется. Пуш в ветки сборку не запускает.

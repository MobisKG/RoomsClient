# pms-client — scanner-agent

Фоновый агент для сканера паспортов Plustek SecureScan X50: снимает кадр с UVC-камеры сканера и (в следующих этапах) отправляет его на rooms.kg. ТЗ — `docs/scanner-agent-prompt.md`.

## Что найдено на реальном X50 (Windows 11, Media Foundation)

- Устройство `USB 2.0 Scanner`, путь `usb#vid_07b3&pid_1505&mi_00`, находится по VID/PID.
- Форматы: только YUYV — 2048x1536 @ 4 fps, 1600x1200 @ 15 fps, 640x480 @ 30 fps. MJPEG нет.
- Контролы: Brightness, Contrast, Hue, Saturation, Sharpness, Gamma, WhiteBalance (авто), BacklightComp, Iris. **Exposure и Gain драйвер не отдаёт.**
- Скан 2048x1536 (10 кадров прогрева + 3 усреднения) — около 5,4 с.
- nokhwa падает с access violation при освобождении камеры на Media Foundation, поэтому на Windows хэндл не освобождается (`capture::release`).

## Команды

```bash
scanner-agent devices                      # камеры, форматы, контролы
scanner-agent diagnose                     # отчёт для разработчика + тестовый кадр diagnose.jpg
scanner-agent scan --out doc.jpg           # один скан в файл
scanner-agent record --seconds 30 --fps 5  # поток кадров в ./recording (для детектора крышки)
scanner-agent --fake-camera ./recording scan   # без сканера: кадры из папки
```

Конфиг — `scanner-agent.toml` (пример — `scanner-agent.example.toml`), без файла берутся значения по умолчанию. Логи — `./logs`.

## Сборка

```bash
cargo test
cargo build --release --target x86_64-pc-windows-gnu   # с Mac, нужен mingw-w64
```

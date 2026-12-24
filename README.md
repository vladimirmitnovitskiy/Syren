# YTplayer

Музыкальный плеер на Rust (Tauri 2) для Linux, Windows, macOS и Android. Музыку берёт с YouTube Music, рекламы нет.

## Устройство

| Папка | Что там |
|---|---|
| `ytcore/` | Ядро: поиск, вход по cookies, решение JS-задач YouTube (QuickJS), локальный аудиосервер на `127.0.0.1` |
| `src-tauri/` | Приложение Tauri: команды, хранение медиатеки, окно входа |
| `src-tauri/gen/android/` | Android: фоновый сервис Media3, экран входа |
| `ytsync/` | Синхронизация через Google Диск пользователя: вход и обмен файлом |
| `ui/` | Интерфейс без сборщиков: HTML, CSS, JS. Слияние медиатек — в `ui/sync.js`, подбор волны — в `ui/wave.js` |

Проверка ядра на живом YouTube: `cargo run -p ytcore --example check`.

## Сборка для ПК

Fedora: `sudo dnf install webkit2gtk4.1-devel gtk3-devel libsoup3-devel`

    cargo install tauri-cli --version "^2" --locked
    cd src-tauri && cargo tauri build

Готовые файлы лежат в `target/release/bundle/`. Версия для macOS собирается только на macOS.

## Сборка для Windows из Linux

    sudo dnf install mingw64-gcc mingw64-winpthreads-static mingw32-nsis
    rustup target add x86_64-pc-windows-gnu
    scripts/windows-setup.sh

## Сборка для Android

Нужны rustup с целями Android, JDK 21, Android SDK и NDK.

    source scripts/android-env.sh
    cd src-tauri && cargo tauri android build --debug --apk --target aarch64

## Синхронизация

Работает, если при сборке в корне проекта лежит `google-client.json`: клиент типа Desktop app из Google Cloud
с включённым Drive API и единственным разрешением `drive.appdata`. Без файла плеер собирается без синхронизации.

## Проверки

    cargo test -p ytcore -p ytsync
    gjs tests/wave.js && gjs tests/sync.js
    cargo build -p ytplayer --features tauri/custom-protocol && tests/ui.sh

## Если музыка перестала играть

YouTube регулярно меняет защиту. Обычно хватает обновить:

1. `ytcore/js/` из релизов [yt-dlp/ejs](https://github.com/yt-dlp/ejs/releases);
2. версии клиентов в `ytcore/src/player.rs` и `ytcore/src/music.rs` по [yt-dlp](https://github.com/yt-dlp/yt-dlp/blob/master/yt_dlp/extractor/youtube/_base.py).

Данные входа хранятся только на устройстве, в файле `cookies.txt` в папке данных приложения. Это ключ к аккаунту: никому его не передавайте.

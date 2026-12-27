<div align="center">
<img src="src-tauri/icon.png" width="128" alt="">

# Syren

Музыкальный плеер без рекламы для Linux, Windows и Android.<br>Музыка — с YouTube, интерфейс — сиреневый.

<img src="docs/screenshot-phone.png" width="820" alt="Syren на телефоне: волна с карточками настроений, плеер с очередью, эквалайзер и текст песни">
</div>

## Что умеет

- **Моя волна** — бесконечная музыка по вашему вкусу: с настроением, на выбранном языке, от любимого трека или исполнителя. Каждая песня проверяется: в грустном — грустные, в «без слов» — без слов. Подстраивается на ходу под то, что вы дослушиваете и пропускаете.
- **Эквалайзер** на 10 полос с готовыми наборами.
- **Версии без цензуры** — вместо испорченного трека находит перезалив или старую загрузку. Можно выбрать версию вручную.
- **Исполнители и альбомы**, поиск, похожие треки, плейлисты и очередь.
- **Тексты песен** с подсветкой строки, из открытой базы [LRCLIB](https://lrclib.net).
- **Одинаковая громкость** треков и плавный переход между ними.
- **Память**: прослушанные песни остаются на устройстве и повторяются без трафика.
- **Скачивание** — скачанное играет без интернета.
- **Синхронизация** через ваш собственный Google Диск, без чужих серверов.
- **Обновления** прямо из плеера, файлы проверяются по подписи.
- **Плейлисты YouTube**: поиск и ссылки, любой можно сохранить к себе целиком.
- **Android Auto**: волна, избранное, плейлисты и голосовой поиск на экране машины.
- **Android**: музыка в фоне и управление с экрана блокировки.

## Установка

Готовые файлы лежат в разделе **Releases**.

| Система | Файл | Как поставить |
|---|---|---|
| Android 8+ (arm64) | `Syren-android.apk` | открыть на телефоне, разрешить установку из этого источника |
| Windows 10/11 | `Syren-windows-setup.exe` | запустить; в окне SmartScreen — «Подробнее» → «Выполнить в любом случае» |
| Fedora | `Syren-fedora.rpm` | `sudo dnf install ./Syren-fedora.rpm` |

YouTube часто не отдаёт музыку без входа. Войти можно в разделе «Прочее» → «Аккаунт». Google может ограничить аккаунт, которым пользуются в сторонних плеерах, поэтому лучше завести отдельный.

### Android Auto

Google показывает в машине только приложения из своего магазина, поэтому Syren нужно разрешить вручную, один раз:

1. На телефоне: «Настройки» → «Подключённые устройства» → «Android Auto».
2. Внизу много раз нажмите на строку «Версия», пока не предложат включить режим разработчика.
3. Меню «⋮» справа вверху → «Настройки для разработчиков» → включите «Неизвестные источники».
4. Переподключите телефон к машине. Если Syren не появился, проверьте «Android Auto» → «Настройка панели запуска».

## Важно

Syren — любительский проект, он не связан с YouTube и Google. Получать музыку в обход официального приложения запрещают условия YouTube, так что вы пользуетесь плеером на свой риск. Если исполнитель вам нравится, поддержите его: купите альбом или билет на концерт.

Какие данные где хранятся, описано в [политике конфиденциальности](PRIVACY.md).

## Устройство

Rust и [Tauri 2](https://tauri.app).

| Папка | Что там |
|---|---|
| `ytcore/` | Ядро: поиск, вход по cookies, решение JS-задач YouTube (QuickJS), версии без цензуры, скачивание, локальный аудиосервер |
| `ytsync/` | Синхронизация через Google Диск пользователя: вход и обмен файлом |
| `updates/` | Проверка новых версий, загрузка и сверка подписи |
| `src-tauri/` | Приложение Tauri: команды, хранение медиатеки, окно входа |
| `src-tauri/gen/android/` | Android: фоновый сервис Media3, экран входа |
| `ui/` | Интерфейс без сборщиков: HTML, CSS, JS. Слияние медиатек — в `sync.js`, подбор волны — в `wave.js` |

## Сборка

Нужны [rustup](https://rustup.rs) и `cargo install tauri-cli --version "^2" --locked`. Готовые файлы появляются в `dist/`.

**Fedora**

    sudo dnf install webkit2gtk4.1-devel gtk3-devel libsoup3-devel
    scripts/fedora-rpm.sh

**Windows, из Linux**

    sudo dnf install mingw64-gcc mingw64-winpthreads-static mingw32-nsis
    rustup target add x86_64-pc-windows-gnu
    scripts/windows-setup.sh

**Android** — нужны JDK 21, Android SDK и NDK, пути к ним задаёт `scripts/android-env.sh`

    rustup target add aarch64-linux-android
    scripts/android-apk.sh

На macOS плеер должен собираться командой `cargo tauri build`, но там его никто не проверял.

**Синхронизация** есть в сборке, только если в корне проекта лежит `google-client.json`: клиент типа Desktop app из Google Cloud с включённым Drive API и единственным разрешением `drive.appdata`.

## Выпуск новой версии

1. Поменять номер в `src-tauri/tauri.conf.json` и `src-tauri/Cargo.toml`.
2. `scripts/release.sh "Что нового"` соберёт три файла, сверит версии, подпишет их и создаст `dist/latest.json`, по которому плееры узнают об обновлении.
3. Выложить все четыре файла в релиз с тегом `vНОМЕР`.

Ключи лежат в `~/Android/` и в репозиторий не попадают. Своей сборке нужны свои: ключ обновлений создаёт `cargo tauri signer generate`, его открытая часть — `updates/update.pub`.

## Проверки

    cargo test -p ytcore -p ytsync -p updates
    gjs tests/wave.js && gjs tests/sync.js
    cargo build -p syren --features tauri/custom-protocol && tests/ui.sh
    scripts/android-test.sh   # Android Auto и фоновая работа, в эмуляторе
    cd src-tauri/gen/android && ./gradlew :app:testUniversalDebugUnitTest -x :app:rustBuildUniversalDebug --no-configuration-cache

Живой YouTube: `cargo run -p ytcore --example check`.

## Если музыка перестала играть

YouTube регулярно меняет защиту. Обычно хватает обновить:

1. `ytcore/js/` из релизов [yt-dlp/ejs](https://github.com/yt-dlp/ejs/releases);
2. версии клиентов в `ytcore/src/player.rs` и `ytcore/src/music.rs` по [yt-dlp](https://github.com/yt-dlp/yt-dlp/blob/master/yt_dlp/extractor/youtube/_base.py).

## Лицензия

[GPL-3.0](LICENSE), автор bankai. Скрипты в `ytcore/js/` — [yt-dlp/ejs](https://github.com/yt-dlp/ejs) (Unlicense) с meriyah (ISC) и astring (MIT); их лицензии указаны в самих файлах. Знания о том, как устроен YouTube, взяты из [yt-dlp](https://github.com/yt-dlp/yt-dlp).

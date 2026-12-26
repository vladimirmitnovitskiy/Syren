#!/usr/bin/env bash
# Собирает APK для установки на телефон: dist/Syren-android.apk
# Подписывает ключом выпуска ~/Android/syren-release.jks, а если его нет — отладочным.
# Обновление ставится поверх старой версии, только если подписано тем же ключом.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/android-env.sh
source scripts/release-env.sh
# Библиотеки от прошлых сборок, например для эмулятора, не должны попасть в файл.
rm -rf src-tauri/gen/android/app/src/main/jniLibs
(cd src-tauri && cargo tauri android build --apk --target aarch64)
bt=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)
key=$HOME/Android/syren-release.jks
if [ -e "$key" ]; then
  sign=(--ks "$key" --ks-pass "file:$HOME/Android/syren-release.password")
else
  echo "Ключа выпуска нет, подписываю отладочным" >&2
  sign=(--ks "$HOME/.android/debug.keystore" --ks-pass pass:android)
fi
mkdir -p dist
"$bt/apksigner" sign "${sign[@]}" --out dist/Syren-android.apk \
  src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk 2>/dev/null
rm -f dist/Syren-android.apk.idsig
"$bt/apksigner" verify dist/Syren-android.apk 2>/dev/null
ls -la dist/Syren-android.apk

#!/usr/bin/env bash
# Собирает APK для установки на телефон: dist/YTplayer-android.apk
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/android-env.sh
(cd src-tauri && cargo tauri android build --debug --apk --target aarch64)
bt=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
cp src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk "$tmp/a.apk"
cd "$tmp"
lib=lib/arm64-v8a/libytplayer_lib.so
unzip -q a.apk "$lib"
# Отладочные символы занимают девять десятых размера.
"$NDK_HOME"/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip --strip-unneeded "$lib"
zip -q -0 a.apk "$lib"
cd - >/dev/null; mkdir -p dist
"$bt/zipalign" -f -P 16 4 "$tmp/a.apk" "$tmp/b.apk"
"$bt/apksigner" sign --ks ~/.android/debug.keystore --ks-pass pass:android --key-pass pass:android \
  --out dist/YTplayer-android.apk "$tmp/b.apk" 2>/dev/null
rm -f dist/YTplayer-android.apk.idsig
"$bt/apksigner" verify dist/YTplayer-android.apk 2>/dev/null
ls -la dist/YTplayer-android.apk

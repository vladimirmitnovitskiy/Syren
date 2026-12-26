#!/usr/bin/env bash
# Проверяет Android-часть в эмуляторе без окна: Android Auto, поток, обложки.
# Нужны: sdkmanager "emulator" "system-images;android-35;aosp_atd;x86_64", rustup target add x86_64-linux-android
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/android-env.sh
export ANDROID_AVD_HOME=${ANDROID_AVD_HOME:-$HOME/.cache/syren-avd}; mkdir -p "$ANDROID_AVD_HOME"
sdk=$ANDROID_HOME; adb="$sdk/platform-tools/adb -s emulator-5584"
rm -rf src-tauri/gen/android/app/src/main/jniLibs
(cd src-tauri && cargo tauri android build --debug --apk --target x86_64)
(cd src-tauri/gen/android && ./gradlew -q :app:assembleUniversalDebugAndroidTest -x :app:rustBuildUniversalDebug --no-configuration-cache)
if [ ! -d "$ANDROID_AVD_HOME/syren.avd" ]; then
  echo no | "$sdk/cmdline-tools/latest/bin/avdmanager" create avd -n syren -k "system-images;android-35;aosp_atd;x86_64" >/dev/null
fi
# Уже запущенный эмулятор не трогаем и не выключаем.
if ! $adb get-state >/dev/null 2>&1; then
  "$sdk/emulator/emulator" -avd syren -port 5584 -no-window -no-audio -no-boot-anim -no-snapshot -no-metrics -gpu guest -memory 2048 -dns-server 8.8.8.8 >"$ANDROID_AVD_HOME/emulator.log" 2>&1 &
  emu=$!; trap 'kill $emu 2>/dev/null || true; wait $emu 2>/dev/null || true' EXIT
  timeout 150 $adb wait-for-device
fi
for _ in $(seq 90); do [ "$($adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ] && break; sleep 1; done
# Сам к виртуальной сети эмулятор не подключается.
for _ in $(seq 30); do
  $adb shell ping -c1 -W2 music.youtube.com >/dev/null 2>&1 && break
  $adb shell cmd wifi connect-network AndroidWifi open >/dev/null 2>&1 || true; sleep 2
done
out=src-tauri/gen/android/app/build/outputs/apk
$adb install -r -t "$(ls $out/universal/debug/*.apk | head -1)" >/dev/null
$adb install -r -t "$(ls $out/androidTest/universal/debug/*.apk | head -1)" >/dev/null
$adb logcat -c
$adb shell am instrument -w "$@" io.syren.music.test/androidx.test.runner.AndroidJUnitRunner | tee "$ANDROID_AVD_HOME/result.txt"
$adb logcat -d >"$ANDROID_AVD_HOME/logcat.txt"
grep -q "^OK (" "$ANDROID_AVD_HOME/result.txt"

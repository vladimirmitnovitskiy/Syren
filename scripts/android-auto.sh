#!/usr/bin/env bash
# Показывает экран машины на компьютере, чтобы проверить Android Auto без машины.
# На телефоне: включить отладку по USB, затем Android Auto → «⋮» → «Запустить сервер головного устройства».
# Нужны: sdkmanager "extras;google;auto" и библиотека libcxx (sudo dnf install libcxx).
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/android-env.sh
adb() { "$ANDROID_HOME/platform-tools/adb" "$@"; }
state=$(adb devices | awk 'NR>1 && $1 !~ /^emulator/ {print $2; exit}')
case "$state" in
  device) ;;
  unauthorized) echo "Телефон ждёт разрешения: разблокируйте его и нажмите «Разрешить отладку»." >&2; exit 1 ;;
  *) echo "Телефон не виден. Подключите его по USB и включите «Отладку по USB»." >&2; exit 1 ;;
esac
adb -d forward tcp:5277 tcp:5277 >/dev/null
export LD_LIBRARY_PATH="$HOME/.cache/syren-dhu/root/usr/lib64${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
cd "$ANDROID_HOME/extras/google/auto"
exec ./desktop-head-unit "$@"

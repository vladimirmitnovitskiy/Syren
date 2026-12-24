#!/usr/bin/env bash
# Подписывает готовые файлы и создаёт dist/latest.json: scripts/update-manifest.sh "Что нового"
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
key=$HOME/Android/syren-update.key
version=$(python3 -I -c 'import json; print(json.load(open("src-tauri/tauri.conf.json"))["version"])')
# Версия внутри каждого файла должна совпадать с объявленной, иначе плееры будут обновляться бесконечно.
expect() { [ "$2" = "$version" ] || { echo "$1: внутри версия «$2», а выпускаем $version" >&2; exit 1; }; }
source scripts/android-env.sh
aapt=$(ls "$ANDROID_HOME"/build-tools/*/aapt2 | sort -V | tail -1)
expect Android "$("$aapt" dump badging dist/Syren-android.apk | grep -oP "versionName='\K[^']+")"
expect Fedora "$(rpm -qp --qf '%{VERSION}' dist/Syren-fedora.rpm)"
cmp dist/Syren-windows-setup.exe "target/x86_64-pc-windows-gnu/release/bundle/nsis/Syren_${version}_x64-setup.exe"
for f in Syren-android.apk Syren-windows-setup.exe Syren-fedora.rpm; do
  (cd src-tauri && cargo tauri signer sign -f "$key" -p "" "../dist/$f" >/dev/null 2>&1)
done
NOTES=${1:-} python3 -I - <<'PY'
import json, os
version = json.load(open("src-tauri/tauri.conf.json"))["version"]
names = {"android": "Syren-android.apk", "windows": "Syren-windows-setup.exe", "fedora": "Syren-fedora.rpm"}
files = {k: {"name": n, "size": os.path.getsize("dist/" + n), "signature": open(f"dist/{n}.sig").read().strip()} for k, n in names.items()}
with open("dist/latest.json", "w") as f:
    json.dump({"version": version, "notes": os.environ["NOTES"], "files": files}, f, ensure_ascii=False, indent=1)
print("версия", version)
PY
rm -f dist/*.sig
# Проверяем тем же кодом и ключом, что и сам плеер.
cargo run -q -p updates --example verify

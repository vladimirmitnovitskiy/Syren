#!/usr/bin/env bash
# Собирает и подписывает весь выпуск: scripts/release.sh "Что нового"
# Начинает с пустой dist/ и останавливается при любой ошибке, чтобы старые файлы не ушли под новым номером.
set -euo pipefail
cd "$(dirname "$0")/.."
rm -rf dist; mkdir dist
scripts/fedora-rpm.sh
scripts/android-apk.sh
scripts/windows-setup.sh
scripts/update-manifest.sh "${1:-}"

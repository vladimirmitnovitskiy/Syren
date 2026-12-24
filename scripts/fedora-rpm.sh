#!/usr/bin/env bash
# Собирает пакет для Fedora: dist/Syren-fedora.rpm
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/release-env.sh
(cd src-tauri && cargo tauri build --bundles rpm)
mkdir -p dist
cp "$(ls -t target/release/bundle/rpm/Syren*.rpm | head -1)" dist/Syren-fedora.rpm
ls -la dist/Syren-fedora.rpm

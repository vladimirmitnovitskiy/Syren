#!/usr/bin/env bash
# Собирает установщик для Windows из Linux: dist/Syren-windows-setup.exe
# Нужны: sudo dnf install mingw64-gcc mingw64-winpthreads-static mingw32-nsis
#        rustup target add x86_64-pc-windows-gnu
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/release-env.sh
target=x86_64-pc-windows-gnu
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
(cd src-tauri && cargo tauri build --target $target --bundles nsis)
mkdir -p dist
cp "$(ls -t target/$target/release/bundle/nsis/*-setup.exe | head -1)" dist/Syren-windows-setup.exe
ls -la dist/Syren-windows-setup.exe

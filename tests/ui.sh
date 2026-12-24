#!/usr/bin/env bash
# Проверяет интерфейс в скрытой сессии mutter: без окон на экране, звука и запросов к YouTube.
# Нужна свежая сборка: cargo build -p ytplayer --features tauri/custom-protocol
set -euo pipefail
cd "$(dirname "$0")/.."
export OUT=${1:-$(mktemp -d)} APP=$PWD/target/debug/ytplayer
mkdir -p "$OUT"; rm -rf "$OUT/data" "$OUT/cache"
ffmpeg -v error -y -f lavfi -i sine=440:d=30 -c:a aac "$OUT/tone.m4a"
timeout 90 dbus-run-session -- bash -c '
  export WAYLAND_DISPLAY=ytp-test; unset DISPLAY
  mutter --headless --wayland --no-x11 --wayland-display ytp-test --virtual-monitor 1300x850 >"$OUT/mutter.log" 2>&1 & m=$!
  sleep 3; r=0; python3 -I tests/ui.py 2>&1 || r=$?; kill $m; exit $r' 2>"$OUT/dbus.log"

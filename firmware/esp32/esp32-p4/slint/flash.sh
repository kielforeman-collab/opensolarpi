#!/usr/bin/env bash
# Flash the prebuilt firmware image to the ESP32-P4 board over USB-C.
# No toolchain or ESP-IDF download needed — only espflash (see setup.sh).
#
# Usage: ./flash.sh [SERIAL_PORT]
#   With no argument, espflash picks the first USB serial device it finds.
#   Example: ./flash.sh /dev/ttyACM0
set -euo pipefail
cd "$(dirname "$0")"

BIN="${BIN:-dist/open-solar-esp32-slint.bin}"
if [ ! -f "$BIN" ]; then
    echo "error: $BIN not found — run ./build.sh first" >&2
    exit 1
fi

if [ $# -ge 1 ]; then
    exec espflash flash --chip esp32p4 --port "$1" "$BIN"
else
    exec espflash flash --chip esp32p4 "$BIN"
fi

#!/usr/bin/env bash
# Build the AGC-variant firmware and merge flashable .bin files.
#
# Output (both variants, one layout engine, two panel sizes):
#   dist/open-solar-esp32-agc.bin          — 10.1-inch panel, 1280x800
#   dist/open-solar-esp32-agc-800x480.bin  — 7-inch panel, 800x480
#   (bootloader + partition table + app in each file, flashable over
#   USB-C with ./flash.sh).
#
# Usage: ./build.sh
set -euo pipefail
cd "$(dirname "$0")"

export ESP_IDF_VERSION="${ESP_IDF_VERSION:-v5.5.5}"
export ESP_IDF_TOOLS_INSTALL_DIR="${ESP_IDF_TOOLS_INSTALL_DIR:-global}"
export ESP_IDF_PATH="${ESP_IDF_PATH:-$HOME/esp/esp-idf-v5.5.5}"
# /tmp is a 512 MB tmpfs on this VM — keep cargo's temp files on the home disk.
export TMPDIR="${TMPDIR:-$HOME/tmp-build}"

mkdir -p dist

ELF="target/riscv32imafc-esp-espidf/release/open-solar-esp32-agc"
# NOTE: --bootloader is REQUIRED. Without it espflash 4.7.0 silently
# substitutes its bundled IDF v6.1 bootloader, whose image header is
# stamped for silicon rev 1.0..1.99 — esp-emu (and a rev 3.x board)
# then refuses the image. The project bootloader is stamped 3.01..3.99.
BOOTLOADER="target/riscv32imafc-esp-espidf/release/bootloader.bin"

build_and_merge() {
    local features="$1" bin="$2"
    if [ -n "$features" ]; then
        echo "== cargo build --release --features $features =="
        cargo build --release --features "$features"
    else
        echo "== cargo build --release =="
        cargo build --release
    fi
    echo "== merge flash image -> $bin =="
    espflash save-image --chip esp32p4 --merge --flash-size 32mb \
        --bootloader "$BOOTLOADER" "$ELF" "$bin"
    ls -l "$bin"
}

build_and_merge "" "dist/open-solar-esp32-agc.bin"
build_and_merge "panel-800x480" "dist/open-solar-esp32-agc-800x480.bin"

echo
echo "== sizes =="
riscv32-esp-elf-size "$ELF" 2>/dev/null \
    || "$ESP_IDF_PATH"/tools/toolchain-*/bin/*-size "$ELF" 2>/dev/null \
    || riscv32imafc-esp-espidf-size "$ELF" 2>/dev/null \
    || echo "(size tool not on PATH — see the .bin sizes above)"

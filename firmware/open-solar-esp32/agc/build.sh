#!/usr/bin/env bash
# Build the AGC-variant firmware and merge a flashable .bin.
#
# Output: dist/open-solar-esp32-agc.bin (bootloader + partition table +
#   app, one file, flashable over USB-C with ./flash.sh).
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

echo "== cargo build --release =="
cargo build --release

ELF="target/riscv32imafc-esp-espidf/release/open-solar-esp32-agc"
BIN="dist/open-solar-esp32-agc.bin"
# NOTE: --bootloader is REQUIRED. Without it espflash 4.7.0 silently
# substitutes its bundled IDF v6.1 bootloader, whose image header is
# stamped for silicon rev 1.0..1.99 — esp-emu (and a rev 3.x board)
# then refuses the image. The project bootloader is stamped 3.01..3.99.
BOOTLOADER="target/riscv32imafc-esp-espidf/release/bootloader.bin"

echo "== merge flash image =="
espflash save-image --chip esp32p4 --merge --flash-size 32mb \
    --bootloader "$BOOTLOADER" "$ELF" "$BIN"

echo
echo "== sizes =="
ls -l "$BIN"
riscv32-esp-elf-size "$ELF" 2>/dev/null \
    || "$ESP_IDF_PATH"/tools/toolchain-*/bin/*-size "$ELF" 2>/dev/null \
    || riscv32imafc-esp-espidf-size "$ELF" 2>/dev/null \
    || echo "(size tool not on PATH — see the .bin size above)"

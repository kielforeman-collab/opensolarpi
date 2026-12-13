#!/usr/bin/env bash
# Build the ESP32 light monitor firmware and merge a flashable .bin.
#
# Output: dist/open-solar-esp32-slint.bin (bootloader + partition table + app,
#   one file, flashable over USB-C with ./flash.sh — no toolchain needed
#   to install it).
# Also prints the firmware image size so it can be checked against the
#   plan's memory budget (PLAN.md §5).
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

ELF="target/riscv32imafc-esp-espidf/release/open-solar-esp32-slint"
BIN="dist/open-solar-esp32-slint.bin"
BOOTLOADER="target/riscv32imafc-esp-espidf/release/bootloader.bin"

echo "== merge flash image =="
# NOTE (Dec 8, 2026): --bootloader MUST be explicit. Without it, espflash
# 4.7.0 silently merges a bundled IDF v6.1 bootloader (rev-1 target) instead
# of the one this build produced (IDF v5.5.5, rev-3 target). The mismatched
# image boots its v6.1 bootloader, then the v5.5.5 app faults with an
# Illegal-instruction panic in early heap init — in esp-emu and, almost
# certainly, on rev-3 hardware too. Verified by comparing the merged
# bootloader region against target/.../release/bootloader.bin.
espflash save-image --chip esp32p4 --merge --flash-size 32mb --bootloader "$BOOTLOADER" "$ELF" "$BIN"

echo
echo "== sizes =="
ls -l "$BIN"
echo "--- app image (from the ELF) ---"
riscv32-esp-elf-size "$ELF" 2>/dev/null \
    || "$ESP_IDF_PATH"/tools/toolchain-*/bin/*-size "$ELF" 2>/dev/null \
    || riscv32imafc-esp-espidf-size "$ELF" 2>/dev/null \
    || echo "(size tool not on PATH — see the .bin size above)"

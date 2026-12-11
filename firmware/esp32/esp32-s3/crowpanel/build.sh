#!/usr/bin/env bash
# Build the CrowPanel-variant firmware and merge a flashable .bin.
#
# Output:
#   dist/open-solar-esp32-crowpanel.bin  — Elecrow CrowPanel 7.0 (ESP32-S3,
#   800x480 RGB), bootloader + partition table + app, flashable over
#   USB-C with esptool/espflash.
#   dist/open-solar-esp32-smallpanel-480x320.bin — 480x320 small panel
#   (ESP32-S3, SPI ILI9488-class, --features panel-480x320). Board SKU
#   UNVERIFIED (no exact board named yet) — see src/display_small.rs.
#
# Toolchain: the ESP32-S3 is Xtensa, so this needs the Espressif Rust fork
# via espup (`espup install` — toolchain name `esp`). Upstream nightly
# cannot build `std` for Xtensa. The desktop build machine has ESP-IDF
# v5.5.5; if `esp` is not installed there yet, install it first:
#   espup install
# Host builds/tests do NOT use this script (plain `cargo test`).
#
# Usage: ./build.sh
set -euo pipefail
cd "$(dirname "$0")"

export ESP_IDF_VERSION="${ESP_IDF_VERSION:-v5.5.5}"
export ESP_IDF_TOOLS_INSTALL_DIR="${ESP_IDF_TOOLS_INSTALL_DIR:-global}"
export ESP_IDF_PATH="${ESP_IDF_PATH:-$HOME/esp/esp-idf-v5.5.5}"
# /tmp is a 512 MB tmpfs on this VM — keep cargo's temp files on the home disk.
export TMPDIR="${TMPDIR:-$HOME/tmp-build}"
# Xtensa toolchain (espup). Host rustup must have it installed.
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-esp}"

mkdir -p dist

TARGET="xtensa-esp32s3-espidf"
ELF="target/$TARGET/release/open-solar-esp32-crowpanel"
# NOTE: --bootloader is REQUIRED. Without it espflash silently substitutes
# its bundled bootloader, which may be stamped for the wrong silicon
# revision (the AGC build hit exactly this with the P4).
BOOTLOADER="target/$TARGET/release/bootloader.bin"

build_variant() {
    # $1 = label, $2 = output .bin, rest = extra cargo args
    local label="$1" out="$2"
    shift 2
    echo "== cargo build --release --target $TARGET ($label) =="
    cargo build --release --target "$TARGET" "$@"
    echo "== merge flash image -> $out =="
    espflash save-image --chip esp32s3 --merge --flash-size 4mb \
        --bootloader "$BOOTLOADER" "$ELF" "$out"
    ls -l "$out"
}

build_variant "crowpanel 800x480" "dist/open-solar-esp32-crowpanel.bin"
build_variant "smallpanel 480x320" "dist/open-solar-esp32-smallpanel-480x320.bin" \
    --features panel-480x320

echo
echo "== sizes =="
xtensa-esp32s3-elf-size "$ELF" 2>/dev/null \
    || "$ESP_IDF_PATH"/tools/toolchain-*/bin/*-size "$ELF" 2>/dev/null \
    || xtensa-esp32s3-espidf-size "$ELF" 2>/dev/null \
    || echo "(size tool not on PATH — see the .bin size above)"

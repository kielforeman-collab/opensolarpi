#!/usr/bin/env bash
# Fetch the pinned toolchain for the OpenSolarPi ESP32 light monitor.
#
# Installs (idempotently — safe to re-run):
#   * Rust nightly-2026-10-19 + rust-src component (the esp-idf-template
#     pin: newer nightlies cannot build std for ESP-IDF yet)
#   * ldproxy (the linker shim for -Zbuild-std) and espflash (flasher)
#   * ESP-IDF v5.5.5 (clone + submodules + tools via install.sh)
#
# Usage: ./setup.sh
# Environment overrides: ESP_IDF_VERSION (default v5.5.5),
#   ESP_IDF_DIR (default $HOME/esp/esp-idf-v5.5.5),
#   RUST_TOOLCHAIN (default nightly-2026-10-19).
set -euo pipefail
cd "$(dirname "$0")"

ESP_IDF_VERSION="${ESP_IDF_VERSION:-v5.5.5}"
ESP_IDF_DIR="${ESP_IDF_DIR:-$HOME/esp/esp-idf-v5.5.5}"
RUST_TOOLCHAIN="${RUST_TOOLCHAIN:-nightly-2026-10-19}"

if ! command -v rustup >/dev/null 2>&1; then
    echo "error: rustup not found — install it from https://rustup.rs first" >&2
    exit 1
fi

echo "== Rust toolchain: $RUST_TOOLCHAIN =="
rustup toolchain install "$RUST_TOOLCHAIN" --component rust-src
rustup default "$RUST_TOOLCHAIN" 2>/dev/null || true

echo "== ldproxy + espflash =="
cargo +$RUST_TOOLCHAIN install ldproxy espflash 2>/dev/null \
    || cargo +$RUST_TOOLCHAIN install --locked ldproxy espflash

if [ ! -d "$ESP_IDF_DIR" ]; then
    echo "== ESP-IDF $ESP_IDF_VERSION -> $ESP_IDF_DIR =="
    git clone --depth 1 --branch "$ESP_IDF_VERSION" \
        https://github.com/espressif/esp-idf.git "$ESP_IDF_DIR"
    (cd "$ESP_IDF_DIR" && git submodule update --init --recursive --depth 1)
else
    echo "== ESP-IDF already at $ESP_IDF_DIR =="
fi

echo "== ESP-IDF tools (install.sh) =="
(cd "$ESP_IDF_DIR" && ./install.sh esp32p4)

echo
echo "setup done. Build with ./build.sh, flash with ./flash.sh."
echo "ESP-IDF: $ESP_IDF_DIR ($ESP_IDF_VERSION)"

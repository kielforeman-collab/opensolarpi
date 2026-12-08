#!/usr/bin/env bash
# OpenSolarPi ESP32-P4 — Source-Build Toolchain Installer (PLAN.md §1 Goal 6, §3)
#
# Automatically installs the pinned ESP-IDF v5.5.x toolchain + Rust nightly +
# `ldproxy` + `espflash` for rebuilding the firmware from source.
# ESP-IDF is NOT vendored in this repo (too large); only the version is pinned here.
set -euo pipefail

ESP_IDF_VERSION="${ESP_IDF_VERSION:-v5.5.5}"
RUST_NIGHTLY_CHANNEL="${RUST_NIGHTLY_CHANNEL:-nightly-2026-07-15}"
IDF_DIR="${IDF_PATH:-${HOME}/.espressif/esp-idf-${ESP_IDF_VERSION}}"

echo "==> Installing pinned Rust toolchain (${RUST_NIGHTLY_CHANNEL}) with rust-src..."
rustup toolchain install "${RUST_NIGHTLY_CHANNEL}" --component rust-src clippy rustfmt

echo "==> Installing ldproxy and espflash..."
cargo install ldproxy espflash --locked

if [[ ! -d "${IDF_DIR}" ]]; then
  echo "==> Cloning pinned ESP-IDF ${ESP_IDF_VERSION} into ${IDF_DIR}..."
  mkdir -p "$(dirname "${IDF_DIR}")"
  git clone --depth 1 --branch "${ESP_IDF_VERSION}" --recursive \
    https://github.com/espressif/esp-idf.git "${IDF_DIR}"
fi

echo "==> Installing ESP32-P4 tools inside ${IDF_DIR}..."
"${IDF_DIR}/install.sh" esp32p4

echo ""
echo "Toolchain ready! Next run:"
echo "  IDF_PATH=\"${IDF_DIR}\" ./scripts/build-firmware.sh"

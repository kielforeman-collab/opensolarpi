#!/usr/bin/env bash
# OpenSolarPi ESP32-P4 — "Flash and Go" One-Command Installer (PLAN.md §1 Goal 6)
#
# Installs a prebuilt ESP32-P4 firmware image over USB using `espflash` ONLY —
# NO ESP-IDF download and NO Rust compiler required!
#
# Usage:
#   ./scripts/flash.sh [path/to/open-solar-esp32.bin] [serial-port]
#
# Example:
#   ./scripts/flash.sh prebuilt/open-solar-esp32-p4.bin /dev/ttyACM0
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
BIN_PATH="${1:-${ROOT_DIR}/prebuilt/open-solar-esp32-p4.bin}"
PORT_ARG="${2:-}"

if ! command -v espflash >/dev/null 2>&1; then
  echo "error: espflash is not installed."
  echo "Install it once (no ESP-IDF needed):"
  echo "  cargo install espflash --locked"
  echo "  # or download the prebuilt espflash binary from:"
  echo "  # https://github.com/esp-rs/espflash/releases"
  exit 1
fi

if [[ ! -f "${BIN_PATH}" ]]; then
  echo "error: prebuilt firmware binary not found at: ${BIN_PATH}"
  echo ""
  echo "Hardware status (PLAN.md §10 Q1–Q3): Prebuilt ESP32-P4 binary is cut in Phase 2"
  echo "once board SKU, display SKU, and ESP32-P4 silicon revision (< v3.0 vs >= v3.0)"
  echo "are confirmed on arrival. To build from source now:"
  echo "  ./scripts/setup-toolchain.sh && ./scripts/build-firmware.sh"
  exit 1
fi

echo "==> Flashing ${BIN_PATH} to ESP32-P4 (no ESP-IDF required)..."
if [[ -n "${PORT_ARG}" ]]; then
  exec espflash write-bin --chip esp32p4 --port "${PORT_ARG}" 0x0 "${BIN_PATH}"
else
  exec espflash write-bin --chip esp32p4 0x0 "${BIN_PATH}"
fi

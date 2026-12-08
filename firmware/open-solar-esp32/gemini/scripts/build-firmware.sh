#!/usr/bin/env bash
# OpenSolarPi ESP32-P4 — Source Firmware Builder + Merged Flash Image Generator
# Builds target `riscv32imafc-esp-espidf` against pinned ESP-IDF v5.5.x + Slint,
# produces a flash-and-go merged `.bin` in `prebuilt/`, and reports image size vs PLAN.md §5.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
ESP_IDF_VERSION="${ESP_IDF_VERSION:-v5.5.5}"
RUST_NIGHTLY_CHANNEL="${RUST_NIGHTLY_CHANNEL:-nightly-2026-07-15}"
IDF_DIR="${IDF_PATH:-${HOME}/.espressif/esp-idf-${ESP_IDF_VERSION}}"

if [[ ! -f "${IDF_DIR}/export.sh" ]]; then
  echo "error: ESP-IDF ${ESP_IDF_VERSION} not found at ${IDF_DIR}."
  echo "Run ./scripts/setup-toolchain.sh first."
  exit 1
fi

# shellcheck disable=SC1091
source "${IDF_DIR}/export.sh"

cd "${ROOT_DIR}"
echo "==> Building OpenSolarPi ESP32-P4 firmware (riscv32imafc-esp-espidf, release)..."
ESP_IDF_VERSION="${ESP_IDF_VERSION}" \
  cargo "+${RUST_NIGHTLY_CHANNEL}" build \
  --release \
  --no-default-features \
  --features espidf \
  --target riscv32imafc-esp-espidf \
  -Z build-std=std,panic_abort

ELF_PATH="${ROOT_DIR}/target/riscv32imafc-esp-espidf/release/open-solar-esp32"
mkdir -p "${ROOT_DIR}/prebuilt"
OUT_BIN="${ROOT_DIR}/prebuilt/open-solar-esp32-p4.bin"

echo "==> Packaging merged flash-and-go binary -> ${OUT_BIN}"
espflash save-image --chip esp32p4 --merge --partition-table "${ROOT_DIR}/partitions.csv" \
  "${ELF_PATH}" "${OUT_BIN}"

echo "==> Binary footprint vs PLAN.md §5 (~2 MB target):"
ls -lh "${ELF_PATH}" "${OUT_BIN}"
if command -v riscv32-esp-elf-size >/dev/null 2>&1; then
  riscv32-esp-elf-size "${ELF_PATH}"
fi

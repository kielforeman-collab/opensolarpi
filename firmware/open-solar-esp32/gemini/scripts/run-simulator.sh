#!/usr/bin/env bash
# OpenSolarPi ESP32 — Phase 1 Desktop Simulator Runner
# Usage:
#   ./scripts/run-simulator.sh                 # Interactive 1280x800 window
#   ./scripts/run-simulator.sh --compact       # Interactive 640x480 essentials-only window
#   ./scripts/run-simulator.sh --render-all    # Headless RGB565 PNG dump of all 6 screens
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
cd "${ROOT_DIR}"

if [[ "${1:-}" == "--render-all" ]]; then
  OUT_DIR="${2:-${ROOT_DIR}/target/screenshots}"
  exec cargo run --release -- --render-all "${OUT_DIR}"
elif [[ "${1:-}" == "--benchmark" ]]; then
  exec cargo run --release -- --benchmark
else
  exec cargo run --release --features desktop-window -- "$@"
fi

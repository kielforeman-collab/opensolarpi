#!/usr/bin/env bash
# firmware/esp32/build.sh — build all ESP32 firmware variants in parallel.
#
# Thin wrapper: the per-variant build.sh scripts stay the single source of
# truth for each build (toolchain, flags, espflash merge). This script only
# runs them together and summarises.
#
# Variants (separate target dirs, so parallel builds are safe):
#   slint       ESP32-P4, Slint GUI, 10.1" DSI 1280x800
#   agc        ESP32-P4, green wireframe, 1280x800 + 800x480
#   crowpanel  ESP32-S3, clean-room UI, 7" RGB 800x480 + 480x320 small panel
#
# Usage:
#   firmware/esp32/build.sh [--timings] [--dry-run] [--help]
#   ./build.sh --firmware            (from the repo root, same thing)
#
# Needs the ESP toolchains on the build machine (ESP-IDF v5.5.5, espup
# `esp` toolchain for the S3). No `cargo clean` — incremental.
# The ESP-IDF C parts are built by cmake and do not use sccache/mold.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../../scripts/build-common.sh
source "$SCRIPT_DIR/../../scripts/build-common.sh"

TIMINGS=0 DRY_RUN=0
while [ $# -gt 0 ]; do
    case "$1" in
        --timings) TIMINGS=1 ;;
        --dry-run) DRY_RUN=1 ;;
        --help|-h)
            echo "Usage: firmware/esp32/build.sh [--timings] [--dry-run]"
            echo "Builds slint + agc + crowpanel in parallel (see header)."
            exit 0 ;;
        *) echo "error: unknown option '$1'" >&2; exit 2 ;;
    esac
    shift
done

export TMPDIR="${TMPDIR:-$HOME/tmp-build}"
mkdir -p "$TMPDIR" "$LOG_DIR"

SLINT_DIR="$ROOT/firmware/esp32/esp32-p4/slint"
AGC_DIR="$ROOT/firmware/esp32/esp32-p4/agc"
CROW_DIR="$ROOT/firmware/esp32/esp32-s3/crowpanel"

if [ "$DRY_RUN" -eq 1 ]; then
    echo "dry run — nothing will be built. Would run in parallel:"
    echo "  slint:      bash $SLINT_DIR/build.sh"
    echo "  agc:       bash $AGC_DIR/build.sh"
    echo "  crowpanel: bash $CROW_DIR/build.sh"
    exit 0
fi

START_ALL="$(now_s)"
echo "ESP32 firmware build — slint + agc + crowpanel in parallel"
echo "logs: $LOG_DIR"

run_part_bg slint      "$LOG_DIR/firmware-slint.log"      bash "$SLINT_DIR/build.sh"
run_part_bg agc       "$LOG_DIR/firmware-agc.log"       bash "$AGC_DIR/build.sh"
run_part_bg crowpanel "$LOG_DIR/firmware-crowpanel.log" bash "$CROW_DIR/build.sh"

FAILURES=0
wait_parts || FAILURES=$?

print_summary "Firmware summary"
echo "elapsed (wall clock): $(fmt_dur $(( $(now_s) - START_ALL )))"
[ "$TIMINGS" -eq 1 ] && write_timings_tsv

if [ "$FAILURES" -gt 0 ]; then
    print_failed_tails
    echo
    echo "FIRMWARE BUILD FAILED: $FAILURES variant(s) failed — see logs in $LOG_DIR" >&2
    exit 1
fi

echo
echo "FIRMWARE BUILD OK — outputs:"
ls -l "$SLINT_DIR"/dist/*.bin "$AGC_DIR"/dist/*.bin "$CROW_DIR"/dist/*.bin 2>/dev/null || true
exit 0

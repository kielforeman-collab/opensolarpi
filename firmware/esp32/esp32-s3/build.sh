#!/usr/bin/env bash
# firmware/esp32/esp32-s3/build.sh — build the ESP32-S3 CrowPanel variant.
#
# Thin wrapper over firmware/esp32/esp32-s3/crowpanel/build.sh, which stays
# the single source of truth for the build. Exists so every firmware
# subfolder has the same entry point (`./build.sh`) and the same logging /
# timing / summary behaviour as the P4 and whole-firmware wrappers.
#
# Usage: firmware/esp32/esp32-s3/build.sh [--timings] [--dry-run] [--help]
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../../../scripts/build-common.sh
source "$SCRIPT_DIR/../../../scripts/build-common.sh"

TIMINGS=0 DRY_RUN=0
while [ $# -gt 0 ]; do
    case "$1" in
        --timings) TIMINGS=1 ;;
        --dry-run) DRY_RUN=1 ;;
        --help|-h)
            echo "Usage: firmware/esp32/esp32-s3/build.sh [--timings] [--dry-run]"
            echo "Builds crowpanel (see header)."
            exit 0 ;;
        *) echo "error: unknown option '$1'" >&2; exit 2 ;;
    esac
    shift
done

export TMPDIR="${TMPDIR:-$HOME/tmp-build}"
mkdir -p "$TMPDIR" "$LOG_DIR"

CROW_DIR="$ROOT/firmware/esp32/esp32-s3/crowpanel"

if [ "$DRY_RUN" -eq 1 ]; then
    echo "dry run — nothing will be built. Would run:"
    echo "  crowpanel: bash $CROW_DIR/build.sh"
    exit 0
fi

START_ALL="$(now_s)"
echo "ESP32-S3 firmware build — crowpanel"
echo "logs: $LOG_DIR"

run_part_bg crowpanel "$LOG_DIR/firmware-crowpanel.log" bash "$CROW_DIR/build.sh"

FAILURES=0
wait_parts || FAILURES=$?

print_summary "S3 firmware summary"
echo "elapsed (wall clock): $(fmt_dur $(( $(now_s) - START_ALL )))"
[ "$TIMINGS" -eq 1 ] && write_timings_tsv

if [ "$FAILURES" -gt 0 ]; then
    print_failed_tails
    echo
    echo "S3 FIRMWARE BUILD FAILED — see logs in $LOG_DIR" >&2
    exit 1
fi

echo
echo "S3 FIRMWARE BUILD OK — outputs:"
ls -l "$CROW_DIR"/dist/*.bin 2>/dev/null || true
exit 0

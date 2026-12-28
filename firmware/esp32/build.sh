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
#   firmware/esp32/build.sh --test   (host test suites, all variants)
#   ./build.sh --firmware            (from the repo root, same thing)
#
# Needs the ESP toolchains on the build machine (ESP-IDF v5.5.5, espup
# `esp` toolchain for the S3). No `cargo clean` — incremental.
# The ESP-IDF C parts are built by cmake and do not use sccache/mold.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../../scripts/build-common.sh
source "$SCRIPT_DIR/../../scripts/build-common.sh"

TIMINGS=0 DRY_RUN=0 TEST=0
while [ $# -gt 0 ]; do
    case "$1" in
        --timings) TIMINGS=1 ;;
        --test) TEST=1 ;;
        --dry-run) DRY_RUN=1 ;;
        --help|-h)
            echo "Usage: firmware/esp32/build.sh [--timings] [--dry-run] [--test]"
            echo "Builds slint + agc + crowpanel in parallel (see header)."
            echo "--test runs every host test suite instead (no ESP toolchain)."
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

if [ "$TEST" -eq 1 ]; then
    # Host test suites for every variant + shared crates, one command.
    # The firmware crates default to their ESP target (.cargo/config.toml),
    # so the host target is explicit; slint tests its lib half (the bin
    # is ESP-only, harness = false) plus the simulator crate.
    HOST_TARGET="$(rustc -vV 2>/dev/null | sed -n 's/^host: //p')"
    HOST_TARGET="${HOST_TARGET:-x86_64-unknown-linux-gnu}"
    echo "ESP32 firmware host tests — target $HOST_TARGET"
    FAILURES=0
    run_suite() {
        local name="$1" dir="$2"; shift 2
        echo
        echo "== $name: cargo test $* (in $dir)"
        if (cd "$dir" && cargo test --locked --target "$HOST_TARGET" "$@"); then
            echo "== $name: OK"
        else
            echo "== $name: FAILED" >&2
            FAILURES=$((FAILURES + 1))
        fi
    }
    run_suite model     "$ROOT/firmware/esp32/common/model"
    run_suite common    "$ROOT/firmware/esp32/common"
    run_suite common-ui "$ROOT/firmware/esp32/common-ui"
    run_suite common-net "$ROOT/firmware/esp32/common-net"
    run_suite profiles  "$ROOT/firmware/esp32/profiles"
    run_suite crowpanel "$CROW_DIR"
    run_suite crowpanel-480x320 "$CROW_DIR" --features panel-480x320
    run_suite agc       "$AGC_DIR"
    run_suite agc-800x480 "$AGC_DIR" --features panel-800x480
    run_suite slint     "$SLINT_DIR" --lib
    run_suite slint-simulator "$SLINT_DIR/simulator"
    echo
    if [ "$FAILURES" -gt 0 ]; then
        echo "HOST TESTS FAILED: $FAILURES suite(s) failed" >&2
        exit 1
    fi
    echo "HOST TESTS OK — all suites passed"
    exit 0
fi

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

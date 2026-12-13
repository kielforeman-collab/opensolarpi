#!/usr/bin/env bash
# build.sh — master build script for the whole OpenSolarPi project.
#
# Builds the Pi daemon workspace, the Svelte 5 PWA, and all three ESP32
# firmware variants. Independent parts run in parallel (daemon, web, and
# firmware use separate target dirs / workspaces), each with its own log
# file under build-logs/, and a summary at the end names every part, its
# status, its wall time, and where its output went.
#
# Incremental by design: nothing here runs `cargo clean` or wipes a build
# dir. A repeat run after a one-line change rebuilds only what changed.
# Host-side cargo builds use sccache + mold when installed (best-effort);
# ESP-target firmware builds do not — the ESP-IDF C parts never see
# RUSTFLAGS and the esp toolchains are not wrapped.
#
# Usage:
#   ./build.sh                        build everything (daemon + web + firmware)
#   ./build.sh --daemon               daemon workspace only
#   ./build.sh --web                  PWA only
#   ./build.sh --firmware             firmware variants only
#   ./build.sh --firmware-only        same as --firmware (explicit form)
#   ./build.sh --daemon --web         any combination
#   ./build.sh --release              daemon with full-LTO [profile.release]
#                                     (default is release-fast: no LTO,
#                                     16 codegen units — minutes, not ~10)
#   ./build.sh --timings              also write build-logs/timings.tsv
#   ./build.sh --jobs N               cargo build jobs (default: nproc)
#   ./build.sh --dry-run              print what would run, run nothing
#   ./build.sh --help
#
# Outputs:
#   daemon:   target/release-fast/opensolarpi | oscli | opensolar-sim
#             (or target/release/* with --release)
#   web:      web/build/ (served by the daemon on :8080)
#   firmware: firmware/esp32/esp32-p4/slint/dist/*.bin
#             firmware/esp32/esp32-p4/agc/dist/*.bin (1280x800 + 800x480)
#             firmware/esp32/esp32-s3/crowpanel/dist/*.bin
#
# Exit code is 0 only when every selected part succeeds. On failure the
# summary names the failed part(s) and prints the tail of their log(s).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/build-common.sh
source "$SCRIPT_DIR/scripts/build-common.sh"

usage() {
    cat <<'EOF'
Usage: ./build.sh [options]

Builds the whole OpenSolarPi project: Pi daemon workspace, Svelte 5 PWA,
and all three ESP32 firmware variants. Independent parts run in parallel,
each logged to build-logs/, with a summary at the end.

  (no options)            build everything (daemon + web + firmware)
  --daemon                daemon workspace only
  --web                   PWA only
  --firmware              firmware variants only
  --firmware-only         same as --firmware (explicit form)
  --release               daemon with full-LTO [profile.release]
                          (default is release-fast: no LTO, 16 codegen units)
  --timings               also write build-logs/timings.tsv
  --jobs N                cargo build jobs (default: nproc)
  --dry-run               print what would run, run nothing
  --help                  this help

Exit code is 0 only when every selected part succeeds.
EOF
    exit "${1:-0}"
}

# ---------------------------------------------------------------------------
# Options
# ---------------------------------------------------------------------------

DO_DAEMON=0 DO_WEB=0 DO_FIRMWARE=0
PROFILE="release-fast"
TIMINGS=0 DRY_RUN=0
JOBS="$(nproc 2>/dev/null || echo 4)"

while [ $# -gt 0 ]; do
    case "$1" in
        --all)          DO_DAEMON=1; DO_WEB=1; DO_FIRMWARE=1 ;;
        --daemon)       DO_DAEMON=1 ;;
        --web)          DO_WEB=1 ;;
        --firmware|--firmware-only) DO_FIRMWARE=1 ;;
        --release)      PROFILE="release" ;;
        --timings)      TIMINGS=1 ;;
        --jobs)         JOBS="${2:?--jobs needs a number}"; shift ;;
        --jobs=*)       JOBS="${1#--jobs=}" ;;
        --dry-run)      DRY_RUN=1 ;;
        --help|-h)      usage 0 ;;
        *) echo "error: unknown option '$1' (see --help)" >&2; exit 2 ;;
    esac
    shift
done

# Default: everything.
if [ "$DO_DAEMON$DO_WEB$DO_FIRMWARE" = "000" ]; then
    DO_DAEMON=1; DO_WEB=1; DO_FIRMWARE=1
fi

# /tmp is a 512 MB tmpfs on some machines — keep cargo temp files on disk.
export TMPDIR="${TMPDIR:-$HOME/tmp-build}"
mkdir -p "$TMPDIR" "$LOG_DIR"

# ---------------------------------------------------------------------------
# Part commands (each runs in its own directory, logs to build-logs/)
# ---------------------------------------------------------------------------

build_daemon() {
    ensure_cargo
    setup_host_speed_stack
    cd "$ROOT"
    echo "cargo build --profile $PROFILE --locked --bin opensolarpi --bin oscli --bin opensolar-sim (jobs=$JOBS)"
    CARGO_BUILD_JOBS="$JOBS" cargo build --profile "$PROFILE" --locked \
        --bin opensolarpi --bin oscli --bin opensolar-sim
}

build_web() {
    need_cmd node "install Node.js"
    need_cmd npm "install Node.js"
    cd "$ROOT/web"
    # node_modules goes stale whenever package.json / package-lock.json
    # change after the last install (npm stamps node_modules with the lock
    # file it installed from). Reinstall instead of failing on a missing
    # dependency that was added since the last `npm ci`.
    if [ ! -d node_modules ] || [ package-lock.json -nt node_modules/.package-lock.json ]; then
        echo "node_modules missing or stale — installing with npm ci first"
        npm ci
    fi
    echo "npm run build"
    npm run build
}

build_firmware() {
    # The firmware wrapper parallelises the three variants itself and
    # prints its own summary; its log is captured here like any part.
    bash "$ROOT/firmware/esp32/build.sh"
}

# ---------------------------------------------------------------------------
# Dry run: show the plan, run nothing.
# ---------------------------------------------------------------------------

if [ "$DRY_RUN" -eq 1 ]; then
    echo "dry run — nothing will be built. Selected parts:"
    [ "$DO_DAEMON" -eq 1 ]   && echo "  daemon:   cargo build --profile $PROFILE --locked --bin opensolarpi --bin oscli --bin opensolar-sim"
    [ "$DO_WEB" -eq 1 ]      && echo "  web:      (cd web && npm run build)"
    [ "$DO_FIRMWARE" -eq 1 ] && bash "$ROOT/firmware/esp32/build.sh" --dry-run
    exit 0
fi

# ---------------------------------------------------------------------------
# Run selected parts in parallel.
# ---------------------------------------------------------------------------

START_ALL="$(now_s)"
echo "OpenSolarPi build — profile=$PROFILE jobs=$JOBS"
echo "parts: $([ "$DO_DAEMON" -eq 1 ] && echo -n 'daemon ')$( [ "$DO_WEB" -eq 1 ] && echo -n 'web ')$( [ "$DO_FIRMWARE" -eq 1 ] && echo -n 'firmware')"
echo "logs: $LOG_DIR"

[ "$DO_DAEMON" -eq 1 ]   && run_part_bg daemon   "$LOG_DIR/daemon.log"   build_daemon
[ "$DO_WEB" -eq 1 ]      && run_part_bg web      "$LOG_DIR/web.log"      build_web
[ "$DO_FIRMWARE" -eq 1 ] && run_part_bg firmware "$LOG_DIR/firmware.log" build_firmware

FAILURES=0
wait_parts || FAILURES=$?

print_summary "Build summary"
echo "elapsed (wall clock): $(fmt_dur $(( $(now_s) - START_ALL )))"
[ "$TIMINGS" -eq 1 ] && write_timings_tsv

if [ "$FAILURES" -gt 0 ]; then
    print_failed_tails
    echo
    echo "BUILD FAILED: $FAILURES part(s) failed — see logs in $LOG_DIR" >&2
    exit 1
fi

echo
echo "BUILD OK — outputs:"
[ "$DO_DAEMON" -eq 1 ] && ls -l "$ROOT/target/$PROFILE/opensolarpi" "$ROOT/target/$PROFILE/oscli" "$ROOT/target/$PROFILE/opensolar-sim" 2>/dev/null
[ "$DO_WEB" -eq 1 ]    && echo "  web:      $ROOT/web/build/"
[ "$DO_FIRMWARE" -eq 1 ] && {
    echo "  firmware: $ROOT/firmware/esp32/esp32-p4/slint/dist/"
    echo "            $ROOT/firmware/esp32/esp32-p4/agc/dist/"
    echo "            $ROOT/firmware/esp32/esp32-s3/crowpanel/dist/"
}
exit 0

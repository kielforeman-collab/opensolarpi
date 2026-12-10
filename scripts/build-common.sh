# build-common.sh — shared helpers for the OpenSolarPi build scripts.
#
# Sourced, never executed directly. Every build script in the repo sources
# this file and gets the same parallel runner, per-part logs, timing, and
# summary table, so a failure in one part is never hidden behind another
# part's output.
#
# Layout contract: this file lives at <repo-root>/scripts/build-common.sh.
# ROOT is derived from this file's own location, so scripts work no matter
# which directory they are invoked from.
#
# Speed stack (host-side cargo builds only): when sccache and/or mold are
# installed they are used, best-effort, with a silent fallback to the plain
# toolchain. ESP-target firmware builds do NOT get this — the ESP-IDF C
# parts are built by cmake and never see RUSTFLAGS, and the Xtensa/RISC-V
# esp toolchains are not wrapped.

# Guard against double-sourcing.
[ -n "${_BUILD_COMMON_SOURCED:-}" ] && return 0
_BUILD_COMMON_SOURCED=1

BUILD_COMMON_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$BUILD_COMMON_DIR/.." && pwd)"
LOG_DIR="$ROOT/build-logs"

# ---------------------------------------------------------------------------
# Basics
# ---------------------------------------------------------------------------

# now_s: epoch seconds, for wall-time measurement.
now_s() { date +%s; }

# fmt_dur <seconds>: 3661 -> "1h01m01s", 65 -> "1m05s", 9 -> "9s".
fmt_dur() {
    local s="${1:-0}" h m
    h=$(( s / 3600 )); m=$(( (s % 3600) / 60 )); s=$(( s % 60 ))
    if [ "$h" -gt 0 ]; then
        printf '%dh%02dm%02ds' "$h" "$m" "$s"
    elif [ "$m" -gt 0 ]; then
        printf '%dm%02ds' "$m" "$s"
    else
        printf '%ds' "$s"
    fi
}

# need_cmd <cmd> [<hint>]: die with a clear message when a tool is missing.
need_cmd() {
    local cmd="$1" hint="${2:-}"
    if ! command -v "$cmd" >/dev/null 2>&1; then
        echo "error: '$cmd' not found on PATH${hint:+ — $hint}" >&2
        exit 1
    fi
}

# ensure_cargo: cargo is expected at ~/.cargo/bin on dev machines; add it
# when it is not already on PATH instead of failing outright.
ensure_cargo() {
    if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
        export PATH="$HOME/.cargo/bin:$PATH"
    fi
    need_cmd cargo "install the Rust toolchain (rustup) or add ~/.cargo/bin to PATH"
}

# ---------------------------------------------------------------------------
# Speed stack (host-side only)
# ---------------------------------------------------------------------------

# setup_host_speed_stack: enable sccache + mold for host cargo builds when
# present. Prints one line describing what was enabled. Never fails.
# Sets RUSTC_WRAPPER and appends to RUSTFLAGS; callers that run ESP-target
# builds must NOT call this (or must unset the vars afterwards).
setup_host_speed_stack() {
    local notes=()
    if command -v sccache >/dev/null 2>&1; then
        export RUSTC_WRAPPER=sccache
        notes+=("sccache")
    fi
    if command -v mold >/dev/null 2>&1 || command -v ld.mold >/dev/null 2>&1; then
        export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-fuse-ld=mold"
        notes+=("mold")
    fi
    if [ "${#notes[@]}" -gt 0 ]; then
        echo "speed stack: ${notes[*]} (host cargo builds only)"
    else
        echo "speed stack: none found (plain cargo; install sccache/mold to speed up host builds)"
    fi
}

# ---------------------------------------------------------------------------
# Parallel runner
# ---------------------------------------------------------------------------
#
# Parts run in the background with stdout+stderr captured to one log file
# each under $LOG_DIR. wait_parts then collects exit codes and durations.
# Parts are independent by construction (separate target dirs / workspaces),
# so running them together is safe; a failure in one part never aborts
# another, but the overall exit code is non-zero and the summary names
# every failed part plus the tail of its log.
#
# Usage:
#   run_part_bg <name> <logfile> <cmd...>
#   ...
#   wait_parts   # returns number of failed parts (0 = all good)
#   print_summary
#   [ "$failures" -gt 0 ] && print_failed_tails

declare -a _PART_NAMES=()
declare -a _PART_PIDS=()
declare -a _PART_LOG=()
declare -a _PART_STATUS=()
declare -a _PART_SECS=()

run_part_bg() {
    local name="$1" logfile="$2"
    shift 2
    mkdir -p "$LOG_DIR"
    rm -f "$LOG_DIR/.$name.done"
    {
        echo "--- $name --- started $(date '+%H:%M:%S') — log: $logfile"
        echo "cmd: $*"
    } >> "$logfile"
    # Each part runs in a subshell that records its own exit code and wall
    # time to a .done file when it finishes. wait_parts reads those files
    # instead of timing sequential `wait` calls — otherwise a part that
    # fails fast would be charged for a slow part that finished first.
    (
        # The parent runs under `set -e`; a failing part must NOT kill this
        # subshell before it records the exit code.
        set +e
        _bg_start="$(now_s)"
        "$@" >>"$logfile" 2>&1
        _bg_rc=$?
        printf '%s %s\n' "$_bg_rc" "$(( $(now_s) - _bg_start ))" > "$LOG_DIR/.$name.done"
    ) &
    _PART_NAMES+=("$name")
    _PART_PIDS+=("$!")
    _PART_LOG+=("$logfile")
    _PART_STATUS+=("RUNNING")
    _PART_SECS+=("0")
}

# wait_parts: wait for every started part, record status + seconds from
# each part's own .done file. Returns failure count.
wait_parts() {
    local i rc secs failures=0 done_file
    wait
    for i in "${!_PART_NAMES[@]}"; do
        done_file="$LOG_DIR/.${_PART_NAMES[$i]}.done"
        if [ -f "$done_file" ]; then
            read -r rc secs < "$done_file"
        else
            rc=127; secs=0
        fi
        _PART_SECS[$i]="$secs"
        if [ "$rc" -eq 0 ]; then
            _PART_STATUS[$i]="OK"
        else
            _PART_STATUS[$i]="FAIL($rc)"
            failures=$(( failures + 1 ))
        fi
    done
    return "$failures"
}

# print_summary [title]: one table row per part: name, status, time, log.
print_summary() {
    local title="${1:-Build summary}"
    local total=0 i
    echo
    echo "== $title =="
    printf '%-12s %-10s %-10s %s\n' "part" "status" "time" "log"
    for i in "${!_PART_NAMES[@]}"; do
        total=$(( total + _PART_SECS[$i] ))
        printf '%-12s %-10s %-10s %s\n' \
            "${_PART_NAMES[$i]}" "${_PART_STATUS[$i]}" \
            "$(fmt_dur "${_PART_SECS[$i]}")" "${_PART_LOG[$i]}"
    done
    echo "parts total (sum of wall times): $(fmt_dur "$total")"
}

# print_failed_tails: last 30 lines of each failed part's log, so the
# failure is visible without hunting through log files.
print_failed_tails() {
    local i
    for i in "${!_PART_NAMES[@]}"; do
        case "${_PART_STATUS[$i]}" in
            FAIL*)
                echo
                echo "!! ${_PART_NAMES[$i]} FAILED — last 30 lines of ${_PART_LOG[$i]}:"
                tail -n 30 "${_PART_LOG[$i]}"
                ;;
        esac
    done
}

# write_timings_tsv: machine-readable timings for --timings mode.
write_timings_tsv() {
    local out="$LOG_DIR/timings.tsv" i
    {
        printf 'part\tstatus\tseconds\n'
        for i in "${!_PART_NAMES[@]}"; do
            printf '%s\t%s\t%s\n' "${_PART_NAMES[$i]}" "${_PART_STATUS[$i]}" "${_PART_SECS[$i]}"
        done
    } > "$out"
    echo "timings written to $out"
}

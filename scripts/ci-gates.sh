#!/usr/bin/env bash
# scripts/ci-gates.sh — run the Phase 3.1 CI gates locally.
#
# Development builds happen on the VM/desktop, CI is the final check
# (Kiel's rule), so every gate in .github/workflows/ci-and-release.yml
# has an exact local equivalent here. Keep the two in sync: a gate
# added to CI without a section here (or vice versa) is a bug.
#
# Usage:
#   scripts/ci-gates.sh              # all gates
#   scripts/ci-gates.sh --fmt --web  # selected gates
# Gates: fmt clippy web mobile test xanbus egui firmware audit build
#
# Every selected gate runs even if an earlier one fails; the summary
# at the end lists PASS/FAIL per gate and the exit code is non-zero
# if any gate failed. Nothing is skipped silently: a missing tool
# (e.g. cargo-audit) fails its gate with an install hint.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# Standalone crates outside the root workspace (kept, not deleted —
# pi-native/mobile/egui-fallback removal is Kiel's decision, not a
# lint fix). fmt covers all of them; clippy -D covers the ones whose
# warning count is at zero (egui/pi-native are check/test gates).
FMT_MANIFESTS=(
    xanbus-scanner xanbus-emu pi-native-egui pi-native
    firmware/esp32/common firmware/esp32/common/model
    firmware/esp32/common-ui firmware/esp32/common-net
    firmware/esp32/profiles
)
CLIPPY_MANIFESTS=(
    xanbus-scanner xanbus-emu
    firmware/esp32/common firmware/esp32/common/model
    firmware/esp32/common-ui firmware/esp32/common-net
    firmware/esp32/profiles
)
# Workspace crates, one `cargo test -p` each — the same split the CI
# matrix uses, so one slow crate cannot time out the whole suite.
TEST_CRATES=(
    opensolar-core opensolar-hal opensolar-drivers opensolar-storage
    opensolar-automation opensolar-mqtt opensolar-alerts opensolar-sys
    opensolar-plugins opensolar-offgrid opensolar-api
    opensolar-mcp-server opensolar-voice opensolar-sim oscli
)

gate_fmt() {
    cargo fmt --all -- --check || return 1
    local m
    for m in "${FMT_MANIFESTS[@]}"; do
        cargo fmt --manifest-path "$m/Cargo.toml" -- --check || return 1
    done
}

gate_clippy() {
    cargo clippy --workspace --all-targets --locked -- \
        -D warnings || return 1
    local m
    for m in "${CLIPPY_MANIFESTS[@]}"; do
        cargo clippy --manifest-path "$m/Cargo.toml" --all-targets \
            --locked -- -D warnings || return 1
    done
}

gate_web() {
    (cd web && npm ci && npm run check && npm test \
        && npm run layouts:chrome:check && npm run build)
}

gate_mobile() {
    (cd mobile && npm ci && npm run typecheck && npm test)
}

gate_test() {
    local c
    for c in "${TEST_CRATES[@]}"; do
        # Voice load tests spawn the real MCP server binary.
        if [ "$c" = opensolar-voice ]; then
            cargo build -p opensolar-mcp-server --locked || return 1
        fi
        echo "== cargo test -p $c"
        cargo test -p "$c" --locked || return 1
    done
}

gate_xanbus() {
    cargo test --manifest-path xanbus-scanner/Cargo.toml --locked || return 1
    cargo test --manifest-path xanbus-emu/Cargo.toml --locked
}

gate_egui() {
    cargo test --manifest-path pi-native-egui/Cargo.toml --locked
}

gate_firmware() {
    bash firmware/esp32/build.sh --test
}

gate_audit() {
    if ! command -v cargo-audit >/dev/null 2>&1; then
        echo "cargo-audit not installed: cargo install cargo-audit --locked" >&2
        return 1
    fi
    # Advisory ignores live in .cargo/audit.toml (allowlist process:
    # docs/ci-audit-allowlist.md). No `|| true` anywhere.
    local attempt
    for attempt in 1 2 3; do
        cargo audit && break
        [ "$attempt" = 3 ] && return 1
        sleep 10
    done
    # Standalone crates have their own lockfiles (audit-verification
    # §4#4): audit every one, same allowlist (.cargo/audit.toml).
    local lock
    for lock in \
        xanbus-scanner xanbus-emu pi-native-egui pi-native \
        firmware/esp32/common firmware/esp32/common/model \
        firmware/esp32/common-ui firmware/esp32/common-net \
        firmware/esp32/profiles firmware/esp32/esp32-p4/agc \
        firmware/esp32/esp32-p4/slint \
        firmware/esp32/esp32-p4/slint/simulator \
        firmware/esp32/esp32-s3/crowpanel; do
        echo "== cargo audit --file $lock/Cargo.lock"
        cargo audit --file "$lock/Cargo.lock" || return 1
    done
    (cd web && npm audit --omit=dev --audit-level=high) || return 1
    # Mobile: production deps only (Capacitor 9 since Phase 3.2;
    # see docs/ci-audit-allowlist.md).
    (cd mobile && npm audit --omit=dev --audit-level=high)
}

gate_build() {
    cargo build --profile release-fast --locked \
        --bin opensolarpi --bin oscli --bin opensolar-sim \
        --bin opensolarpi-voice --bin opensolarpi-mcp-server
}

ALL_GATES=(fmt clippy web mobile test xanbus egui firmware audit build)
SELECTED=()
for arg in "$@"; do
    case "$arg" in
        --fmt|--clippy|--web|--mobile|--test|--xanbus|--egui|--firmware|--audit|--build)
            SELECTED+=("${arg#--}") ;;
        --all) SELECTED=("${ALL_GATES[@]}") ;;
        -h|--help)
            sed -n '2,20p' "${BASH_SOURCE[0]}"; exit 0 ;;
        *)
            echo "unknown gate: $arg (try --help)" >&2; exit 2 ;;
    esac
done
[ "${#SELECTED[@]}" -eq 0 ] && SELECTED=("${ALL_GATES[@]}")

FAILED=()
for gate in "${SELECTED[@]}"; do
    echo
    echo "===== gate: $gate ====="
    if "gate_$gate"; then
        echo "----- $gate: PASS"
    else
        echo "----- $gate: FAIL"
        FAILED+=("$gate")
    fi
done

echo
if [ "${#FAILED[@]}" -eq 0 ]; then
    echo "CI GATES OK — ${SELECTED[*]}"
else
    echo "CI GATES FAILED: ${FAILED[*]}" >&2
    exit 1
fi

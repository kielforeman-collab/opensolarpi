#!/usr/bin/env bash
# OpenSolarPi one-command installer for Raspberry Pi OS Lite 64-bit (arm64).
#
#   curl -fsSL https://raw.githubusercontent.com/kielforeman-collab/opensolarpi/main/install/install-pi.sh | sudo bash
#
# Or, from a local checkout:
#   sudo ./install/install-pi.sh [--version 0.4.0] [--deb path/to/opensolarpi_0.4.0_arm64.deb]
#                               [--from-source] [--with-mqtt] [--no-start]
#
# What it does:
#   1. Checks this is a 64-bit Debian-based Pi OS (arm64).
#   2. Installs runtime deps (avahi-daemon for opensolar.local mDNS, curl,
#      ca-certificates, jq, udev). Optionally mosquitto (--with-mqtt).
#   3. Installs the .deb from the latest GitHub release (SHA-256 verified),
#      a local --deb file, or --from-source builds one with build-deb.sh.
#   4. The .deb's postinst creates the `opensolar` system user, installs the
#      systemd unit + udev rules, and enables/starts the service.
#   5. Waits for the health endpoint and prints the URL + first-run steps.
#
# No default passwords: the web UI's first-run admin setup uses a one-time
# bootstrap token (24 h) written to /var/lib/opensolarpi/keys/admin.token.
# If you flashed the pi-gen image, its OS user `opensolar` ships with the
# well-known password `opensolar` — change it on first login (`passwd`).
set -euo pipefail

REPO="kielforeman-collab/opensolarpi"
VERSION="${OPENSOLAR_VERSION:-}"
DEB_PATH="${OPENSOLAR_DEB:-}"
FROM_SOURCE=0
WITH_MQTT=0
NO_START=0

usage() {
    echo "Usage: $0 [--version X.Y.Z] [--deb PATH] [--from-source] [--with-mqtt] [--no-start]"
    exit 2
}

while [ $# -gt 0 ]; do
    case "$1" in
        --version) VERSION="$2"; shift 2 ;;
        --deb) DEB_PATH="$2"; shift 2 ;;
        --from-source) FROM_SOURCE=1; shift ;;
        --with-mqtt) WITH_MQTT=1; shift ;;
        --no-start) NO_START=1; shift ;;
        -h|--help) usage ;;
        *) echo "Unknown option: $1" >&2; usage ;;
    esac
done

log() { echo "[install-pi] $*"; }
die() { echo "[install-pi] ERROR: $*" >&2; exit 1; }

[ "$(id -u)" -eq 0 ] || die "run as root (sudo bash install-pi.sh)."
command -v curl >/dev/null 2>&1 || die "curl is required."

# --- Platform checks (fail loudly, before touching anything) -----------------
ARCH="$(uname -m)"
[ "${ARCH}" = "aarch64" ] || die "this installer is for 64-bit ARM (aarch64); this machine is ${ARCH}."
if [ -r /etc/os-release ]; then
    # shellcheck disable=SC1091
    . /etc/os-release
    case "${ID_LIKE:-} ${ID:-}" in
        *debian*|*raspbian*) : ;;
        *) die "unsupported OS '${ID:-unknown}' — Raspberry Pi OS Lite 64-bit (Debian-based) is required." ;;
    esac
else
    die "cannot detect the OS (/etc/os-release missing)."
fi
command -v systemctl >/dev/null 2>&1 || die "systemd is required."

# --- Runtime dependencies ----------------------------------------------------
log "Installing runtime dependencies (avahi-daemon, curl, ca-certificates, jq, udev)…"
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq avahi-daemon ca-certificates curl jq udev
if [ "${WITH_MQTT}" -eq 1 ]; then
    log "Installing mosquitto (local MQTT broker)…"
    apt-get install -y -qq mosquitto
    systemctl enable mosquitto.service >/dev/null 2>&1 || true
    systemctl start mosquitto.service >/dev/null 2>&1 || true
fi

# --- Obtain the .deb ---------------------------------------------------------
WORKDIR="$(mktemp -d /tmp/opensolarpi-install.XXXXXX)"
trap 'rm -rf "${WORKDIR}"' EXIT

if [ -n "${DEB_PATH}" ]; then
    [ -f "${DEB_PATH}" ] || die "--deb file not found: ${DEB_PATH}"
    DEB_FILE="${DEB_PATH}"
elif [ "${FROM_SOURCE}" -eq 0 ]; then
    log "Fetching the latest release .deb from GitHub…"
    if [ -z "${VERSION}" ]; then
        VERSION="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
            | grep -m1 '"tag_name"' | sed -E 's/.*"v?([^"]+)".*/\1/')"
        [ -n "${VERSION}" ] || die "could not determine the latest release (no network? no releases yet?). Try --from-source."
    fi
    DEB_FILE="${WORKDIR}/opensolarpi_${VERSION}_arm64.deb"
    DEB_URL="https://github.com/${REPO}/releases/download/v${VERSION}/opensolarpi_${VERSION}_arm64.deb"
    if ! curl -fsSL -o "${DEB_FILE}" "${DEB_URL}"; then
        die "no .deb for v${VERSION} at ${DEB_URL} — try --from-source to build one on this Pi."
    fi
    # Verify SHA-256 when the release publishes SHA256SUMS.txt (best effort).
    if curl -fsSL -o "${WORKDIR}/SHA256SUMS.txt" \
        "https://github.com/${REPO}/releases/download/v${VERSION}/SHA256SUMS.txt" 2>/dev/null; then
        (cd "${WORKDIR}" && sha256sum -c --quiet --ignore-missing SHA256SUMS.txt) \
            || die "SHA-256 verification failed for ${DEB_FILE} — refusing to install."
        log "SHA-256 verified."
    else
        log "WARNING: no SHA256SUMS.txt published for v${VERSION}; continuing without checksum verification."
    fi
fi

if [ "${FROM_SOURCE}" -eq 1 ]; then
    log "Building from source on this Pi (this takes a while — 20+ min on a Pi 4/5)…"
    apt-get install -y -qq git build-essential pkg-config libssl-dev
    if ! command -v cargo >/dev/null 2>&1; then
        curl -fsSL https://sh.rustup.rs | sh -s -- -y --default-toolchain stable --profile minimal
        # shellcheck disable=SC1091
        . "${HOME}/.cargo/env"
    fi
    if ! command -v node >/dev/null 2>&1; then
        curl -fsSL https://deb.nodesource.com/setup_22.x | bash -
        apt-get install -y -qq nodejs
    fi
    SRC="${WORKDIR}/src"
    git clone --depth 1 "https://github.com/${REPO}.git" "${SRC}"
    cd "${SRC}/web" && npm ci --no-audit --no-fund && npm run build && cd "${SRC}"
    cargo build --release --locked --bin opensolarpi --bin oscli
    ./deploy/build-deb.sh "${VERSION:-0.1.0}" arm64 target/release
    DEB_FILE="$(ls "${SRC}"/dist/opensolarpi_*_arm64.deb | head -n1)"
    [ -f "${DEB_FILE}" ] || die "source build did not produce a .deb."
fi

# --- Install -----------------------------------------------------------------
log "Installing ${DEB_FILE}…"
dpkg -i "${DEB_FILE}" || apt-get install -f -y -qq   # pull in any missing Depends
dpkg -i "${DEB_FILE}"   # second pass: succeeds once deps are present

if [ "${NO_START}" -eq 0 ]; then
    systemctl daemon-reload
    systemctl enable opensolarpi.service >/dev/null
    if systemctl is-active -q opensolarpi.service; then
        systemctl restart opensolarpi.service
    else
        systemctl start opensolarpi.service
    fi
    log "Waiting for the daemon to answer health checks…"
    for i in $(seq 1 30); do
        if curl -fsS --max-time 2 http://127.0.0.1:8080/api/v1/health >/dev/null 2>&1; then
            break
        fi
        [ "${i}" -eq 30 ] && die "service started but http://127.0.0.1:8080/api/v1/health never answered — see: journalctl -u opensolarpi.service"
        sleep 1
    done
fi

# --- Done: print the exact URL + first-run steps ------------------------------
IP="$(hostname -I 2>/dev/null | awk '{print $1}')"
echo
echo "OpenSolarPi is installed."
echo "  Open:  http://opensolar.local:8080"
[ -n "${IP}" ] && echo "  or:    http://${IP}:8080"
echo
echo "First run:"
echo "  1. Open the URL above and create your admin password. The one-time"
echo "     bootstrap token (valid 24 h) is in:"
echo "       /var/lib/opensolarpi/keys/admin.token"
if [ -r /var/lib/opensolarpi/keys/admin.token ]; then
    echo "     token: $(cat /var/lib/opensolarpi/keys/admin.token)"
fi
echo "  2. Add your inverter/BMS under Devices (19 built-in profiles; RUiXU RX-12K"
echo "     and EG4 12000XP first-class). Writes stay OFF by default"
echo "     (read_only_mode) until you explicitly enable them."
echo "  3. If you flashed the pi-gen image, change the OS password now: passwd"
echo "  4. Logs: journalctl -u opensolarpi.service -f"

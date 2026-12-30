#!/usr/bin/env bash
# OpenSolarPi one-command installer for Raspberry Pi OS Lite 64-bit (arm64).
#
#   curl -fsSL https://raw.githubusercontent.com/kielforeman-collab/opensolarpi/main/install/install-pi.sh | sudo bash
#
# Or, from a local checkout:
#   sudo ./install/install-pi.sh [--version 0.1.2] [--deb path/to/opensolarpi_0.1.2_arm64.deb]
#                               [--from-source] [--with-mqtt] [--no-start]
#
# What it does:
#   1. Checks this is a 64-bit Debian-based Pi OS (arm64).
#   2. Installs runtime deps (avahi-daemon for opensolar.local mDNS, curl,
#      ca-certificates, jq, udev). Optionally mosquitto (--with-mqtt).
#   3. Installs the ARM64 OTA tarball from the latest GitHub release
#      (SHA-256 verified), a local --deb file, or --from-source builds a
#      .deb with deploy/build-deb.sh. The .deb is no longer published, so
#      the release path is the tarball; releases that predate tarball
#      publishing (v0.1.1) need --from-source.
#   4. The install (tarball or .deb) creates the `opensolar` system user,
#      installs the systemd unit + udev rules, and enables/starts the
#      service.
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
apt-get install -y -qq avahi-daemon ca-certificates curl jq udev ffmpeg alsa-utils python3 python3-venv
if [ "${WITH_MQTT}" -eq 1 ]; then
    log "Installing mosquitto (local MQTT broker)…"
    apt-get install -y -qq mosquitto
    systemctl enable mosquitto.service >/dev/null 2>&1 || true
    systemctl start mosquitto.service >/dev/null 2>&1 || true
fi

# --- Obtain the install artifact ---------------------------------------------
# Release installs use the ARM64 OTA tarball (opensolarpi-<ver>-arm64.tar.gz)
# published by the release workflow. The .deb is no longer published, so the
# release path is the tarball; a local --deb file or --from-source (which
# builds a .deb with deploy/build-deb.sh) still installs via dpkg.
WORKDIR="$(mktemp -d /tmp/opensolarpi-install.XXXXXX)"
trap 'rm -rf "${WORKDIR}"' EXIT
INSTALL_KIND="tarball"

if [ -n "${DEB_PATH}" ]; then
    [ -f "${DEB_PATH}" ] || die "--deb file not found: ${DEB_PATH}"
    DEB_FILE="${DEB_PATH}"
    INSTALL_KIND="deb"
elif [ "${FROM_SOURCE}" -eq 0 ]; then
    log "Fetching the latest release OTA tarball from GitHub…"
    if [ -z "${VERSION}" ]; then
        VERSION="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
            | grep -m1 '"tag_name"' | sed -E 's/.*"v?([^"]+)".*/\1/')"
        [ -n "${VERSION}" ] || die "could not determine the latest release (no network? no releases yet?). Try --from-source."
    fi
    TARBALL_FILE="${WORKDIR}/opensolarpi-${VERSION}-arm64.tar.gz"
    TARBALL_URL="https://github.com/${REPO}/releases/download/v${VERSION}/opensolarpi-${VERSION}-arm64.tar.gz"
    if ! curl -fsSL -o "${TARBALL_FILE}" "${TARBALL_URL}"; then
        die "no OTA tarball for v${VERSION} at ${TARBALL_URL} — the release may predate tarball publishing; try --from-source to build on this Pi."
    fi
    # The release workflow always publishes SHA256SUMS.txt next to the
    # tarball; refuse to install if it is missing or does not cover it.
    if ! curl -fsSL -o "${WORKDIR}/SHA256SUMS.txt" \
        "https://github.com/${REPO}/releases/download/v${VERSION}/SHA256SUMS.txt"; then
        die "no SHA256SUMS.txt published for v${VERSION} — refusing to install an unverified tarball."
    fi
    EXPECTED_HASH="$(grep -F "opensolarpi-${VERSION}-arm64.tar.gz" "${WORKDIR}/SHA256SUMS.txt" | awk '{print $1}' | head -n1)"
    [ -n "${EXPECTED_HASH}" ] || die "SHA256SUMS.txt does not list opensolarpi-${VERSION}-arm64.tar.gz — refusing to install."
    echo "${EXPECTED_HASH}  ${TARBALL_FILE}" | sha256sum -c --quiet - \
        || die "SHA-256 verification failed for ${TARBALL_FILE} — refusing to install."
    log "SHA-256 verified."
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
    cargo build --release --locked --bin opensolarpi --bin oscli --bin opensolarpi-voice --bin opensolarpi-mcp-server
    ./deploy/build-deb.sh "${VERSION:-0.1.2}" arm64 target/release
    DEB_FILE="$(ls "${SRC}"/dist/opensolarpi_*_arm64.deb | head -n1)"
    [ -f "${DEB_FILE}" ] || die "source build did not produce a .deb."
    INSTALL_KIND="deb"
fi

# --- Install -----------------------------------------------------------------
if [ "${INSTALL_KIND}" = "deb" ]; then
    log "Installing ${DEB_FILE}…"
    dpkg -i "${DEB_FILE}" || apt-get install -f -y -qq   # pull in any missing Depends
    dpkg -i "${DEB_FILE}"   # second pass: succeeds once deps are present
else
    # Install from the OTA tarball, mirroring the layout the .deb's postinst
    # and the pi-gen stage (os-image/.../01-install-appliance/00-run.sh)
    # both produce:
    #   /opt/opensolar/versions/<ver>/{opensolarpi,oscli,web/build,profiles}
    #   /opt/opensolar/versions/current -> <ver>
    #   /usr/local/bin/{opensolarpi,oscli}, systemd unit, udev rules,
    #   Avahi service, volatile-journald config.
    log "Installing ${TARBALL_FILE}…"
    OTA_DIR="${WORKDIR}/ota"
    mkdir -p "${OTA_DIR}"
    tar -xzf "${TARBALL_FILE}" -C "${OTA_DIR}"
    # Fail loudly on a missing/empty tarball instead of installing half a system.
    for f in "${OTA_DIR}/opensolarpi" "${OTA_DIR}/oscli" "${OTA_DIR}/web-build/index.html" "${OTA_DIR}/profiles"; do
        [ -e "${f}" ] || die "tarball is missing ${f#${OTA_DIR}/} — refusing to install."
    done
    [ -f "${OTA_DIR}/VERSION" ] || die "tarball has no VERSION file — refusing to install."
    [ "$(cat "${OTA_DIR}/VERSION")" = "${VERSION}" ] || die "tarball VERSION ($(cat "${OTA_DIR}/VERSION")) does not match v${VERSION} — refusing to install."

    # Service user the unit runs as (idempotent; system user, no login).
    if ! getent passwd opensolar >/dev/null 2>&1; then
        useradd --system --home-dir /var/lib/opensolarpi --no-create-home \
            --shell /usr/sbin/nologin --user-group opensolar
    fi
    usermod -aG dialout opensolar || true
    mkdir -p "/opt/opensolar/versions/${VERSION}/web" \
        "/opt/opensolar/versions/${VERSION}/profiles" \
        /opt/opensolar/data /var/lib/opensolarpi /etc/opensolar \
        /etc/systemd/system /etc/udev/rules.d /etc/avahi/services \
        /etc/systemd/journald.conf.d
    cp "${OTA_DIR}/opensolarpi" "${OTA_DIR}/oscli" "/opt/opensolar/versions/${VERSION}/"
    # Voice binaries ride in the tarball too — copy them or the
    # voice blocks below are dead code on a fresh install.
    for f in opensolarpi-voice opensolarpi-mcp-server opensolar-voice-models; do
        if [ -f "${OTA_DIR}/${f}" ]; then
            cp "${OTA_DIR}/${f}" "/opt/opensolar/versions/${VERSION}/"
            chmod +x "/opt/opensolar/versions/${VERSION}/${f}"
            ln -sfn "/opt/opensolar/versions/current/${f}" "/usr/local/bin/${f}"
        fi
    done
    if [ -f "${OTA_DIR}/opensolar-sim" ]; then
        cp "${OTA_DIR}/opensolar-sim" "/opt/opensolar/versions/${VERSION}/"
        ln -sfn "/opt/opensolar/versions/${VERSION}/opensolar-sim" /usr/local/bin/opensolar-sim
    fi
    cp -a "${OTA_DIR}/web-build" "/opt/opensolar/versions/${VERSION}/web/build"
    cp -a "${OTA_DIR}/profiles/." "/opt/opensolar/versions/${VERSION}/profiles/"
    ln -sfn "/opt/opensolar/versions/${VERSION}" /opt/opensolar/versions/current
    ln -sfn /opt/opensolar/versions/current/opensolarpi /usr/local/bin/opensolarpi
    ln -sfn /opt/opensolar/versions/current/oscli /usr/local/bin/oscli
    chown -R opensolar:opensolar /opt/opensolar /var/lib/opensolarpi

    # systemd unit — mirrors deploy/opensolarpi.service; keep in sync.
    cat <<'EOF' > /etc/systemd/system/opensolarpi.service
[Unit]
Description=OpenSolarPi Real-Time Solar Monitoring Daemon
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=opensolar
Group=dialout
WorkingDirectory=/opt/opensolar/versions/current
Environment=OPENSOLAR_BIND=0.0.0.0:8080
Environment=OPENSOLAR_DB=/var/lib/opensolarpi/opensolarpi.db
Environment=OPENSOLAR_WEB_DIR=/opt/opensolar/versions/current/web/build
Environment=OPENSOLAR_PROFILES_DIR=/opt/opensolar/versions/current/profiles
ExecStart=/opt/opensolar/versions/current/opensolarpi
Restart=always
RestartSec=3
MemoryMax=256M
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=multi-user.target
EOF
    # USB-RS485 udev rules — mirrors deploy/99-opensolarpi.rules.
    cat <<'EOF' > /etc/udev/rules.d/99-opensolarpi.rules
# Grant non-root dialout access to FTDI, CH340, and CP2102 USB-RS485 adapters on Raspberry Pi
SUBSYSTEM=="tty", ATTRS{idVendor}=="0403", MODE="0660", GROUP="dialout"
SUBSYSTEM=="tty", ATTRS{idVendor}=="1a86", MODE="0660", GROUP="dialout"
SUBSYSTEM=="tty", ATTRS{idVendor}=="10c4", MODE="0660", GROUP="dialout"
EOF
    # Avahi service — mirrors os-image/stage-opensolar/01-install-appliance/files/opensolar-avahi.service.
    cat <<'EOF' > /etc/avahi/services/opensolar.service
<?xml version="1.0" standalone='no'?>
<!DOCTYPE service-group SYSTEM "avahi-service.dtd">
<service-group>
  <name replace-wildcards="yes">OpenSolarPi on %h</name>
  <service>
    <type>_opensolar._tcp</type>
    <port>8080</port>
    <txt-record>path=/api/v1/health</txt-record>
    <txt-record>product=opensolarpi</txt-record>
  </service>
  <service>
    <type>_http._tcp</type>
    <port>8080</port>
  </service>
</service-group>
EOF
    # Volatile journald — mirrors os-image/stage-opensolar/01-install-appliance/files/journald-volatile.conf.
    cat <<'EOF' > /etc/systemd/journald.conf.d/opensolar-volatile.conf
# OpenSolarPi SD-card protection: keep all systemd logs in RAM (max 32 MB)
[Journal]
Storage=volatile
RuntimeMaxUse=32M
Compress=yes
SyncIntervalSec=300
EOF
    udevadm control --reload-rules || true
    udevadm trigger --subsystem-match=tty --action=add || true
fi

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

# --- Tailscale (Phase 1b #1): primary remote access -------------------------
# The daemon's interactive login needs the `tailscale` binary and a running
# tailscaled. Tailscale is not in Debian's repos, so it is installed from
# the official installer (not a .deb Depends). Then grant the `opensolar`
# daemon user operator rights once (`tailscale set --operator=opensolar`)
# so it can run `tailscale up` with no sudo and no sudoers rule. All of
# this is best-effort: a failure here only means remote access must be set
# up by hand later, it never blocks the install.
if ! command -v tailscale >/dev/null 2>&1; then
    log "Installing Tailscale (remote access)…"
    if curl -fsSL https://tailscale.com/install.sh | sh; then
        log "Tailscale installed."
    else
        log "WARNING: Tailscale install failed — remote access will need manual setup (curl -fsSL https://tailscale.com/install.sh | sh)."
    fi
fi
if command -v tailscale >/dev/null 2>&1; then
    systemctl enable tailscaled.service >/dev/null 2>&1 || true
    systemctl start tailscaled.service >/dev/null 2>&1 || true
    if tailscale set --operator=opensolar >/dev/null 2>&1; then
        log "Granted Tailscale operator rights to user 'opensolar'."
    else
        log "WARNING: could not grant Tailscale operator rights (tailscaled may not be up yet) — run once as root: tailscale set --operator=opensolar"
    fi
fi

# --- Voice runtime (TinyASR/Piper/Needle/wake) ------------------------------
# The first-boot script ships inside the version dir (staged there by
# CI); run it now, best-effort — an offline Pi retries on next boot /
# manual run (`opensolarpi-voice --check` says what's missing).
if [ -x /opt/opensolar/versions/current/opensolar-voice-models ]; then
    log "Installing the voice runtime (TinyASR, Piper, Needle, wake word)…"
    /opt/opensolar/versions/current/opensolar-voice-models || log "WARNING: voice model install did not complete — run 'sudo opensolar-voice-models --force' once the Pi is online."
    ln -sfn /opt/opensolar/versions/current/opensolar-voice-models /usr/local/bin/opensolar-voice-models 2>/dev/null || true
    ln -sfn /opt/opensolar/versions/current/opensolarpi-voice /usr/local/bin/opensolarpi-voice 2>/dev/null || true
    ln -sfn /opt/opensolar/versions/current/opensolarpi-mcp-server /usr/local/bin/opensolarpi-mcp-server 2>/dev/null || true
fi

# --- Voice AI (Phase D): the voice service itself ---------------------------
# Mirrors os-image/stage-opensolar/01-install-appliance/files/opensolarpi-voice.service;
# keep in sync. Read-only, capped at 20% of RAM by the unit
# (MemoryMax=20%), niced down so the daemon keeps priority. A
# mic-less Pi fails fast and stops after 3 tries — plug in a mic and
# `systemctl start opensolarpi-voice`. Guarded by the binary being
# present: an older tarball without voice just skips this block.
if [ -x /opt/opensolar/versions/current/opensolarpi-voice ]; then
    cat <<'EOF' > /etc/systemd/system/opensolarpi-voice.service
[Unit]
Description=OpenSolarPi voice service (voice AI, read-only)
After=network-online.target opensolarpi.service opensolar-voice-models.service
Wants=network-online.target opensolarpi.service
# No Requires= on the daemon: voice is optional and must never block
# boot. If the daemon is down, commands fail until it is back; the
# service itself keeps listening.
# A mic-less Pi (or a missing model) fails fast; try 3 times, then
# stop — never a restart loop spamming the journal. `systemctl start
# opensolarpi-voice` (after plugging in a mic) brings it back.
StartLimitBurst=3
StartLimitIntervalSec=300

[Service]
Type=simple
User=opensolar
Group=audio
WorkingDirectory=/opt/opensolar/versions/current
StateDirectory=opensolarpi opensolarpi/voice
# voice.toml lives at /etc/opensolarpi/voice.toml when you create one;
# a missing file is fine — built-in defaults apply.
Environment=OPENSOLAR_VOICE_CONFIG=/etc/opensolarpi/voice.toml
ExecStart=/opt/opensolar/versions/current/opensolarpi-voice
Restart=on-failure
RestartSec=10
# Phase D: the voice stack can never take the monitor down. The
# cgroup cap is the plan's 20% ceiling (800 MB on 4 GB, 1.6 GB on
# 8 GB); systemd takes the percentage of physical RAM, so one unit
# serves both tiers. There is deliberately no MemoryHigh: the 10%
# figure is a design target, and enforcing it would throttle
# legitimate command bursts (~261 MB active with TinyASR). Voice is niced
# down and low CPU weight so the daemon keeps priority under
# contention (plan §1).
MemoryMax=20%
Nice=5
CPUWeight=10
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=multi-user.target
EOF
    # The voice service runs as user opensolar in group audio so it can
    # open the mic.
    usermod -aG audio opensolar 2>/dev/null || true
    systemctl daemon-reload 2>/dev/null || true
    systemctl enable opensolarpi-voice.service >/dev/null 2>&1 || true
    if [ "${NO_START}" -eq 0 ]; then
        systemctl start opensolarpi-voice.service >/dev/null 2>&1 || log "WARNING: voice service did not start (no mic? no model?) — see: journalctl -u opensolarpi-voice.service"
    fi
fi

# --- Done: print the exact URL + first-run steps ------------------------------
IP="$(hostname -I 2>/dev/null | awk '{print $1}')"
echo
echo "OpenSolarPi is installed."
echo "  Open:  http://opensolar.local:8080"
[ -n "${IP}" ] && echo "  or:    http://${IP}:8080"
echo
echo "First run:"
echo "  1. Scan the QR code on the Pi's screen (or open"
echo "     http://opensolar.local:8080/setup and type the 8-char claim code)"
echo "     to claim the Pi from your phone — no password is needed; the"
echo "     phone gets a device-bound credential automatically."
echo "  2. Or create an admin password in the UI. The one-time bootstrap"
echo "     token (valid 24 h, headless fallback) is in:"
echo "       /var/lib/opensolarpi/keys/admin.token"
if [ -r /var/lib/opensolarpi/keys/admin.token ]; then
    echo "     token: $(cat /var/lib/opensolarpi/keys/admin.token)"
fi
echo "  3. Add your inverter/BMS under Devices (19 built-in profiles; RUiXU RX-12K"
echo "     and EG4 12000XP first-class). Writes stay OFF by default"
echo "     (read_only_mode) until you explicitly enable them."
echo "  4. If you flashed the pi-gen image, change the OS password now: passwd"
echo "  5. Logs: journalctl -u opensolarpi.service -f"

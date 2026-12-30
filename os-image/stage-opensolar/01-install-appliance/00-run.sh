#!/bin/bash -e
# Installs the OpenSolarPi appliance stack into the pi-gen arm64 rootfs.
#
# Version: from $OPENSOLAR_VERSION, else files/dist/VERSION (written by CI),
# else 0.1.2 with a loud warning. The build FAILS (rather than shipping an
# empty image) if files/dist/ is missing the daemon binary or the web UI.

VERSION="${OPENSOLAR_VERSION:-}"
if [ -z "${VERSION}" ] && [ -f "files/dist/VERSION" ]; then
    VERSION="$(cat files/dist/VERSION)"
fi
if [ -z "${VERSION}" ]; then
    echo "WARNING: no OPENSOLAR_VERSION / files/dist/VERSION — using 0.1.2" >&2
    VERSION="0.1.2"
fi

# Fail loudly on a missing/empty staging dir instead of shipping an empty image.
for f in files/dist/opensolarpi files/dist/oscli files/dist/web-build/index.html files/dist/profiles; do
    if [ ! -e "${f}" ]; then
        echo "ERROR: ${f} missing — stage the cross-built arm64 binaries and web/build into files/dist/ first (see os-image/README.md)." >&2
        exit 1
    fi
done

install -d "${ROOTFS_DIR}/opt/opensolar/versions/${VERSION}"
install -d "${ROOTFS_DIR}/opt/opensolar/data"
install -d "${ROOTFS_DIR}/etc/opensolar"
install -d "${ROOTFS_DIR}/etc/systemd/journald.conf.d"
install -d "${ROOTFS_DIR}/etc/avahi/services"
install -d "${ROOTFS_DIR}/etc/udev/rules.d"

# Default HDMI mode = kiosk on first boot (Phase 1 #1): the Pi shows the
# first-run QR screen until a phone claims it; once claimed the daemon
# falls back to the user's HDMI preference (config.appliance.hdmi_mode,
# default `disabled`). The kiosk service is enabled so it can start on
# first boot — opensolar-kiosk.sh still exits unless the mode file says
# `kiosk`, so a claimed Pi with `disabled` preference stays headless.
echo "kiosk" > "${ROOTFS_DIR}/etc/opensolar/hdmi-mode"

# Copy pre-built arm64 binaries, web UI, and YAML profiles staged in files/dist/.
# NOTE: CI stages the web bundle as `web-build`; the daemon expects it at
# `web/build` (OPENSOLAR_WEB_DIR), so rename it on the way in.
cp -a files/dist/opensolarpi files/dist/oscli "${ROOTFS_DIR}/opt/opensolar/versions/${VERSION}/"
if [ -f "files/dist/opensolar-sim" ]; then
    cp -a files/dist/opensolar-sim "${ROOTFS_DIR}/opt/opensolar/versions/${VERSION}/"
fi
# Voice AI (Phase C): the voice service + read-only MCP server ride in
# the same version dir as the daemon. They are staged by CI from the
# same ARM64 build; fail loudly if absent so an image never ships a
# voice stack with no binaries (models/runtime are installed on
# first boot by opensolar-voice-models, below).
for f in files/dist/opensolarpi-voice files/dist/opensolarpi-mcp-server; do
    if [ ! -e "${f}" ]; then
        echo "ERROR: ${f} missing — stage the cross-built arm64 voice binaries into files/dist/ first (see .github/workflows/ci-and-release.yml)." >&2
        exit 1
    fi
done
cp -a files/dist/opensolarpi-voice files/dist/opensolarpi-mcp-server "${ROOTFS_DIR}/opt/opensolar/versions/${VERSION}/"
# PATH symlinks: the voice service spawns the MCP server by bare
# name and the daemon spawns the voice binary — the version dir is
# not on PATH, so without these voice dies at its first spawn.
mkdir -p "${ROOTFS_DIR}/usr/local/bin"
ln -sfn /opt/opensolar/versions/current/opensolarpi-voice "${ROOTFS_DIR}/usr/local/bin/opensolarpi-voice"
ln -sfn /opt/opensolar/versions/current/opensolarpi-mcp-server "${ROOTFS_DIR}/usr/local/bin/opensolarpi-mcp-server"
# The model script also ships inside the version dir (the OTA tarball is
# files/dist tarred up), so install-pi.sh can run it after a tarball
# install on a Pi that was not flashed from the image.
cp -a files/dist/opensolar-voice-models "${ROOTFS_DIR}/opt/opensolar/versions/${VERSION}/"
mkdir -p "${ROOTFS_DIR}/opt/opensolar/versions/${VERSION}/web"
cp -a files/dist/web-build "${ROOTFS_DIR}/opt/opensolar/versions/${VERSION}/web/build"
cp -a files/dist/profiles "${ROOTFS_DIR}/opt/opensolar/versions/${VERSION}/profiles"
ln -sfn "/opt/opensolar/versions/${VERSION}" "${ROOTFS_DIR}/opt/opensolar/versions/current"

# Volatile RAM journald (32MB cap)
install -m 644 files/journald-volatile.conf \
    "${ROOTFS_DIR}/etc/systemd/journald.conf.d/opensolar-volatile.conf"

# Avahi mDNS (_opensolar._tcp -> opensolar.local:8080)
install -m 644 files/opensolar-avahi.service \
    "${ROOTFS_DIR}/etc/avahi/services/opensolar.service"

# USB-RS485 udev rules (FTDI / CH340 / CP2102 -> dialout group).
# Staged into files/ by CI from deploy/99-opensolarpi.rules (see
# .github/workflows/ci-and-release.yml); fail loudly if absent.
[ -f files/99-opensolarpi.rules ] || { echo "ERROR: files/99-opensolarpi.rules missing — stage deploy/99-opensolarpi.rules into files/ first." >&2; exit 1; }
install -m 644 files/99-opensolarpi.rules \
    "${ROOTFS_DIR}/etc/udev/rules.d/99-opensolarpi.rules"

# Local MQTT broker config (mosquitto package is in 00-packages).
# Staged into files/ by CI from deploy/mosquitto.conf.
[ -f files/mosquitto.conf ] || { echo "ERROR: files/mosquitto.conf missing — stage deploy/mosquitto.conf into files/ first." >&2; exit 1; }
install -m 644 files/mosquitto.conf \
    "${ROOTFS_DIR}/etc/mosquitto/conf.d/opensolarpi.conf"

# LAN HTTPS (Phase 2 #16): Caddy terminates TLS on :443 with a self-signed
# (internal CA) certificate, on-demand so the cert matches whatever
# hostname/IP the browser used. The caddy package is in 00-packages
# (Debian trixie main ships 2.6.2). Plain HTTP on :8080 stays the fallback.
# Staged into files/ by CI from deploy/Caddyfile.edge.
[ -f files/Caddyfile.edge ] || { echo "ERROR: files/Caddyfile.edge missing — stage deploy/Caddyfile.edge into files/ first." >&2; exit 1; }
install -d "${ROOTFS_DIR}/etc/caddy"
install -m 644 files/Caddyfile.edge "${ROOTFS_DIR}/etc/caddy/Caddyfile"

# OS password change helper (Phase 2 #15): root-owned script that changes
# ONLY the `opensolar` account, callable by the daemon via one
# single-command NOPASSWD sudoers rule. The sudo package is in
# 00-packages; validate the sudoers file at build time so a typo can
# never ship an image whose daemon cannot change the password (or worse,
# a sudoers file that breaks sudo entirely).
install -m 755 files/opensolar-set-os-password "${ROOTFS_DIR}/usr/local/sbin/opensolar-set-os-password"
install -d "${ROOTFS_DIR}/etc/sudoers.d"
install -m 440 files/opensolar-sudoers "${ROOTFS_DIR}/etc/sudoers.d/opensolar-os-password"

# Watchdog, SoftAP, and Kiosk helper scripts + systemd units
install -m 755 files/opensolar-ota-watchdog.sh "${ROOTFS_DIR}/usr/local/bin/opensolar-ota-watchdog.sh"
install -m 755 files/opensolar-softap.sh "${ROOTFS_DIR}/usr/local/bin/opensolar-softap.sh"
install -m 755 files/opensolar-kiosk.sh "${ROOTFS_DIR}/usr/local/bin/opensolar-kiosk.sh"
install -m 755 files/opensolar-tailscale-operator.sh "${ROOTFS_DIR}/usr/local/bin/opensolar-tailscale-operator.sh"
# Voice: first-boot runtime install (TinyASR pack, Piper, Needle,
# openWakeWord venv). Dirs created here; downloads run once at
# first boot via the oneshot unit below.
install -m 755 files/opensolar-voice-models "${ROOTFS_DIR}/usr/local/bin/opensolar-voice-models"
install -d "${ROOTFS_DIR}/usr/share/opensolarpi/voice/models" "${ROOTFS_DIR}/usr/share/opensolarpi/voice/voices" "${ROOTFS_DIR}/var/lib/opensolarpi/voice"

install -m 644 files/opensolar-ota-watchdog.service "${ROOTFS_DIR}/etc/systemd/system/opensolar-ota-watchdog.service"
install -m 644 files/opensolar-softap.service "${ROOTFS_DIR}/etc/systemd/system/opensolar-softap.service"
install -m 644 files/opensolar-kiosk.service "${ROOTFS_DIR}/etc/systemd/system/opensolar-kiosk.service"
install -m 644 files/opensolar-tailscale-operator.service "${ROOTFS_DIR}/etc/systemd/system/opensolar-tailscale-operator.service"
install -m 644 files/opensolar-voice-models.service "${ROOTFS_DIR}/etc/systemd/system/opensolar-voice-models.service"
# Voice AI (Phase D): the voice service itself — read-only, capped at
# 20% of RAM by the unit (MemoryMax=20%), niced down so the daemon
# keeps priority. Enabled by default; a mic-less Pi fails fast and
# stops after 3 tries (StartLimitBurst in the unit), never a restart
# loop — `systemctl start opensolarpi-voice` after plugging in a mic.
install -m 644 files/opensolarpi-voice.service "${ROOTFS_DIR}/etc/systemd/system/opensolarpi-voice.service"

# Main OpenSolarPi daemon unit pointing through atomic /opt/opensolar/versions/current symlink
cat <<'EOF' > "${ROOTFS_DIR}/etc/systemd/system/opensolarpi.service"
[Unit]
Description=OpenSolarPi Local-First Solar Monitoring & Control Daemon
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=opensolar
Group=dialout
WorkingDirectory=/opt/opensolar/versions/current
Environment=OPENSOLAR_BIND=0.0.0.0:8080
Environment=OPENSOLAR_DB=/opt/opensolar/data/opensolarpi.db
Environment=OPENSOLAR_WEB_DIR=/opt/opensolar/versions/current/web/build
Environment=OPENSOLAR_PROFILES_DIR=/opt/opensolar/versions/current/profiles
# Caddy (Phase 2 #16) reverse-proxies :443 -> 127.0.0.1:8080; trust its
# X-Forwarded-For so the LAN-only first-boot setup / claim gates see the
# real client IP through the proxy. Without this the gates fail closed
# and first-boot setup over https:// breaks.
Environment=OPENSOLAR_TRUSTED_PROXIES=127.0.0.1
ExecStart=/opt/opensolar/versions/current/opensolarpi
Restart=always
RestartSec=3
MemoryMax=256M

[Install]
WantedBy=multi-user.target
EOF

# Enable core appliance units inside chroot
on_chroot <<'EOF'
usermod -aG dialout,bluetooth,audio opensolar || true
chown -R opensolar:opensolar /opt/opensolar /etc/opensolar
# The OS-password sudoers rule must parse: a broken sudoers file breaks
# sudo for every user, so fail the image build here, not on first boot.
visudo -cf /etc/sudoers.d/opensolar-os-password
systemctl enable avahi-daemon.service
systemctl enable mosquitto.service
systemctl enable caddy.service
systemctl enable opensolarpi.service
systemctl enable opensolar-ota-watchdog.service
systemctl enable opensolar-softap.service
# Kiosk boots on first boot to show the first-run QR screen (Phase 1 #1);
# the daemon falls back to the user's HDMI preference once claimed, and
# opensolar-kiosk.sh exits unless the mode file says `kiosk`.
systemctl enable opensolar-kiosk.service
# Voice: install the runtime pieces on first boot. The script
# exits 0 with a warning when offline, so boot never blocks.
systemctl enable opensolar-voice-models.service
# Voice AI (Phase D): the voice service itself (capped at 20% of RAM
# by its unit). It starts after the daemon and the model install; a
# mic-less Pi fails fast and stops after 3 tries — plug in a mic and
# `systemctl start opensolarpi-voice`.
systemctl enable opensolarpi-voice.service
EOF

# Tailscale (Phase 1b #1): the daemon's interactive login
# (`POST /api/v1/remote/tailscale/login/start`) needs the `tailscale`
# binary AND a running tailscaled. Tailscale is not in Debian's repos, so
# it cannot go in 00-packages — add the official pkgs.tailscale.com repo
# and install it here, then enable the daemon. Operator rights for the
# `opensolar` user (so the daemon can run `tailscale up` with no sudo)
# are granted at first boot by opensolar-tailscale-operator.service.
on_chroot <<'EOF'
set -e
if ! command -v tailscale >/dev/null 2>&1; then
  mkdir -p /usr/share/keyrings
  curl -fsSL https://pkgs.tailscale.com/stable/debian/trixie.noarmor.gpg \
    -o /usr/share/keyrings/tailscale-archive-keyring.gpg
  curl -fsSL https://pkgs.tailscale.com/stable/debian/trixie.tailscale-keyring.list \
    -o /etc/apt/sources.list.d/tailscale.list
  apt-get update -qq
  apt-get install -y -qq tailscale
fi
systemctl enable tailscaled.service
systemctl enable opensolar-tailscale-operator.service
EOF

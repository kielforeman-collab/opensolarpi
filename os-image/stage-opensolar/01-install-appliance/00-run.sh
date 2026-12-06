#!/bin/bash -e
# Installs the OpenSolarPi appliance stack into the pi-gen arm64 rootfs.
#
# Version: from $OPENSOLAR_VERSION, else files/dist/VERSION (written by CI),
# else 0.4.0 with a loud warning. The build FAILS (rather than shipping an
# empty image) if files/dist/ is missing the daemon binary or the web UI.

VERSION="${OPENSOLAR_VERSION:-}"
if [ -z "${VERSION}" ] && [ -f "files/dist/VERSION" ]; then
    VERSION="$(cat files/dist/VERSION)"
fi
if [ -z "${VERSION}" ]; then
    echo "WARNING: no OPENSOLAR_VERSION / files/dist/VERSION — using 0.4.0" >&2
    VERSION="0.4.0"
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

# Default HDMI mode = disabled (headless, minimal power/RAM)
echo "disabled" > "${ROOTFS_DIR}/etc/opensolar/hdmi-mode"

# Copy pre-built arm64 binaries, web UI, and YAML profiles staged in files/dist/.
# NOTE: CI stages the web bundle as `web-build`; the daemon expects it at
# `web/build` (OPENSOLAR_WEB_DIR), so rename it on the way in.
cp -a files/dist/opensolarpi files/dist/oscli "${ROOTFS_DIR}/opt/opensolar/versions/${VERSION}/"
if [ -f "files/dist/opensolar-sim" ]; then
    cp -a files/dist/opensolar-sim "${ROOTFS_DIR}/opt/opensolar/versions/${VERSION}/"
fi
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

# Watchdog, SoftAP, and Kiosk helper scripts + systemd units
install -m 755 files/opensolar-ota-watchdog.sh "${ROOTFS_DIR}/usr/local/bin/opensolar-ota-watchdog.sh"
install -m 755 files/opensolar-softap.sh "${ROOTFS_DIR}/usr/local/bin/opensolar-softap.sh"
install -m 755 files/opensolar-kiosk.sh "${ROOTFS_DIR}/usr/local/bin/opensolar-kiosk.sh"

install -m 644 files/opensolar-ota-watchdog.service "${ROOTFS_DIR}/etc/systemd/system/opensolar-ota-watchdog.service"
install -m 644 files/opensolar-softap.service "${ROOTFS_DIR}/etc/systemd/system/opensolar-softap.service"
install -m 644 files/opensolar-kiosk.service "${ROOTFS_DIR}/etc/systemd/system/opensolar-kiosk.service"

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
ExecStart=/opt/opensolar/versions/current/opensolarpi
Restart=always
RestartSec=3
MemoryMax=256M

[Install]
WantedBy=multi-user.target
EOF

# Enable core appliance units inside chroot
on_chroot <<'EOF'
usermod -aG dialout,bluetooth opensolar || true
chown -R opensolar:opensolar /opt/opensolar /etc/opensolar
systemctl enable avahi-daemon.service
systemctl enable mosquitto.service
systemctl enable opensolarpi.service
systemctl enable opensolar-ota-watchdog.service
systemctl enable opensolar-softap.service
# Kiosk remains disabled by default until switched via UI (`POST /api/v1/sys/hdmi`)
systemctl disable opensolar-kiosk.service || true
EOF

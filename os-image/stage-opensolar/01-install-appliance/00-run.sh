#!/bin/bash -e
# Installs the OpenSolarPi appliance stack into the pi-gen arm64 rootfs.

install -d "${ROOTFS_DIR}/opt/opensolar/versions/0.4.0"
install -d "${ROOTFS_DIR}/opt/opensolar/data"
install -d "${ROOTFS_DIR}/etc/opensolar"
install -d "${ROOTFS_DIR}/etc/systemd/journald.conf.d"
install -d "${ROOTFS_DIR}/etc/avahi/services"
install -d "${ROOTFS_DIR}/etc/udev/rules.d"

# Default HDMI mode = disabled (headless, minimal power/RAM)
echo "disabled" > "${ROOTFS_DIR}/etc/opensolar/hdmi-mode"

# Copy pre-built arm64 binaries, web UI, and YAML profiles if staged in files/dist/
if [ -d "files/dist" ]; then
    cp -a files/dist/* "${ROOTFS_DIR}/opt/opensolar/versions/0.4.0/"
fi
ln -sfn /opt/opensolar/versions/0.4.0 "${ROOTFS_DIR}/opt/opensolar/versions/current"

# Volatile RAM journald (32MB cap)
install -m 644 files/journald-volatile.conf \
    "${ROOTFS_DIR}/etc/systemd/journald.conf.d/opensolar-volatile.conf"

# Avahi mDNS (_opensolar._tcp -> opensolar.local:8080)
install -m 644 files/opensolar-avahi.service \
    "${ROOTFS_DIR}/etc/avahi/services/opensolar.service"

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
systemctl enable opensolarpi.service
systemctl enable opensolar-ota-watchdog.service
systemctl enable opensolar-softap.service
# Kiosk remains disabled by default until switched via UI (`POST /api/v1/sys/hdmi`)
systemctl disable opensolar-kiosk.service || true
EOF

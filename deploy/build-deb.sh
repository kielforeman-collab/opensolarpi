#!/usr/bin/env bash
set -euo pipefail

# Builds a native Debian/Ubuntu/Raspberry Pi OS .deb package for OpenSolarPi.
# Usage: ./deploy/build-deb.sh [VERSION] [ARCH] [BIN_DIR]
# Example: ./deploy/build-deb.sh 0.4.0 arm64 target/aarch64-unknown-linux-gnu/release

VERSION="${1:-0.4.0}"
ARCH="${2:-$(dpkg --print-architecture 2>/dev/null || echo amd64)}"
BIN_DIR="${3:-target/release}"
OUT_DIR="dist"
PKG_ROOT="${OUT_DIR}/opensolarpi_${VERSION}_${ARCH}"

rm -rf "${PKG_ROOT}"
mkdir -p \
  "${PKG_ROOT}/DEBIAN" \
  "${PKG_ROOT}/opt/opensolar/versions/${VERSION}/web" \
  "${PKG_ROOT}/opt/opensolar/versions/${VERSION}/profiles" \
  "${PKG_ROOT}/usr/local/bin" \
  "${PKG_ROOT}/etc/systemd/system" \
  "${PKG_ROOT}/etc/udev/rules.d" \
  "${PKG_ROOT}/etc/avahi/services" \
  "${PKG_ROOT}/etc/systemd/journald.conf.d"

cp "${BIN_DIR}/opensolarpi" "${PKG_ROOT}/opt/opensolar/versions/${VERSION}/opensolarpi"
cp "${BIN_DIR}/oscli" "${PKG_ROOT}/usr/local/bin/oscli"
if [ -f "${BIN_DIR}/opensolar-sim" ]; then
  cp "${BIN_DIR}/opensolar-sim" "${PKG_ROOT}/usr/local/bin/opensolar-sim"
fi

cp -a web/build "${PKG_ROOT}/opt/opensolar/versions/${VERSION}/web/build"
cp -a edge/profiles/* "${PKG_ROOT}/opt/opensolar/versions/${VERSION}/profiles/"
cp deploy/systemd/opensolarpi.service "${PKG_ROOT}/etc/systemd/system/opensolarpi.service"
cp deploy/udev/99-opensolarpi-rs485.rules "${PKG_ROOT}/etc/udev/rules.d/99-opensolarpi-rs485.rules"
cp os-image/stage-opensolar/01-install-appliance/files/opensolar-avahi.service \
  "${PKG_ROOT}/etc/avahi/services/opensolar.service"
cp os-image/stage-opensolar/01-install-appliance/files/journald-volatile.conf \
  "${PKG_ROOT}/etc/systemd/journald.conf.d/opensolar-volatile.conf"

cat <<EOF > "${PKG_ROOT}/DEBIAN/control"
Package: opensolarpi
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${ARCH}
Depends: ca-certificates
Maintainer: OpenSolarPi Maintainers <maintainers@opensolarpi.org>
Description: Local-first Raspberry Pi solar inverter & BMS monitoring and control daemon
 Ultra-light Rust daemon with declarative YAML Modbus drivers, SQLite WAL storage,
 bidirectional inverter control, automation engine, hybrid remote relay, and Svelte 5 PWA.
EOF

cat <<EOF > "${PKG_ROOT}/DEBIAN/postinst"
#!/bin/sh
set -e
mkdir -p /opt/opensolar/data
ln -sfn /opt/opensolar/versions/${VERSION} /opt/opensolar/versions/current
if command -v systemctl >/dev/null 2>&1; then
  systemctl daemon-reload || true
  systemctl enable opensolarpi.service || true
fi
EOF
chmod 0755 "${PKG_ROOT}/DEBIAN/postinst"

dpkg-deb --build "${PKG_ROOT}" "${OUT_DIR}/opensolarpi_${VERSION}_${ARCH}.deb"
echo "Built ${OUT_DIR}/opensolarpi_${VERSION}_${ARCH}.deb"

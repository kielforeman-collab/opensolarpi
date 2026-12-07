#!/usr/bin/env bash
set -euo pipefail

# Builds a native Debian/Ubuntu/Raspberry Pi OS .deb package for OpenSolarPi.
# Usage: ./deploy/build-deb.sh [VERSION] [ARCH] [BIN_DIR]
# Example: ./deploy/build-deb.sh 0.1.0 arm64 target/aarch64-unknown-linux-gnu/release
#
# The .deb installs the versioned layout /opt/opensolar/versions/<ver>/ with
# a `current` symlink, the systemd unit (deploy/opensolarpi.service, which
# runs /opt/opensolar/versions/current/opensolarpi), udev rules, an Avahi
# service file and volatile-journald config. Its postinst creates the
# `opensolar` system user, the data dir, enables and (re)starts the service.

RAW_VERSION="${1:-0.1.0}"
# A raw ref name is only usable as a Debian version if it is entirely made
# of version characters. PR refs like "12/merge" start with a digit but
# contain a slash, which dpkg-deb rejects ("invalid character in version
# number") and which also nests the staging dir. Anything else falls
# through to the sanitized 0.1.0+<ref>.<sha> form below.
if [[ "${RAW_VERSION}" =~ ^[0-9][A-Za-z0-9.+~-]*$ ]]; then
  VERSION="${RAW_VERSION}"
else
  SHORT_SHA="$(git rev-parse --short HEAD 2>/dev/null || echo dev)"
  VERSION="0.1.0+${RAW_VERSION//[^a-zA-Z0-9.+~-]/}.${SHORT_SHA}"
fi
ARCH="${2:-$(dpkg --print-architecture 2>/dev/null || echo amd64)}"
BIN_DIR="${3:-target/release}"
OUT_DIR="dist"
PKG_ROOT="${OUT_DIR}/opensolarpi_${VERSION}_${ARCH}"

# Fail loudly (before packaging anything) if the build outputs are missing.
for bin in opensolarpi oscli; do
  [ -x "${BIN_DIR}/${bin}" ] || { echo "ERROR: ${BIN_DIR}/${bin} missing — build it first (cargo build --release --bin ${bin})." >&2; exit 1; }
done
[ -d web/build ] || { echo "ERROR: web/build missing — build it first (cd web && npm install && npm run build)." >&2; exit 1; }
[ -d edge/profiles ] || { echo "ERROR: edge/profiles missing." >&2; exit 1; }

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
cp deploy/opensolarpi.service "${PKG_ROOT}/etc/systemd/system/opensolarpi.service"
cp deploy/99-opensolarpi.rules "${PKG_ROOT}/etc/udev/rules.d/99-opensolarpi.rules"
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
Depends: ca-certificates, avahi-daemon, udev
Maintainer: OpenSolarPi Maintainers <maintainers@opensolarpi.org>
Description: Local-first Raspberry Pi solar inverter & BMS monitoring and control daemon
 Ultra-light Rust daemon with declarative YAML Modbus drivers, SQLite WAL storage,
 bidirectional inverter control, automation engine, Tailscale remote access, and Svelte 5 PWA.
EOF

cat <<EOF > "${PKG_ROOT}/DEBIAN/postinst"
#!/bin/sh
set -e
# Create the service user the unit runs as (idempotent; system user, no login).
if ! getent passwd opensolar >/dev/null 2>&1; then
  useradd --system --home-dir /var/lib/opensolarpi --no-create-home \
    --shell /usr/sbin/nologin --user-group opensolar
fi
usermod -aG dialout opensolar || true
mkdir -p /opt/opensolar/data /var/lib/opensolarpi
chown -R opensolar:opensolar /opt/opensolar/data /var/lib/opensolarpi
ln -sfn /opt/opensolar/versions/${VERSION} /opt/opensolar/versions/current
# Convenience symlink for the daemon binary (the unit itself uses versions/current).
ln -sfn /opt/opensolar/versions/current/opensolarpi /usr/local/bin/opensolarpi
if command -v systemctl >/dev/null 2>&1; then
  systemctl daemon-reload || true
  if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules || true
    udevadm trigger --subsystem-match=tty --action=add || true
  fi
  systemctl enable opensolarpi.service || true
  if systemctl is-active -q opensolarpi.service 2>/dev/null; then
    systemctl restart opensolarpi.service || true
  else
    systemctl start opensolarpi.service || true
  fi
fi
EOF
chmod 0755 "${PKG_ROOT}/DEBIAN/postinst"

cat <<'EOF' > "${PKG_ROOT}/DEBIAN/prerm"
#!/bin/sh
set -e
# Stop the daemon before the package files are removed.
if [ "$1" = "remove" ] || [ "$1" = "upgrade" ]; then
  if command -v systemctl >/dev/null 2>&1; then
    systemctl stop opensolarpi.service || true
  fi
fi
EOF
chmod 0755 "${PKG_ROOT}/DEBIAN/prerm"

cat <<'EOF' > "${PKG_ROOT}/DEBIAN/postrm"
#!/bin/sh
set -e
if [ "$1" = "purge" ]; then
  rm -f /usr/local/bin/opensolarpi
  rm -rf /opt/opensolar/versions/current
  # Data (/var/lib/opensolarpi) and versioned installs are left in place on
  # plain remove; purge removes the data dir too.
  rm -rf /var/lib/opensolarpi /opt/opensolar/data
  if command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload || true
  fi
fi
EOF
chmod 0755 "${PKG_ROOT}/DEBIAN/postrm"

dpkg-deb --build "${PKG_ROOT}" "${OUT_DIR}/opensolarpi_${VERSION}_${ARCH}.deb"
echo "Built ${OUT_DIR}/opensolarpi_${VERSION}_${ARCH}.deb"

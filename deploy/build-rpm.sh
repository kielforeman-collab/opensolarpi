#!/usr/bin/env bash
set -euo pipefail

# Builds a Fedora 45 RPM for OpenSolarPi.
# Usage: ./deploy/build-rpm.sh [VERSION] [ARCH] [BIN_DIR]
# Example: ./deploy/build-rpm.sh 0.1.0 x86_64 target/release
#
# The RPM installs the versioned layout /opt/opensolar/versions/<ver>/ with
# a `current` symlink, the systemd unit (deploy/opensolarpi.service, which
# runs /opt/opensolar/versions/current/opensolarpi), udev rules, an Avahi
# service file and volatile-journald config. Its %post scriptlet creates the
# `opensolar` system user, the data dir, and enables the service through the
# Fedora preset mechanism (deploy/opensolarpi.preset).
#
# Fedora-only: the package's scriptlets, dependencies and .fc45 dist tag are
# Fedora specific. Build it on Fedora 45 (or in the Fedora 45 container CI
# uses) — not on Debian/Ubuntu. Requires rpmbuild:
#   sudo dnf install -y rpm-build systemd-rpm-macros

RAW_VERSION="${1:-0.1.0}"
# RPM versions must start with a digit and contain only [A-Za-z0-9.+~]
# (no '-', '/', ':'). A raw ref name is only usable if it fits; anything
# else falls through to the sanitized 0.1.0+<ref>.<sha> form below.
if [[ "${RAW_VERSION}" =~ ^[0-9][A-Za-z0-9.+~]*$ ]]; then
  VERSION="${RAW_VERSION}"
else
  SHORT_SHA="$(git rev-parse --short HEAD 2>/dev/null || echo dev)"
  VERSION="0.1.0+${RAW_VERSION//[^a-zA-Z0-9.+~]/}.${SHORT_SHA}"
fi
ARCH="${2:-$(uname -m)}"
BIN_DIR="$(cd "${3:-target/release}" && pwd)"
SRC_DIR="${PWD}"
OUT_DIR="dist"
TOPDIR="${OUT_DIR}/rpmbuild"

command -v rpmbuild >/dev/null 2>&1 || { echo "ERROR: rpmbuild not found — sudo dnf install -y rpm-build systemd-rpm-macros" >&2; exit 1; }
[ -f deploy/opensolarpi.spec ] || { echo "ERROR: deploy/opensolarpi.spec missing." >&2; exit 1; }

# Fail loudly (before packaging anything) if the build outputs are missing.
for bin in opensolarpi oscli opensolar-sim; do
  [ -x "${BIN_DIR}/${bin}" ] || { echo "ERROR: ${BIN_DIR}/${bin} missing — build it first (cargo build --release --bin ${bin})." >&2; exit 1; }
done
[ -d web/build ] || { echo "ERROR: web/build missing — build it first (cd web && npm install && npm run build)." >&2; exit 1; }
[ -d edge/profiles ] || { echo "ERROR: edge/profiles missing." >&2; exit 1; }
for f in deploy/opensolarpi.service deploy/99-opensolarpi.rules deploy/opensolarpi.preset \
         os-image/stage-opensolar/01-install-appliance/files/opensolar-avahi.service \
         os-image/stage-opensolar/01-install-appliance/files/journald-volatile.conf; do
  [ -f "${f}" ] || { echo "ERROR: ${f} missing." >&2; exit 1; }
done

rm -rf "${TOPDIR}"
mkdir -p "${TOPDIR}"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS} "${OUT_DIR}"
rpmbuild -bb deploy/opensolarpi.spec \
  --define "_topdir ${SRC_DIR}/${TOPDIR}" \
  --define "version ${VERSION}" \
  --define "bindir ${BIN_DIR}" \
  --define "srcdir ${SRC_DIR}"

RPM="$(ls "${TOPDIR}/RPMS/${ARCH}"/opensolarpi-"${VERSION}"-*.rpm | head -1)"
cp "${RPM}" "${OUT_DIR}/"
echo "Built ${OUT_DIR}/$(basename "${RPM}")"

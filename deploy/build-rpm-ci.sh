#!/usr/bin/env bash
# Runs INSIDE the Fedora 45 container (see .github/workflows/ci-and-release.yml,
# job linux-rpm — the job enters the container with `docker run`, it is NOT
# itself a `container:` job, because actions/upload-artifact cannot run
# inside a container job on Groundbox). Installs the Fedora toolchain,
# builds the web UI and the release binaries, and packages the Fedora 45
# RPM. Not for use on the host — use deploy/build-rpm.sh there.
set -euo pipefail

VERSION="${1:-0.1.0}"

# The repo is mounted from the host runner, owned by another uid — let git
# trust it, otherwise `git rev-parse` (used for the version suffix) fails
# with "detected dubious ownership".
git config --global --add safe.directory "${PWD}" || true

dnf install -y --setopt=install_weak_deps=False \
  gcc rust cargo nodejs npm rpm-build systemd-rpm-macros pkg-config

cd web
npm ci || npm install
npm run build
cd ..

cargo build --release --locked --bin opensolarpi --bin oscli --bin opensolar-sim --bin opensolar-relay

chmod +x deploy/build-rpm.sh
./deploy/build-rpm.sh "${VERSION}" x86_64 target/release
sha256sum dist/*.rpm > dist/SHA256SUMS-fedora.txt

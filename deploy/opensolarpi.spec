# OpenSolarPi Fedora RPM.
# Built by deploy/build-rpm.sh (CI: .github/workflows/ci-and-release.yml,
# job linux-rpm, inside a Fedora 45 container). Layout mirrors
# deploy/build-deb.sh: versioned daemon dir under /opt/opensolar, CLI tools
# in /usr/local/bin, systemd unit, udev rules, Avahi service, journald
# volatile config. The %post scriptlet mirrors the .deb postinst (service
# user, data dir, version symlink) and enables the unit through the Fedora
# preset mechanism (deploy/opensolarpi.preset).
#
# Expected --define values (supplied by build-rpm.sh):
#   version   package version, e.g. 0.1.4
#   bindir    directory holding the built binaries (absolute path)
#   srcdir    repo root (for web/build, edge/profiles, deploy/ files)
#
# Deliberate rpmlint deviations (self-hosted release RPM, not a Fedora
# official package — these mirror the project's .deb layout):
#   - /opt/opensolar/versions/<ver>/ versioned layout (OTA rollback design)
#   - CLI tools in /usr/local/bin (oscli, opensolar-sim)
#   - chown/rm in scriptlets use fixed literal paths only, no variables.
# Packaged units/rules DO follow Fedora layout (/usr/lib/systemd/system,
# /usr/lib/udev/rules.d) instead of the .deb's /etc locations.

%global debug_package %{nil}

Name:           opensolarpi
Version:        %{version}
Release:        1%{?dist}
Summary:        Local-first Raspberry Pi solar inverter & BMS monitoring and control daemon
License:        Apache-2.0
URL:            https://github.com/kielforeman-collab/opensolarpi
Requires:       ca-certificates
Requires:       avahi
Requires:       systemd
Requires:       systemd-udev
# NOTE: Tailscale is NOT a package dependency — it is not in Fedora's (or
# Debian's) repos. The Pi image installs it from the official Tailscale apt
# repo (os-image/.../00-run.sh) and install-pi.sh installs it via the
# official installer when missing; the daemon's interactive login
# (POST /api/v1/remote/tailscale/login/start) needs the binary + a running
# tailscaled, and surfaces a clear error when either is absent.
Requires(post): systemd
Requires(preun): systemd
Requires(postun): systemd

%description
Local-first Raspberry Pi solar inverter & BMS monitoring and control daemon.
Ultra-light Rust daemon with declarative YAML Modbus drivers, SQLite WAL
storage, bidirectional inverter control, automation engine, hybrid remote
relay, and Svelte 5 PWA.

%prep
# %license/%doc files resolve from the build dir; copy them in.
cp %{srcdir}/LICENSE %{srcdir}/README.md .

%install
rm -rf %{buildroot}
install -d %{buildroot}/opt/opensolar/versions/%{version}
install -d %{buildroot}/opt/opensolar/versions/%{version}/web
install -d %{buildroot}/opt/opensolar/versions/%{version}/profiles
install -d %{buildroot}/usr/local/bin
install -d %{buildroot}/usr/lib/systemd/system
install -d %{buildroot}/usr/lib/udev/rules.d
install -d %{buildroot}/etc/avahi/services
install -d %{buildroot}/etc/systemd/journald.conf.d
install -d %{buildroot}/usr/lib/systemd/system-preset

install -m 0755 %{bindir}/opensolarpi %{buildroot}/opt/opensolar/versions/%{version}/opensolarpi
install -m 0755 %{bindir}/oscli %{buildroot}/usr/local/bin/oscli
install -m 0755 %{bindir}/opensolar-sim %{buildroot}/usr/local/bin/opensolar-sim

cp -a %{srcdir}/web/build %{buildroot}/opt/opensolar/versions/%{version}/web/build
cp -a %{srcdir}/edge/profiles/. %{buildroot}/opt/opensolar/versions/%{version}/profiles/
install -m 0644 %{srcdir}/deploy/opensolarpi.service %{buildroot}/usr/lib/systemd/system/opensolarpi.service
install -m 0644 %{srcdir}/deploy/99-opensolarpi.rules %{buildroot}/usr/lib/udev/rules.d/99-opensolarpi.rules
install -m 0644 %{srcdir}/os-image/stage-opensolar/01-install-appliance/files/opensolar-avahi.service %{buildroot}/etc/avahi/services/opensolar.service
install -m 0644 %{srcdir}/os-image/stage-opensolar/01-install-appliance/files/journald-volatile.conf %{buildroot}/etc/systemd/journald.conf.d/opensolar-volatile.conf
install -m 0644 %{srcdir}/deploy/opensolarpi.preset %{buildroot}/usr/lib/systemd/system-preset/85-opensolarpi.preset

%post
# Create the service user the unit runs as (idempotent; system user, no login).
if ! getent passwd opensolar >/dev/null 2>&1; then
  useradd --system --home-dir /var/lib/opensolarpi --no-create-home \
    --shell /usr/sbin/nologin --user-group opensolar
fi
usermod -aG dialout opensolar || true
mkdir -p /opt/opensolar/data /var/lib/opensolarpi
chown -R opensolar:opensolar /opt/opensolar/data /var/lib/opensolarpi
ln -sfn /opt/opensolar/versions/%{version} /opt/opensolar/versions/current
# Convenience symlink for the daemon binary (the unit itself uses versions/current).
ln -sfn /opt/opensolar/versions/current/opensolarpi /usr/local/bin/opensolarpi
%systemd_post opensolarpi.service

%preun
%systemd_preun opensolarpi.service

%postun
%systemd_postun_with_restart opensolarpi.service
# Remove the symlinks %post created (they are not owned by the package).
# $1 == 0 is a final erase; on upgrade ($1 == 1) the new package's %post
# has already recreated them, so leave them alone. Data
# (/var/lib/opensolarpi) is left in place on plain remove, mirroring the
# .deb postrm (only purge removed data there).
if [ "$1" = "0" ]; then
  rm -f /usr/local/bin/opensolarpi /opt/opensolar/versions/current
fi

%files
%license LICENSE
%doc README.md
/opt/opensolar/versions/%{version}/opensolarpi
/opt/opensolar/versions/%{version}/web/build
/opt/opensolar/versions/%{version}/profiles
/usr/local/bin/oscli
/usr/local/bin/opensolar-sim
/usr/lib/systemd/system/opensolarpi.service
/usr/lib/udev/rules.d/99-opensolarpi.rules
%config(noreplace) /etc/avahi/services/opensolar.service
%config(noreplace) /etc/systemd/journald.conf.d/opensolar-volatile.conf
/usr/lib/systemd/system-preset/85-opensolarpi.preset

%changelog
* Sat Dec 19 2026 OpenSolarPi Maintainers <maintainers@opensolarpi.org> - 0.1.4-1
- Release 0.1.4.
* Tue Dec 08 2026 OpenSolarPi Maintainers <maintainers@opensolarpi.org> - 0.1.3-1
- Release 0.1.3.
* Mon Dec 07 2026 OpenSolarPi Maintainers <maintainers@opensolarpi.org> - 0.1.2-1
- Release 0.1.2: voice AI Phases A-C (read-only MCP server, wake word +
  Whisper STT, hybrid brain, cloud LLM/TTS with local fallback, 8 GB tier
  model install + GUI chat panel); Windows release build fix (oscli
  Unix-only file mode gated for MSVC).
* Mon Dec 07 2026 OpenSolarPi Maintainers <maintainers@opensolarpi.org> - 0.1.1-1
- Release 0.1.1: Phase 4 backend (TOTP recovery codes, telemetry staleness
  fail-safe, layout controls wired to config, Modbus RTU exceptions,
  VE.Direct shunt parser).
* Sat Dec 05 2026 OpenSolarPi Maintainers <maintainers@opensolarpi.org> - 0.1.0-1
- First Fedora 45 RPM release (replaces the .deb).

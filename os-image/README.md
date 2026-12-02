# OpenSolarPi 64-bit Raspberry Pi OS Appliance Image (`pi-gen`)

Produces a flash-and-go `.img.xz` SD card image compatible with **Raspberry Pi Zero 2 W, Pi 3B+, Pi 4B, Pi 5, and CM4/CM5** via Raspberry Pi Imager.

## Built-In Appliance Features
- **Single-Binary, Low-RAM Design**: Boots into <120 MB RAM with `opensolarpi.service` capped at 256 MB.
- **SD Card Protection**: `journald-volatile.conf` keeps systemd logs in RAM (`Storage=volatile`, `RuntimeMaxUse=32M`) while SQLite WAL flushes once every 60s.
- **Zero-SSH Onboarding**:
  - Plug in Ethernet -> browse to `http://opensolar.local:8080` (`_opensolar._tcp` Avahi mDNS).
  - Or boot without Ethernet -> after 30s, `opensolar-softap.service` launches Wi-Fi hotspot `OpenSolarPi-XXXX` (and BLE GATT provisioning) so you can configure Wi-Fi from your phone.
- **HDMI Power Switcher**: Headless `disabled` by default (saves ~200mW & ~250MB RAM); toggle `disabled` / `console` / touchscreen `kiosk` from the **Ecosystem & Pi** UI tab.
- **Ed25519-Signed Atomic OTA Updates & 60s Watchdog**:
  - Releases stage under `/opt/opensolar/versions/{semver}/` with atomic `current` symlink swap.
  - `opensolar-ota-watchdog.service` checks `http://127.0.0.1:8080/api/v1/health` for 60s after upgrade and automatically rolls back to the previous version on failure.

## Building Locally or in CI

1. Cross-compile `aarch64-unknown-linux-gnu` binaries (`opensolarpi`, `oscli`, `opensolar-sim`) and build `web/build`.
2. Stage artifacts into `os-image/stage-opensolar/01-install-appliance/files/dist/`.
3. Run `pi-gen` (branch `arm64`) with `os-image/config` and `stage-opensolar` copied into the `pi-gen` workspace — automated in `.github/workflows/ci-and-release.yml`.

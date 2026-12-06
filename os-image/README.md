# OpenSolarPi 64-bit Raspberry Pi OS Appliance Image (`pi-gen`)

Produces a flash-and-go `.img.xz` SD card image compatible with **Raspberry Pi Zero 2 W, Pi 3B+, Pi 4B, Pi 5, and CM4/CM5** via Raspberry Pi Imager.

## First boot (important)

- On first boot the Pi shows the **first-run screen** on HDMI (kiosk):
  a big QR code plus the 8-char claim code. Point your phone at it (or
  open `http://opensolar.local:8080/setup` and type the code) to claim
  the Pi — no password is typed; the phone gets a device-bound credential
  automatically. Once claimed, the kiosk falls back to your HDMI
  preference (`disabled` by default). See `config.appliance.kiosk_on_first_boot`.
- The OS user `opensolar` ships with the well-known password `opensolar`
  (required by pi-gen's `FIRST_USER_PASS`). **Change it on first login:**
  `passwd`. SSH is disabled by default (`ENABLE_SSH=0`).
- The web UI has no default password: first-run admin setup uses a one-time
  bootstrap token (valid 24 h) at `/opt/opensolar/data/keys/admin.token`.
  The QR claim flow replaces this for most users; the token stays as the
  headless fallback.
- If the Pi has no Ethernet or configured Wi-Fi, after 30 s it opens the
  setup hotspot `OpenSolarPi-XXXX` (password `opensolarpi`, printed on
  screen / in the docs) — connect, open `http://10.42.0.1:8080`, and
  configure your home Wi-Fi from the UI. The hotspot is a setup network
  only; it does not run once the Pi is online.

## Built-In Appliance Features
- **Single-Binary, Low-RAM Design**: Boots into <120 MB RAM with `opensolarpi.service` capped at 256 MB.
- **SD Card Protection**: `journald-volatile.conf` keeps systemd logs in RAM (`Storage=volatile`, `RuntimeMaxUse=32M`) while SQLite WAL flushes once every 60s.
- **Zero-SSH Onboarding**:
  - Plug in Ethernet -> browse to `http://opensolar.local:8080` (`_opensolar._tcp` Avahi mDNS).
  - Or boot without Ethernet -> after 30s, `opensolar-softap.service` launches Wi-Fi hotspot `OpenSolarPi-XXXX` so you can configure Wi-Fi from your phone.
- **HDMI Power Switcher**: Kiosk on first boot (shows the first-run QR
  screen until the site is claimed, then falls back to the user's
  preference — `disabled` by default, saves ~200mW & ~250MB RAM); toggle
  `disabled` / `console` / touchscreen `kiosk` from the **Ecosystem & Pi**
  UI tab. The kiosk uses Chromium, which is installed in the image.
  `config.appliance.kiosk_on_first_boot` (default true) disables the
  first-boot kiosk override.
- **Tailscale (primary remote access)**: `tailscaled` is installed from
  the official Tailscale apt repo and enabled in the image. The daemon
  joins your tailnet with an interactive QR login — no auth key to paste
  (`POST /api/v1/remote/tailscale/login/start`, poll
  `.../login/status`). The daemon runs as user `opensolar`, so a one-shot
  unit (`opensolar-tailscale-operator.service`) grants it operator rights
  once at first boot (`tailscale set --operator=opensolar`) — that is the
  whole privilege mechanism; no sudoers rule is shipped. Node-key expiry
  (default 180 days) is surfaced via the login-status endpoint with a
  deep link to disable it in the Admin Console.
- **Local MQTT**: `mosquitto` is installed and enabled with the repo's `deploy/mosquitto.conf`.
- **Ed25519-Signed Atomic OTA Updates & 60s Watchdog**:
  - Releases stage under `/opt/opensolar/versions/{semver}/` with atomic `current` symlink swap.
  - `opensolar-ota-watchdog.service` checks `http://127.0.0.1:8080/api/v1/health` for 60s after upgrade and automatically rolls back to the previous version on failure.
  - Note: the watchdog script itself only verifies health and swaps the
    symlink — signature verification of the OTA artifact happens in the
    daemon's OTA install path, not in the shell script.

## Building Locally or in CI

1. Cross-compile `aarch64-unknown-linux-gnu` binaries (`opensolarpi`, `oscli`, `opensolar-sim`) and build `web/build`.
2. Stage artifacts into `os-image/stage-opensolar/01-install-appliance/files/dist/`:
   `opensolarpi`, `oscli`, `opensolar-sim`, `web-build/` (the web bundle),
   `profiles/`, and a `VERSION` file holding the release version (e.g. `0.1.0`).
   Also stage `deploy/99-opensolarpi.rules` as `files/99-opensolarpi.rules`
   and `deploy/mosquitto.conf` as `files/mosquitto.conf`.
   The stage script (`00-run.sh`) **fails loudly** if any of these are
   missing, instead of shipping an image with an empty version directory.
3. Run `pi-gen` (branch `arm64`) with `os-image/config` and `stage-opensolar` copied into the `pi-gen` workspace — automated in `.github/workflows/ci-and-release.yml`.
   The image version comes from `OPENSOLAR_VERSION`, else `files/dist/VERSION`.

## Not in the image (yet)

- **BLE GATT Wi-Fi provisioning**: claimed in older docs, not implemented.
  SoftAP is the onboarding path.
- **Caddy / TLS**: the image serves plain HTTP on :8080. Put a reverse
  proxy in front of it (see `deploy/Caddyfile.edge`) if you want HTTPS on
  the LAN.

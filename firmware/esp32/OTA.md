# Firmware OTA — panel-side design (Dec 12, 2026)

Kiel picked firmware OTA on Dec 12, 2026. This document is the decided
design; the daemon half (serving the files from
`{data_dir}/firmware/{variant}/`) is in `edge/` in the same PR. Policy is unchanged from PLAN.md §3/§9:

- **RSA-3072 signing only.** ECDSA secure boot is ROM-broken on
  shipping ESP32-P4 silicon (advisory AR2026-006) and is rejected
  everywhere, including by the signing script.
- **Explicit user trigger, never silent.** No background check, no
  auto-apply. CHECK and INSTALL are separate taps in
  Settings → UPDATE (slint), and INSTALL is offered only for a verified
  newer version.
- **Secure-boot eFuse enabling remains Kiel's explicit yes** and is
  not enabled by anything here. The signature check below is
  application-level; the bootloader does not verify images until
  secure boot is deliberately turned on.

## Update source and flow

The Pi daemon on the LAN serves, per variant
(`slint-p4`, `agc-p4`, `crowpanel-s3`, `crowpanel-s3-small`):

```
GET http://{daemon_host}:8080/api/v1/firmware/{variant}/manifest.json
GET http://{daemon_host}:8080/api/v1/firmware/{variant}/firmware.bin
```

`daemon_host` is a panel setting (Settings → UPDATE, NVS key
`ota_host`, namespace `osp32`), deliberately separate from the MQTT
broker host — same Pi usually, different service. Default empty:
CHECK is unavailable and the screen says so; the panel never guesses
an address.

Plain HTTP is deliberate: the panel has no TLS trust store for a Pi
reached by a user-typed LAN host, and authenticity does not come from
the transport. It comes from the manifest signature + image hash
below. A spoofed or tampered daemon can at worst offer an old,
wrong-variant, or unsigned image, all of which are refused. Redirects
are refused too.

Verify order (any failure aborts, running firmware untouched):

1. Fetch + parse the manifest (bounded: ≤ 4 KB, one flat JSON object,
   the five known fields exactly once — hand-rolled parser in
   `common::ota`, no JSON crate in the firmware).
2. Variant must match this panel exactly.
3. Version must be strict `major.minor.patch` and **strictly newer**
   than the running version. No downgrade path exists.
4. Size must fit this variant's OTA slot; SHA-256 must be 64
   lowercase hex chars.
5. RSA-3072 PKCS#1 v1.5 SHA-256 signature over the canonical payload
   must verify against the embedded public key.
6. INSTALL re-validates and re-verifies, then streams `firmware.bin`
   into the inactive OTA slot (`esp_ota`) while SHA-256 hashing, with
   progress percent on screen. Over-long, short, interrupted, or
   hash-mismatched downloads abort the slot.
7. `esp_ota_end` validates the image, then
   `esp_ota_set_boot_partition` switches the boot slot and the panel
   reboots itself.

## Manifest and canonical payload

```json
{"variant":"slint-p4","version":"0.2.0","size":123456,
 "sha256":"<64 lowercase hex of firmware.bin>",
 "signature":"<base64 RSA-3072 signature, 384 bytes>"}
```

The signature covers exactly these bytes (no trailing newline):

```
opensolarpi-firmware\n{variant}\n{version}\n{size}\n{sha256}
```

One spelling per value (strict version form, lowercase hex, plain
decimal size) so signer and panel can never disagree about what was
signed. `model::ota::canonical_payload` builds it on the panel;
`tools/sign-firmware.sh` builds the identical bytes; a host test pins
the format against a real openssl signature.

## Key generation and signing

Once, by Kiel, on a trusted machine:

```sh
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 \
    -out opensolarpi-ota-private.pem
chmod 600 opensolarpi-ota-private.pem   # back it up offline
```

The private key **never enters this repo**. Embed the public key:

```sh
firmware/esp32/tools/sign-firmware.sh --key opensolarpi-ota-private.pem --pubkey
# paste the printed array into OTA_RSA3072_PUBLIC_KEY_DER
# in common/src/ota.rs, rebuild, USB-flash every panel once
```

Until that build is running, `OTA_RSA3072_PUBLIC_KEY_DER` is an empty
placeholder: CHECK still reports the offered version honestly, but
INSTALL is refused (`NoKeyConfigured`) and USB remains the update
path. A non-RSA-3072 key embedded by mistake is also refused.

Per release: bump `version` in `common/Cargo.toml` and every
variant's `Cargo.toml` together (the panel reports `common`'s
version; OTA only moves strictly newer), build the variant images,
then sign each one:

```sh
firmware/esp32/tools/sign-firmware.sh --key opensolarpi-ota-private.pem \
    --variant slint-p4 --version 0.2.0 --image firmware.bin
# writes manifest.json; place manifest.json + firmware.bin where the
# daemon serves /api/v1/firmware/slint-p4/
```

The script refuses EC keys, non-3072 RSA keys, unknown variants, and
non-strict versions, and self-verifies the signature before emitting
the manifest.

## Partitions and rollback

Dual OTA slots, no factory partition, NVS untouched by OTA (brand and
settings survive updates):

| Variant | Flash | ota_0 | ota_1 |
|---|---|---|---|
| slint-p4, agc-p4 | 32 MB | 0x20000, 8 MB | 0x820000, 8 MB |
| crowpanel-s3, crowpanel-s3-small | 4 MB | 0x20000, 1.5 MB | 0x1A0000, 1.5 MB |

`nvs` 0x9000/0x6000, `phy_init` 0xf000/0x1000, `otadata`
0x10000/0x2000 in all variants. Each variant's `sdkconfig.defaults`
sets the custom partition table, flash size, and
`CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE=y`.

**Changing the partition table requires one USB reflash**; OTA works
from then on. (CrowPanel's `partitions.csv` existed before this but
was not referenced from `sdkconfig.defaults` — it is now.)

Rollback: a freshly OTA-installed image boots in pending-verify
state. The app confirms itself with
`esp_ota_mark_app_valid_cancel_rollback` (`common::ota::mark_running_valid`)
only after a successful boot — slint after network + UI init,
agc/crowpanel after display init + framebuffer allocation. A reset
or crash before that confirmation makes the bootloader roll back to
the previous image. Confirming earlier would defeat rollback; the
call sites are deliberate.

## Staging per variant

- **slint-p4 — transport wired.** Settings → UPDATE (host editor,
  CHECK, INSTALL, progress, honest states), OTA thread in
  `common::ota`, mark-valid after network + UI init.
- **agc-p4 — transport wired** (Dec 12). Ethernet only (the P4 has
  no Wi-Fi radio; internal EMAC + RMII via `common::eth`, DHCP or
  static from NVS, edits apply on reboot as on slint) + the shared
  OTA thread; the NETWORK screen (ETHERNET | MQTT | UPDATE tabs,
  reachable from both the wireframe and clean-room UIs) carries the
  daemon-host editor, CHECK, INSTALL and honest states. Mark-valid
  stays right after display init + framebuffer allocation — an
  Ethernet bring-up never gates rollback confirmation.
- **crowpanel-s3 / crowpanel-s3-small — transport wired** (Dec 12).
  Wi-Fi station (`common::wifi`, station only) + the shared OTA
  thread; the drawer NETWORK row opens WIFI | MQTT | UPDATE tabs
  (daemon-host editor, CHECK, INSTALL, honest states). Mark-valid
  stays right after display init + framebuffer allocation — a
  Wi-Fi join never gates rollback confirmation.

Daemon side (separate job): serve the two files per variant from the
daemon, with the manifest/image placed there by the release process.
The daemon's own OTA is a different mechanism (ML-DSA-87 signed
manifest verified by the daemon); panels verify the RSA-3072 image
signature above. Do not conflate the two keys.

## Code map

- `common/model/src/ota.rs` — dependency-free core: policy gate,
  `Version`, manifest field validation, canonical payload, state
  machine (`Idle/Checking/Available/Downloading/Verifying/
  ReadyToReboot/Failed/UpToDate/NoKeyConfigured/NoHostConfigured`),
  rollback decision, panel settings editor. Host-tested.
- `common/src/ota.rs` — manifest JSON parse (bounded, hand-rolled),
  base64/hex, RSA-3072 verify (`rsa` crate, no_std+alloc config),
  streaming SHA-256, CHECK decision, UI↔thread handle; ESP half:
  HTTP GET via `esp-idf-svc`, `EspOta` streaming write, mark-valid,
  reboot. Host-tested including an openssl-generated RSA-3072
  sign/verify vector and tamper cases (test key only, never the
  production key).
- `esp32-p4/slint/ui/settings.slint` + `model.slint` + `ui_glue.rs` +
  `main.rs` — UPDATE tab, NVS `ota_host`, tap plumbing, state mirror.
- `esp32-p4/agc/src/network.rs` + `main.rs` — NETWORK screen
  (ETHERNET | MQTT | UPDATE) in both UIs, Ethernet bring-up, MQTT/OTA
  thread spawn, NVS via `common::netsettings`, state mirror.
- `esp32-s3/crowpanel/src/network.rs` + `main.rs` — NETWORK screen
  (WIFI | MQTT | UPDATE), Wi-Fi station spawn, same shared wiring.
- `tools/sign-firmware.sh` — release signing (script only, no keys).

## Hardware-gated verification (still owed)

Nothing here has run on a panel or against a live daemon endpoint.
Before the first real OTA release:

- [ ] ESP-target builds for all variants with the new partition
      tables + sdkconfig (bootloader must be rebuilt for rollback).
- [ ] One USB reflash per panel onto the dual-slot table; confirm
      boot from `ota_0`, NVS settings intact.
- [ ] Kiel generates the release keypair, embeds the public DER,
      rebuilds, USB-flashes that build.
- [ ] Daemon serves a signed test manifest + image; CHECK shows
      Available, INSTALL downloads with progress, panel reboots into
      the new version, settings/brand survive.
- [ ] Rollback drill: install an image that crashes before
      mark-valid; confirm the bootloader returns to the previous
      image. Power-cut mid-download and mid-first-boot drills.
- [ ] Refusal drills on hardware: wrong variant, downgrade, tampered
      manifest, tampered image, daemon down, no host configured.
- [ ] CrowPanel app size vs the 1.5 MB slot on the real build
      (~0.71 MB at last measure — confirm with the OTA code linked).

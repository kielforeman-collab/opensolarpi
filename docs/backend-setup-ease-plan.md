# OpenSolarPi backend plan — revised for super-easy setup

Audited against main `a939f47`, Dec 6 2026. Re-sequenced through one lens:
**a new user should go from flash (or one curl command) to live data with no
CLI, no manual config, no UUIDs/passwords typed in a terminal.**

## The vision (Kiel, Dec 6)

On first boot the Pi shows a slick LCARS GUI with a QR code. The user points
their phone at it and everything just gets set up — passwordless onboarding,
no passwords for the user to worry about, phone pairing via the scan,
auto-generated credentials behind the scenes.

Target end state: flash image (or one command) → Pi boots → big LCARS QR on
the touchscreen → phone scan → owner paired, credentials minted, no password
ever typed → guided setup on the phone → it finds the inverter, batteries
and generator itself → live data. **And the same single scan sets up remote
access: scan the QR, tap "Sign in with Google", and the Pi joins your
Tailscale tailnet while the phone joins the same one — the phone then works
at home and away over direct WireGuard, no manual tunnel, no manual VPN,
no pasted key, zero extra steps.**

Sizes: XS = one-liner/config, S = a day or less, M = a focused piece,
L = a multi-part job. Ordered smallest → largest inside each phase.

## Phase 0 — Unblock the install paths (nothing else matters until install works)

1. **XS — Add `mkdir -p dist` to the ARM64 release job.** Zero hits for it in
   the repo; the job tars `dist/…` and writes `dist/SHA256SUMS.txt` without
   creating it. This is the one-liner blocking the OTA tarball, SHA256SUMS
   and the Pi SD image — without it there is no flash-and-go path at all.
   *Why setup-easier: the easiest install (flash an image) doesn't exist.*
2. **XS — Align versions.** Root `Cargo.toml` says `0.1.0`,
   `mobile/package.json` says `0.4.0`. Version confusion during install.
3. **XS — Repoint `install/install-pi.sh` at the OTA tarball / RPM.**
   It still fetches `opensolarpi_${VERSION}_arm64.deb` from the release and
   404s, since releases ship RPM now. Its `--from-source` fallback is a
   20+ min build on the Pi. The "one-command install" is currently broken.
4. **S — Re-run the release (move the v0.1.0 tag).** Still awaiting Kiel's
   go-ahead (asked Dec 5). Ships the OTA tarball + Pi image once #1 lands.
5. **S — Sign the OTA tarball in CI.** ✅ DONE Dec 6, 2026 (ML-DSA-87 OTA
   signing PR). OTA signing is post-quantum from day one: **ML-DSA-87
   (FIPS 204, CNSA 2.0 strongest tier)** — Ed25519 was dropped before any
   release key existed, so there was nothing to migrate. The daemon verifies
   the signed manifest with ML-DSA-87 (`edge/crates/opensolar-sys/src/ota.rs`,
   fail closed with no key configured); release CI signs the tarball and
   builds `manifest.json` via `oscli ota sign-manifest` using the
   `OTA_MLDSA87_SIGNING_KEY` repo secret (32-byte ML-DSA-87 seed) and
   publishes the detached `.sig` + `manifest.json` as release assets; the
   public key is baked into release binaries as the default trust anchor
   from `deploy/ota-mldsa87-public-key.hex`. (RustCrypto `ml-dsa` is
   unaudited and pinned >= 0.1.0-rc.4 for CVE-2026-24850.)
   *Why setup-easier: a signed, verified OTA is what makes future updates
   one-click instead of re-flashing.*

## First-boot redesign — shipped Dec 11 2026

Kiel delegated the leftover decisions ("do what you think's best").
Calls made and implemented (preview artifact
`opensolarpi-first-boot-redesign-preview` is the design source):

1. OS/hotspot Secure step **stays in first boot**, right after
   claiming, short — a Pi with a well-known default password on
   someone's LAN is the one thing setup must not skip. The paired
   phone's device token authorises it; no admin-password gate
   (optional admin password remains a Settings fallback, PR #88).
2. Tailscale copy is honest — "creates a free Tailscale account in
   your name", one Google tap — with a prominent skip; local setup
   works without it.
3. Wi-Fi/SoftAP step **only when the Pi has no network** (daemon
   reports `softap_active` in setup state); on the LAN there is no
   Wi-Fi step.
4. Order: **PWA install before Tailscale**.
5. Generator: **yes/no only** during setup; AGS/dry-contact detail
   in Settings → Power → Generator. Control stays locked/read-only.
6. LCARS variant: **Picard**, toggleable skin over the clean-room
   light base (slim app bar, hamburger drawer on every screen,
   square corners, pill chips, 48px buttons). Claim code/QR
   **rotate every 10 minutes** while unclaimed, expiry shown.

Flow: panel QR (Starfleet-delta centre, EcLevel H) + claim-code
fallback, waiting → phone connected → claimed; phone claim
auto-reads the scanned link; Secure → Wi-Fi (SoftAP only) →
install → Tailscale/skip → detection confirm cards (only what
answered; nothing invented) → generator yes/no → done → dashboard.
The old setup screens' admin-password panel, Tailscale panel, and
generator detection/AGS apply are gone from first boot. egui
first-run keeps its two-QR LCARS screen (no password ask) with the
same 10-minute expiry shown and honest Tailscale copy. Not yet
verified on a real Pi/phone — that remains Phase 5.

## Phase 1 — CENTREPIECE: first-boot QR pairing (passwordless onboarding)

The good news: most of the substrate already exists and just isn't wired
into a first-boot flow. First boot already generates an on-device Ed25519
keypair (`/data/keys/device.key`) and an 8-char claim code (`OSP-XXXX-XXXX`,
Crockford alphabet, `opensolar-tunnel/src/identity.rs` — the daemon
auto-generates one on startup if empty, `main.rs`). `GET
/api/v1/remote/pairing-qr.svg` and `POST /api/v1/remote/pairing/rotate`
already exist (`remote.rs`, `main.rs`), the web UI already fetches and
rotates the pairing QR (`api.ts`, `RemotePortal.svelte`), QR SVG rendering
already exists server-side (`auth.rs` renders the TOTP QR "same rendering as
the Pi pairing QR"), the relay already has Argon2id + TOTP + **Passkey**
auth with a claim endpoint (`claim_site_by_code_for_site`), and the
Capacitor app already has mDNS `_opensolar._tcp.local` discovery, BLE GATT
Wi-Fi provisioning (service UUID in `wifi.rs`, shared with the app) and a
biometric write lock (`mobile/src/native-bridge.ts`). What's missing is the
flow that puts it all on the screen at first boot and makes it the way you
become the owner — today the pairing QR is buried in Remote Portal settings
and first-run admin setup is still "read a bootstrap token out of a file
and invent a password."

1. **XS — Kiosk on first boot.** The image's HDMI switcher defaults to
   `disabled` (headless, `os-image/README.md`); kiosk mode (Chromium) is
   already installed in the image. Change the default: if no owner/admin
   exists yet, boot into kiosk showing the first-run screen; once setup
   completes, fall back to the user's HDMI preference.
   *Why: the QR has to be on the screen before anything else happens.*
2. **S — First-run screen in the LCARS GUI.** A dedicated screen in the
   egui layout screens (and the Slint app once its loader exists): big QR
   front and centre, "Point your phone at this code", the 8-char claim code
   in large type underneath as the no-camera fallback, and a live state
   (waiting → phone connected → done). Reuse the existing pairing-QR SVG
   rendering; TOTP QR already renders on screen in egui settings.
   **The QR carries the United Federation of Planets logo in the middle of
   it (Kiel, Dec 6 — "ideally").** Centre-logo QRs need high error
   correction to stay scannable: the repo's QR rendering (`qrcode` 0.14,
   `QrCode::new(...)`) defaults to EcLevel M (~15% recoverable) with no
   explicit level set anywhere — the pairing QR must switch to
   `QrCode::with_error_correction_level(payload, EcLevel::H)` (~30%) and
   overlay the logo as a centred white-backed emblem sized to ≤20–25% of
   the symbol width, never covering a finder/timing pattern or the quiet
   zone. No UFP logo asset exists in the repo (`federation OR starfleet OR
   UFP` = 0 hits) — someone must supply or draw the emblem (Star Trek /
   Paramount IP; a redrawn or supplied asset), simple and high-contrast so
   it stays legible at ~20% of the QR width. The logo belongs only on the
   pairing/onboarding QR — TOTP QRs stay plain so authenticator apps scan
   them reliably. A scannability check (real phone scan of the rendered
   screen) is part of verifying this screen.
   *Why: this is the screen the whole vision hangs on.*
3. **S — Onboarding QR payload spec (versioned, one source of truth).**
   A plain web link — `http://<lan-ip>:8080/setup?v=1&host=opensolar.local
   &ip=…&site=<id>&pub=<ed25519 device key>&claim=OSP-XXXX-XXXX&exp=…` —
   shared by egui /
   Slint / web. The current pairing QR is relay-claim oriented; the
   onboarding payload is LAN-first and carries everything the phone needs
   with zero typing.
4. **S — Claim handshake endpoint.** Phone presents the claim code (+ its
   own device public key) → daemon verifies, marks the site claimed,
   issues the owner session. Claim code is single-use and rotates /
   invalidates after use; reuse the relay's existing pattern (rotate after
   repeated failed attempts, per-IP backoff). This is the local equivalent
   of the relay's `claim_site_by_code_for_site`.
5. **S–M — Passwordless owner credentials, auto-generated. DONE
   (Dec 11, 2026).** On a successful claim the Pi mints a device-bound
   long-lived token held in the phone (Capacitor secure storage / PWA
   storage); that token IS the owner credential. No password is typed or
   required at first boot — the admin password is an optional Settings
   fallback, Tailscale identity covers remote (opt-in owner login),
   passkeys come later once HTTPS exists. Crypto is CNSA 2.0 highest
   category (AES-256-GCM, SHA-512; ML-KEM-1024/ML-DSA-87 staged).
   Full model: `docs/auth.md`.
   *Why: "no passwords for the user to worry about" is the point.*
6. **S–M — Phone-side scan + handoff.** PWA path (no app-store
   dependency): camera QR scan → parse payload → claim handshake →
   install prompt / add-to-home-screen → lands straight in the guided
   setup wizard. Native app path: same flow via Capacitor camera, with
   mDNS `_opensolar._tcp.local` discovery (`native-bridge.ts`) as the
   fallback when the QR only carries an mDNS name.
7. **M — Guided setup wizard on the phone (the wizard UI).** After pairing,
   the phone walks: home Wi-Fi if the Pi is on SoftAP (phone passes the
   credentials — BLE GATT service UUID already defined in `wifi.rs`,
   SoftAP web form already exists) → detect inverter → detect battery
   packs → generator? → confirm → live data. The detection engine it calls
   is Phase 2; this chunk is the phone-first wizard shell around it.
8. **S — After-setup behaviour.** The QR screen disappears forever once
   claimed. "Add another phone" / re-pair lives in Settings and reuses the
   existing rotate endpoint (`RemotePortal.svelte` already has it); the QR
   and claim code are never shown again without auth.
9. **S — Fallback paths (so nobody is ever stuck).** No touchscreen? The
   same QR is served at `http://opensolar.local:8080/setup` as the web
   first-run screen. No phone camera? Type the 8-char claim code. No phone
   at all? The bootstrap-token path remains.

   Security notes (design constraints, not extra work): claim code
   single-use + expiry (the bootstrap token's 24 h expiry is the
   precedent); QR rotates periodically while unclaimed; the owner claim
   happens over LAN / SoftAP only, never via the relay; one credential per
   phone, revocable in Settings.

### Phase 1b — Remote access: Tailscale primary (Kiel's decision, Dec 6)

**Decision: Tailscale is the primary remote method. Cloudflare Tunnel is
dropped** — it loses on the two points that matter here: traffic is
TLS-terminated at Cloudflare's edge (Cloudflare can see plaintext; extra
edge hop vs direct P2P) and there is a hard scale cliff ($4.50/tunnel/mo
beyond 1,000). **Tailscale wins on speed** (direct P2P WireGuard where NAT
traversal succeeds; DERP-relayed, still WireGuard-encrypted, where it
doesn't) — though no benchmark has been run yet, so don't quote a number
until it's measured against the dropped Cloudflare path.

**The flow (Kiel, Dec 6): scan the QR, tap "Sign in with Google", and
everything sets itself up with no password.** This is a real, already-shipped
pattern (`tailscale up --qr`, used by Steam Deck and others): the Pi runs
`tailscale up --qr`, which prints a single-use, short-lived login URL
(`https://login.tailscale.com/a/<code>`) plus a QR encoding it. The user
scans it, taps Sign in with Google, and the Pi joins *that user's* tailnet
— no key pasted into the Pi, no project-held secret. The phone installs the
Tailscale app, signs in with the same Google account, toggles Connect on,
and reaches the Pi at its MagicDNS name / 100.x address. Honest wording
for the onboarding copy: the user *does* create a Tailscale account, but it
is exactly one Google tap — no registration form, no Tailscale password
("Sign in with Google to create your free private network").

What already exists (reuse): `detect_tailscale_status`
(`providers.rs:30-83`) already returns the Pi's tailnet IP addresses and
MagicDNS name — that is what a QR/phone flow needs, but nothing consumes it
today. The 1-Click Join Tailnet GUI exists (web `RemotePortal.svelte`,
Slint `dev-tailscale`), and the Tailscale code path exists
(`providers.rs` Tailscale half, `remote.rs:147-170`
`post_tailscale_connect`, `config.rs` `tailscale_enabled`).

What's manual / missing today (the gap): the current join is **auth-key
only** — `connect_tailscale(auth_key, …)` builds exactly one command,
`tailscale up --authkey=<key> --hostname={site_id}`, and never inspects
stdout; there is no code path that runs bare `tailscale up`, captures a
login URL, or exposes one to the UI (`"login.tailscale.com"` = 0 hits,
`"oauth"` = 0 hits). The `tailscale` binary is **not bundled** in the
image or any installer (only a fallback hint string telling the user to
curl the install script), and no code ever starts, enables, or checks the
`tailscaled` daemon. The phone side has **no tailnet awareness**:
`connection.ts` only knows transports `'lan' | 'relay'` — today a phone
reaches the Pi over Tailscale only by the user manually opening its
Tailscale IP/MagicDNS name as a plain LAN URL. And the pre-auth-key route
*cannot* be zero-touch: a key must come from the user's own tailnet, which
the project has no access to — the interactive QR login is the only
zero-touch path, and it is the one Kiel described.

1. **S — Bundle `tailscaled` in the image and make sure it runs.**
   Add Tailscale to the image packages (`os-image` `00-packages` +
   `00-run.sh` enable) and/or the `.deb`/RPM deps and `install-pi.sh`.
   Note: the daemon runs as user `opensolar` while `connect_tailscale`
   spawns bare `tailscale` with no `sudo` — a likely privilege failure
   mode to fix as part of this.
2. **S–M — Interactive-login endpoint.** New endpoint in `remote.rs` /
   `providers.rs`: run `tailscale up --hostname={site_id}` *without*
   `--authkey` as a background process, stream/capture stdout, extract
   the `login.tailscale.com/a/…` URL, and expose it (pollable status field
   or SSE) plus a timeout/cancel. Today's `connect_tailscale` is
   synchronous `output()` with stdout discarded — it cannot surface a URL
   without restructuring. The `tailscale up` process **must stay alive**
   until approval; killing it (or wrapping it in `timeout`) means the
   login never finalises, and each fresh `up` regenerates the node key
   and creates a duplicate machine entry.
3. **S — First-run screen shows the Tailscale login QR.** Render the
   login URL as a QR (use a QR library in the UI, not terminal ASCII art),
   with the UFP centre logo per Phase 1 #2, and show states: waiting /
   waiting-for-approval / connected (tailnet IP + MagicDNS name) /
   login-expired (regenerate button) / no-internet. Reuse the existing
   pairing-QR SVG rendering (`render_pairing_qr_svg`) — but the payload
   changes from relay JSON to the login URL. Whoever scans the QR first
   claims the Pi into *their* tailnet, so show it only in onboarding
   mode and expire/regenerate it.
4. **S — Phone joins the same tailnet.** Post-join screen: the dashboard's
   tailnet URL as a tappable/copyable link, plus a deep link to the
   Tailscale app in the store. V1: plain HTTP over the tailnet
   (`http://<pi>.<tailnet>.ts.net:18081`, no certificate step — the
   WireGuard tunnel itself is the encryption). Follow-up: `tailscale
   serve --bg --https=443` for `https://<hostname>.<tailnet>.ts.net`
   (needs MagicDNS + HTTPS Certificates enabled in the admin console, and
   enabling certs publishes names to the public Certificate Transparency
   ledger — one extra admin-console tap, which is why it's a follow-up).
5. **S — PWA tailnet awareness.** `connection.ts` failover gains a third
   candidate: the Pi's MagicDNS name/IP from `detect_tailscale_status`,
   so the PWA prefers `https://<pi>.<tailnet>.ts.net` (or the 100.x IP)
   when on the tailnet, instead of only `lan_hint` / origin / relay.
   Without this, the user still has to type the address by hand.
6. **S — Re-auth + 180-day node-key expiry handling.** Default node-key
   expiry is 180 days; when it lapses the Pi drops off the tailnet until
   re-authenticated from the Pi (`tailscale up --force-reauth` + a fresh
   QR scan). V1 answer: onboarding shows a "Disable key expiry"
   instruction + deep link (Admin Console → Machines → Pi) on the
   "you're connected" screen. Plus: detect approaching expiry, notify,
   and re-run the QR login; and a factory-reset / logout path
   (`tailscale logout` + clear state) for resale/transfer. (Tagging a
   device disables expiry automatically, but tagging needs an auth key or
   OAuth client — the rejected pre-auth route — so it's not available in
   the interactive flow. The phone's own key also expires in 180 days,
   but re-auth in the app is a tap, so this is a Pi-side problem only.)
7. **S — Remote settings stop asking the user to choose.** The Remote
   Portal UI stops presenting mode selection up front; mode choice moves
   to an Advanced section. Default state after the scan is simply
   "Remote: on (Tailscale)".
8. **S — Honest blockers to verify before shipping.** Login-URL lifetime
   is short and the exact duration is unverified — verify empirically,
   and ship the Refresh/regenerate QR button. Device approval: Tailscale
   auto-approves new devices by default, but if the user turned on manual
   approval the Pi sits "Waiting for approval" — the Pi UI must show that
   state distinctly from a failed login. Tailnet Lock: if on, a new node
   needs signing from a trusted signing node — surface a clear error,
   don't hang. Wrong Google account: the Pi lands in someone else's
   tailnet — show "this Pi joined `<tailnet>`" plus an unjoin/reset path.
   Personal-plan licence is an open question, not a verified blocker:
   Personal is $0, non-commercial use only, up to 6 users / unlimited
   user devices (April 2026 rework) — whether Tailscale treats
   "recommended access method for a commercial product" as commercial use
   was not verified; confirm with Tailscale before launch copy promises
   "free forever". Cost to the project is $0 either way; cost to the user
   is $0 on Personal. Second household member: invite to the tailnet
   (counts toward the 6-user cap) or node sharing — a second flow, not
   part of first-boot.

   **Fallback (if the user won't install an app or create a Tailscale
   account): the project-hosted relay** (snitun / frp / Pangolin on a
   ~$5/mo VPS) — the only browser-only, no-app, no-account fallback,
   E2E TLS possible with SNI routing, flat cost; costs the project ops
   time (TLS, abuse, uptime). Note the tension with the cleanup below:
   Kiel's call is to remove the relay once Tailscale works, which leaves
   Tailscale-only remote long-term — if that trade is accepted, there is
   no hosted fallback and the relay goes entirely (Phase 1c).

### Phase 1c — Relay cleanup (after Tailscale works, not before)

Kiel's call (Dec 6): once the Tailscale path is done, clean out the relay
junk — we don't need it anymore. This is a **later chunk, after Tailscale
works — not before**, and it is sequenced after the QR flow because the QR
flow is the bridge: (1) land the Tailscale interactive login +
tailnet-aware PWA + new QR payload first, moving `PairingPayload` /
`render_pairing_qr_svg` / claim-code / device-identity out of
`opensolar-tunnel`; (2) then delete the relay pieces below; (3) docs
(`plan.md` §9.1/§9.2, README, mobile README) and CI relay-build
references last.

**REMOVE — relay-only, no other consumer:**
- Whole crate `relay/opensolar-relay/` (tunnel/auth/RBAC/push/proxy,
  `auth.rs` TOTP/passkey/JWT, `db.rs` SQLite users/sites/members/push
  subscriptions/alerts) + workspace member (`Cargo.toml:16`) + CI builds
  (`.github/workflows/ci-and-release.yml:77,272`,
  `deploy/build-rpm-ci.sh:25`) + `deploy/relay/` (Dockerfile,
  docker-compose.yml, Caddyfile) + README relay sections.
- `edge/crates/opensolar-tunnel/src/client.rs` —
  `spawn_reverse_tunnel_client` (called only from `remote.rs:69-75`) with
  it the `tunnel_internal_token` loopback-token machinery
  (`auth.rs:200-209,269-273,342,362-364`) and `TunnelTelemetry`
  (`client.rs`, `poller.rs`, `main.rs`, `system.rs`
  `tunnel_connected`/`tunnel_rtt_ms` args).
- `edge/crates/opensolar-core/src/tunnel.rs`: `TunnelFrame` + `SiteRole`
  (appear only in relay/tunnel code paths).
- `RemoteMode::OpenRelay` and `::CloudflareTunnel` (`config.rs:344-349`);
  keep `LocalOnly` + `Tailscale`. Removing the variants forces touching
  the `system.rs` remote-mode mapping and the mode `<select>`
  (`RemotePortal.svelte:573-579`).
- `RemoteConfig.relay_url` (`config.rs:323,355`) and the
  `wss://relay.opensolarpi.org` default.
- Edge endpoints `GET /api/v1/remote/pairing-qr.svg` (or repurpose — see
  below) and `POST /api/v1/remote/cloudflare/connect`; `spawn_edge_tunnel`
  (`remote.rs:16-75`); `post_cloudflare_connect` goes,
  `post_tailscale_connect` **stays**.
- Web relay portal: `RemotePortal.svelte:295-534` (relay branch of the
  connection banner, Multi-Site Relay Portal login/register, relay TOTP
  setup, "Claim a Raspberry Pi" panel, site cards, RBAC members panel);
  `api.ts:311-455` relay helpers (`relayAuthenticate`,
  `relayFetchSites`, `relayClaimSite`, `relayFetchMembers`,
  `relayUpsertMember`, `relayRemoveMember`, `relaySetupTotp`,
  `relayEnableTotp`, `relayFetchAlerts`); `connection.ts`
  `RelaySession` / relay failover branch / relay `Authorization: Bearer`
  handling; `types.ts:352-394` relay types, `RemoteStatusResponse.tunnel`
  + `cloudflare` blocks, `ActiveConnectionInfo.transport: 'relay'`.
- oscli relay surface: `--relay` / `--token` flags, `Login` / `Sites` /
  `Claim` / `Site` / `Ssh` subcommands, relay `SiteAction`s,
  `CliSavedAuth`, `resolve_relay_creds`, `run_ssh_proxy`. Keep local
  `Metrics` / `Watch` / settings / modbus-scan.
- E2EE remote SSH via relay: `proxy_ssh_ws`, `TunnelFrame::TcpOpen` /
  `TcpData`, `RemoteConfig.ssh_enabled` / `ssh_port` + the toggle,
  `oscli ssh proxy`. (Tailscale's own SSH is a different thing and is not
  in the repo.)
- Cloudflare code (dropped): `providers.rs:131-208`, `remote.rs:172-190`,
  `RemotePortal.svelte:645-666`. Note: a missing `cloudflared` binary
  still returns `ok:true` today.
- Mobile: `native-bridge.ts:43-74` `registerNativePush` posts APNs/FCM
  tokens to the relay's `/api/v1/push/subscriptions` — remove or retarget
  (it has no callers today anyway). Keep `discoverLocalPis` (LAN probe)
  and `provisionPiOverBle`.
- Slint: status line (`main.rs:1435-1446`) drops relay/claim/cloudflare/SSH
  fields; `dev-cloudflare` callback removed; `dev-tailscale` kept. Note
  the Slint app **cannot show any QR** (`main.rs:3324`) — so no QR work
  there.

**STAY / REUSE — the QR onboarding flow reuses these; each is separable
from the relay:**
- **Pairing QR rendering — reusable, but lives in the wrong crate.**
  `render_pairing_qr_svg` (`identity.rs:110-122`) takes a
  `PairingPayload` and returns a self-contained SVG with no relay logic
  in it. It must **move** (e.g. into `opensolar-core` or `opensolar-api`)
  when `opensolar-tunnel` is deleted, and its caller
  `get_pairing_qr_svg` / `get_remote_status` (`remote.rs:88-124`) must be
  reshaped. The QR is displayed only in the web UI today
  (`RemotePortal.svelte:553-559`); there is **no dedicated first-run /
  onboarding screen** (`first-run OR first_run OR onboarding` = 0 hits)
  — Kiel's first-run QR screen is new UI.
- **`PairingPayload` (`core/tunnel.rs:189-198`) — reusable shape, one
  field must go.** `relay_url` is relay-specific and must be dropped /
  replaced (e.g. by the Pi's Tailscale MagicDNS name/IP and/or the
  interactive login URL). The other fields stay useful for the Tailscale
  QR flow: `site_id`, `site_name`, `lan_hint`, `claim_code`,
  `device_public_key`. Referenced in only 3 files, so the move is small.
- **Claim codes — relay-specific in current use, trivially
  repurposable.** `generate_claim_code` (`identity.rs:98-108`,
  `OSP-XXXX-XXXX`) is consumed today only by the relay claim flow. Keep
  the generator + `RemoteConfig.claim_code` + rotate endpoint only if the
  new QR flow reuses the code as a local pairing PIN (e.g. the phone
  proves it scanned the right Pi); otherwise it is relay junk and goes
  with the relay. This is a product decision, not a code constraint.
- **Ed25519 device identity — same verdict, with one extra tether.**
  `DeviceIdentity::load_or_generate` (`identity.rs:21-59`,
  `<data_dir>/keys/device.key`, 0600) is consumed only by the tunnel
  client, the relay's `verify_device_signature`, bootstrap, and
  `config.remote.device_public_key`. Extra tether: **offgrid
  backup/restore includes the key** — `backup.rs:433-446` reads it into
  `device_key_b64` in the `.ospbak` bundle and restores it. If the
  Tailscale flow needs no device identity (Tailscale provides node
  identity), the keypair can go — but then the backup format must drop
  `device_key_b64` (breaking restore compat for old backups) or keep the
  field vestigially. If a local pairing/verification use is defined, keep
  the keypair and move `identity.rs` with the QR code.
- **Tailscale code stays:** `providers.rs` Tailscale half, `remote.rs`
  `post_tailscale_connect`, `RemotePortal.svelte:608-643` panel,
  `api.ts:288-298`, Slint `dev-tailscale`, egui `api.rs:429-435`
  (unwired), `config.rs` `tailscale_enabled` /
  `tailscale_login_server`, `system.rs:48` (should become live status).
- **Local-auth TOTP QR is unaffected:** `auth.rs:774-790`
  `render_totp_qr_svg` and egui `qr_image` are local-admin 2FA,
  independent of the relay (the relay's own `totp_qr_svg` goes with the
  relay crate).

**Not relay junk — must stay:** Shelly **load-shed relays**
(`config.rs:1088-1113` `default_relay_kind() -> "shelly_gen2"`) are
unrelated hardware relays, not the remote-access relay. Do not touch.

## Phase 2 — The device wizard engine (what the phone wizard calls)

10. **M — Build the device identification wizard (backend + web).**
    `+ Add device` is intentionally disabled in the GUI today:
    `web/src/lib/components/DevicesView.svelte` — "adding a device needs
    the identification wizard, which does not exist yet." A new user
    literally cannot add a device through the UI. Phase 1 #7 is the
    phone-first shell; this is the engine under it.
11. **M — Auto-detect hardware.** The pieces exist but are disconnected:
    `GET /api/v1/discovery/serial` lists serial ports, `POST
    /api/v1/diagnostics/modbus-scan` scans registers, but today the user
    must pick a profile by hand (`docs/WIRING.md`: "Select the
    `ruixu_rx12k_saj_h2` profile … and run `oscli modbus-scan`") with
    manual host/port/space/start/count CLI args. Probe ports × profiles ×
    baud × unit ID and propose the match.
    *Why setup-easier: turns "pick from 19 profiles and verify offsets by
    hand" into "it found your RX-12K — confirm?"*
12. **S — Fix the out-of-box defaults: no fake devices.**
    `AppConfig::default()` (`edge/crates/opensolar-core/src/config.rs`)
    ships Kiel's own rig on localhost simulator ports — inverter_1 RX-12K
    on 127.0.0.1:15020, inverter_2 EG4 on 15021, battery_1 on 15022. A
    fresh install pretends to have his hardware. Defaults should be an
    empty device list + the wizard prompt, never the developer's sim rig.
13. **S — Dedicated RX-LFP48100 battery profile.** `battery_1` currently
    reads through the shared RUiXU 16S map (`ruixu_lithi2_16`) with an
    in-code comment: "no dedicated RX-LFP48100 profile yet … unverified
    for this pack; do not present it as verified." Pack count is
    auto-detected via BMS; only total bank capacity is manual.
14. **S — Make the first-run admin setup GUI-only on the image path
    (non-QR fallback).** Today the one-time bootstrap token (24 h) lives in
    a file on the Pi (`/var/lib/opensolarpi/keys/admin.token`, or
    `/opt/opensolar/data/keys/admin.token` on the image) and the installer
    only prints it for the curl-install path. On the flashed image SSH is
    disabled by default (`ENABLE_SSH=0`, `os-image/config`), so a headless
    user has no documented way to read the token. The QR flow (Phase 1)
    replaces this for most users; this chunk fixes the fallback.
15. **S — Force-change the well-known passwords in the GUI, not `passwd`.**
    OS user is `opensolar` / `opensolar` (pi-gen `FIRST_USER_PASS`,
    `os-image/config`) and the setup hotspot password is `opensolarpi`
    (`os-image/README.md`). First-run should prompt new passwords in the
    web UI instead of telling the user to open a terminal. (With QR
    pairing, the OS password prompt can ride along in the phone wizard.)
16. **S — TLS on the LAN, or at least stop sending setup credentials over
    plain HTTP.** The image serves plain HTTP on :8080
    (`os-image/README.md`: "Not in the image (yet) — Caddy / TLS").
    `deploy/Caddyfile.edge` exists but isn't in the image. Auto HTTPS
    (self-signed + mDNS) removes a manual reverse-proxy step — and matters
    more once the phone is claiming ownership over the hotspot.
17. **Later — BLE GATT Wi-Fi provisioning.** Claimed in older docs, not
    implemented (`os-image/README.md`). SoftAP works, so this is a
    nice-to-have after the wizard, not a blocker. The service UUID already
    exists (`wifi.rs`) and the mobile app already expects it.

## Phase 3 — Make the safety gates setup-friendly, not setup-blocking

18. **S–M — AGS dry-contact: define it in the profiles, don't make the
    user configure it.** The AGS engine exists (`ags.rs`, `offgrid.rs`),
    but no shipped profile defines `generator_dry_contact_enable`
    (zero profile hits; only validation code in
    `edge/crates/opensolar-api/src/offgrid.rs` refuses the mode). Add the
    register to the RX-12K / 12000XP profiles after the live scan, and let
    the wizard ask "generator connected?" and pre-fill relay mode/target.
    *Why setup-easier: AGS setup today is manual config that faults.*
19. **Gated — Let the wizard's live scan auto-verify the register map.**
    All 19 profiles are `register_map_verified: false`, writes stay
    blocked, and the escape hatch is a manual
    `control.allow_unverified_register_writes` opt-in
    (`write_pipeline.rs`). Instead: scan → match → mark that device's map
    verified automatically. This reframes the live scan as part of setup,
    not a separate expert chore. Gated on the live hardware scan.
20. **XS–S — Real CPU usage % telemetry.** Only `load_avg_1m` exists
    (`system.rs` reads `/proc/loadavg`); add `cpu_usage_pct` from
    `/proc/stat`. The layout footer already shows CPU temp; load average
    is not usage %.
21. **S — Alert-acknowledge endpoint.** `GET /api/v1/alerts/events` is
    read-only; the alert log can never be resolved server-side. Small POST
    setting `resolved`.

## Phase 4 — Remaining backend, re-ordered by setup impact

22. **S–M — TOTP recovery codes, then encrypt the TOTP secret at rest.**
    Zero hits for `recovery_code(s)`; `auth.rs` admits the secret is
    stored in the same SQLite KV as the password hash. Setup relevance:
    first-run 2FA must not strand a user with no recovery path — and it
    matters more once the phone is the owner's credential.
23. **S–M — Modbus RTU exception frames + unit-ID validation.** Only TCP
    MBAP framing exists (`opensolar-hal/src/modbus.rs`). Setup relevance:
    miswired or wrong-unit-ID hardware fails confusingly during detection;
    clear errors are setup ease.
24. **M, safety-critical — Telemetry loss shows stale/unknown, never
    healthy numbers.** Only the GUI renders `—` after 5 s
    (`pi-native-egui/src/layout.rs`); no staleness handling found in the
    daemon paths. A dead poller risks the generator never starting — and a
    fresh install showing healthy numbers from a dead poller is the worst
    first impression.
25. **M — Wire layout buttons/toggles/sliders to real config paths.**
    Layout screens render and bind live readings, but all controls are
    inert; GEN START/STOP stays safety-gated, never a bare tap.
26. **M — Layout/classic switch + Edge Admin sign-in on layout screens.**
    Needs Kiel's pick on the switch.
27. **M — Wire the VE.Direct shunt parser to a serial port.** Parser
    exists; `shunt_parallel.rs` falls back to fused inverter/BMS telemetry
    whenever no port is attached.
28. **M — Wire real homestead sensors, or mark simulated ones in the UI.**
    Backend already refuses simulated values for AGS interlocks
    (`offgrid.rs`: only `live:*` / `manual-override`); the UI marking is
    the gap.
29. **S — Surface the spot-tariff fallback honestly in the UI** when the
    offline duck-curve fallback is active (README advertises NordPool /
    EPEX / Octopus / Amber adapters).
30. **S, gated — Verify an SMS actually sends** (`AT+CMGS` in
    `local_alerts.rs`, never verified on hardware).
31. **S–M — Make the cabin beacon actually announce.** Config
    (`cabin_beacon_mode`, `cabin_beacon_gpio_pin`) and silence endpoint
    exist; the announce was in-memory-only in Dec.
32. **M–L, needs a decision — OCPP: implement it or remove the claim.**
    `EvChargerKind::Ocpp16j` adapter exists and the UI offers it, but Dec 3
    found it returns `ok: true` and sends nothing. A broken option in a
    setup UI is anti-ease.
33. **L, needs a decision — Slint layout loader.** PR #38 covers egui +
    web only; `pi-native/ui/appwindow.slint` is a fully static tree.
    Model-driven `for` loops (big lift) or build-time `.slint` codegen
    (rebuild per layout change). Kiel decides the approach first. Note:
    the first-run QR screen needs a home in Slint too — the loader
    decision gates that.

## Phase 5 — Hardware-gated (whenever hands are on real hardware)

- **Gated — Live hardware scan of the RX-12K (and 12000XP).** Read-only
  Modbus scan; unblocks profile verification (#19), AGS dry-contact (#18)
  and verified writes. Endpoint already exists
  (`POST /api/v1/diagnostics/modbus-scan`).
- **Gated — Real-Pi pass: easy-Pi installer, 1-click `.ospbak` restore,
  Tailscale failover, multi-site switcher.** All exist in code
  (`backup.rs`, `RemotePortal.svelte` failover banner); none verified
  end-to-end on a real Pi. The installer path is the one that matters most
  for setup ease — and the QR flow should be part of that pass, including
  the remote failover check (Phase 1b #5: LAN on Wi-Fi, tailnet off it).
- **Gated — Profile Studio produces PR-ready YAML from a live scan.**
  Endpoint exists (`offgrid.rs` `ProfileStudioBody { yaml }`); unverified
  against live hardware.
- **Gated — Slint Windows exe report** (does the v2 zip's
  `opensolarpi-native.exe` load on Kiel's work PC?) and **EG4 Modbus bus
  time ~500 ms/tick** perf tuning (biggest perf cost in the Dec 3 audit).
- **XS check — Confirm the `gh-pages` branch is selected in repo
  Settings** so the promo site is actually live.

## Items that work against easy setup (flagged)

- `install-pi.sh` fetches a `.deb` that no longer ships (404) — the
  one-command install is broken.
- No Pi image on the release (ARM64 job missing `dist/`) — the flash-and-go
  path doesn't exist.
- `+ Add device` disabled in the GUI — the core setup action is impossible
  without the wizard.
- Defaults are Kiel's sim rig on localhost — fresh installs show fake
  devices.
- Manual profile selection + CLI `oscli modbus-scan` with manual args —
  detection is a terminal chore.
- All 19 profiles unverified + `read_only_mode` default true + manual
  `allow_unverified_register_writes` opt-in — writes need three manual
  expert steps.
- AGS needs manual dry-contact config that no profile defines.
- Bootstrap token lives in a file, SSH off by default — first admin setup
  has no documented GUI-only path on the image. (The QR flow replaces this;
  until it lands, this is the gap.)
- Well-known passwords (`opensolar` / `opensolar`, hotspot `opensolarpi`)
  changed via `passwd` in a terminal.
- BLE provisioning claimed in older docs, not implemented; TLS not in the
  image (plain HTTP :8080).
- The pairing QR exists but is buried in Remote Portal settings — the
  first-boot moment doesn't use it.
- Remote access is a mode picker plus a pasted auth key / tunnel token the
  user must supply — the Tailscale binary isn't even bundled, the join is
  auth-key-only, and the phone has no tailnet awareness, so there is no
  zero-config remote path and the QR claim only covers the LAN side.
  (Fixed by Phase 1b; the relay itself is removed in Phase 1c.)

## Later-phase note — post-quantum cryptography (CNSA 2.0)

Noted Dec 4 ("note for later, not right now"). **Not immediate work; does
not displace the setup-ease sequencing above.** Recorded here so it isn't
dropped. What it would touch when the time comes:

- **TLS** — classical today: `reqwest` with `rustls-tls`, `tokio-tungstenite`
  with `rustls-tls-webpki-roots` (X25519/ECDSA). CNSA 2.0 needs ML-KEM
  (FIPS 203) hybrid key exchange once rustls supports it, for the remote
  tunnel and any HTTPS the box serves. This matters to the QR flow
  too: the phone-to-Pi claim handshake runs over that TLS, so the PQC
  migration has to cover the onboarding channel, not just remote access.
- **OTA signing** — ✅ DONE Dec 6, 2026: ML-DSA-87 (FIPS 204, CNSA 2.0
  strongest tier) from day one — no transition/dual-signing needed because
  no Ed25519 release key ever shipped. The daemon verifies ML-DSA-87
  signatures (`edge/crates/opensolar-sys/src/ota.rs`) and CI signs the
  tarball (Phase 0 #5). ML-KEM-1024 (FIPS 203) for TLS/key exchange is the
  remaining PQC piece (see TLS bullet above).
- **Stored secrets** — TOTP secret in plaintext SQLite KV (`auth.rs`),
  Ed25519 `device.key` carried in `.ospbak` backups, and now the
  auto-generated owner credentials from the QR flow (Phase 1 #5). Any PQC
  migration has to re-wrap or re-issue these; fix the plaintext storage
  first (Phase 4 #22), since PQC on top of plaintext secrets buys nothing.

## Suggested order if Kiel picks one thing

1. Phase 0 as one small PR (`mkdir -p dist` + version align +
   `install-pi.sh` repoint) → 2. **QR centrepiece (Phase 1 + 1b)** — kiosk on
   first boot, first-run screen, payload spec, claim handshake, passwordless
   credentials, phone handoff, **plus remote that just works (Tailscale
   primary: bundled binary, interactive QR login, tailnet-aware PWA)** → 3. Wizard engine + auto-detect (Phase 2)
   → 4. AGS dry-contact in profiles + scan auto-verifies maps (Phase 3)
   → 5. TOTP recovery codes → 6. Telemetry-loss staleness → 7. Slint
   loader decision. Hardware-gated items run whenever he has hands on the
   hardware — and the real-Pi pass should include the full QR flow
   end-to-end.

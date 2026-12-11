# OpenSolarPi Native Mobile App (Capacitor iOS & Android)

This workspace packages the exact same ultra-light Svelte 5 PWA (`../web/build`) into native iOS and Android binaries via **Capacitor 6** — zero duplicated UI code.

## Native Capabilities Included (`src/native-bridge.ts`)
- **Local discovery**: Probes local mDNS (`_opensolar._tcp.local`, `opensolar.local:8080`) on Wi-Fi; away from home the phone reaches the Pi over its Tailscale tailnet instead. (The old relay push/failover path was removed in Phase 1c — there is no hosted relay to fall back to, and no push endpoint to register with.)
- **BLE Wi-Fi Provisioning**: Discovers headless `OpenSolarPi-XXXX` Raspberry Pis via Bluetooth LE (`0000os01-736f-6c61-7270-696f70656e00`) and transmits Wi-Fi credentials without SSH.
- **Biometric Guard**: Prompts Face ID / Touch ID / Android BiometricPrompt before writing inverter settings.
- **Home-Screen Widgets**: Native templates in `widgets/ios/OpenSolarWidget.swift` (WidgetKit) and `widgets/android/OpenSolarWidgetProvider.kt` (AppWidget).

## Build Commands

```bash
cd mobile
npm install
npm run typecheck   # tsc --noEmit over src/
npm test            # vitest: payload parsing, claim codes, wizard, tailnet
npm run sync          # Builds ../web/build and copies into native projects
npm run ios:add       # First-time iOS Xcode project generation (macOS)
npm run android:add   # First-time Android Studio project generation
npm run ios:open      # Open in Xcode (attach widgets/ios/OpenSolarWidget.swift target)
npm run android:open  # Open in Android Studio
```

## First-boot onboarding (Phase 1 #6/#7, Phase 1b #4) — `src/onboarding/`

Phone-side scan + handoff and guided setup wizard. Framework-free DOM/TS
(no Svelte — this stream owns `mobile/` only); the PWA mounts it with:

```ts
import { mountOnboardingWizard } from './onboarding';
mountOnboardingWizard(document.getElementById('onboarding')!, {
  onDone: () => showDashboard()
});
```

- `payload.ts` — parses/validates the plain setup-link QR payload
  (`http://<ip>:8080/setup?...`; legacy `osp://onboard?...` also parses).
  Mirrors the daemon source of truth
  (`edge/crates/opensolar-core/src/onboarding.rs`), including its
  claim-code alphabet (`23456789ABCDEFGHJKLMNPQRSTUVWXYZ` — 2–9, A–Z
  except I/O; L/U allowed, 0/1 not) and 900 s payload TTL. Reach order
  is the daemon spec's: mDNS host first, LAN IP fallback.
- `qr-scan.ts` — camera QR scan via WebView `getUserMedia` + `jsQR`.
  Scanner choice: the maintained native scanner
  (@capacitor-mlkit/barcode-scanning) needs Capacitor 7/8 and this app
  is Capacitor 6; @capacitor-community/barcode-scanner is archived
  (peers Capacitor 5). The `getUserMedia` + jsQR path needs no native
  plugin and degrades cleanly on camera-denied (typed-code entry +
  mDNS discovery). When the app moves to Capacitor 8, swap the
  internals of `scanQrCode` for the ML Kit plugin — its return type
  stays the same.
- `claim.ts` — claim handshake client (`POST /api/v1/onboarding/claim`,
  see `src/onboarding/CONTRACT.md`). Tries the mDNS host then the LAN
  IP, then falls back to `discoverLocalPis` when the QR only carried a
  name. Typed 8-char claim-code entry (`claimSiteByCode`) is the
  no-camera fallback.
- `secure-store.ts` — owner credential behind the biometric lock
  (NativeBiometric keychain on native, Preferences/localStorage
  fallback); no password is ever stored.
- `wizard.ts` + `wizard-ui.ts` — guided setup wizard shell: scan →
  claim → home Wi-Fi (BLE provisioning via existing
  `provisionPiOverBle`) → detect inverter → detect batteries →
  generator? → confirm → live data. Same steps as the web wizard.
- `detection.ts` — **stub**: the Phase 2 detection engine does not
  exist yet. The wizard calls the typed `POST /api/v1/setup/detect`
  contract; a 404 maps to `not-available` and the wizard stays
  navigable end-to-end.
- `tailscale.ts` — tailnet panel: tappable dashboard link
  (`http://<pi>.<tailnet>.ts.net:18081`), Tailscale store deep link, and
  key-expiry guidance read from `GET /api/v1/remote/status`
  (`key_expiry` RFC 3339 / `key_expires_in_days` /
  `disable_key_expiry_url`). Absent expiry data is reported as
  unknown, never guessed.
- `CONTRACT.md` — the endpoint contract the mobile code is built
  against, with what exists vs what is still blocked on the daemon.

Dependency note: `@capgo/capacitor-native-biometric` was pinned at
`^6.2.2`, a version that never existed (6.x tops out at 6.0.4), so
`npm install` in `mobile/` could not run at all. Pinned to `^6.0.4`
(Dec 6, 2026) — the only change to a pre-existing dependency.

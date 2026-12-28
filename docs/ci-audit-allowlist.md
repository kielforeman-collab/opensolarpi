# CI audit allowlist (Phase 3.1)

The dependency-audit gate (`.github/workflows/ci-and-release.yml`,
job `audit`, mirrored by `scripts/ci-gates.sh --audit`) runs with no
`|| true`: a new advisory fails CI. The only way past it is an entry
in this allowlist, so exceptions stay visible and time-boxed instead
of being swallowed.

## Process

1. Prefer fixing: bump the dependency (Phase 3.2 owns the prune /
   unify work; a security bump should not wait for it).
2. If a fix is blocked (breaking major, no patched release, dev-only
   tooling), add an entry below **and** the matching machine-readable
   ignore:
   - Rust: `ignore = ["RUSTSEC-YYYY-NNNN"]` in `.cargo/audit.toml`,
     with the reason as a comment next to it.
   - npm: there is no per-advisory ignore in `npm audit`; the gate
     therefore audits production dependencies only (`--omit=dev`).
     A production advisory with no fix needs a documented entry here
     plus a temporary, narrowly-scoped gate change in the same PR —
     never a blanket `|| true`.
3. Every entry needs: advisory ID, affected package, why it cannot
   be fixed yet, what unblocks it, and a review-by date. Expired
   entries fail review, not silently roll over.
4. Remove the entry in the PR that lands the fix.

## Current entries

| Advisory | Package | Why | Unblocks when | Review by |
|---|---|---|---|---|
| RUSTSEC-2023-0071 | `rsa` 0.9.10 in standalone ESP32 lockfiles (`firmware/esp32/common`, `common-net`, `esp32-p4/{agc,slint,slint/simulator}`, `esp32-s3/crowpanel`) | Host-only (`cfg(not(target_os = "espidf"))`) verify-only public-key OTA signature check for host tests; firmware verifies via mbedTLS and ships no `rsa` code. Marvin Attack needs a private decryption key + timing oracle — neither exists here. | `rsa` 0.10 usable, or host verifier moves off `rsa` | 2027-03-28 |
| RUSTSEC-2026-0724 | `zbus` 5.19.0 in standalone GUI lockfiles (`pi-native`, `pi-native-egui`, `firmware/esp32/esp32-p4/slint{,/simulator}`) via `accesskit_unix`/`atspi` under eframe/Slint | Crafted session-bus message can disconnect the local GUI's accessibility bridge (local DoS; sender must already be on the user's D-Bus session). No `zbus` in daemon or firmware images. | accesskit/atspi (via eframe/Slint) bump to `zbus` >= 6.9 | 2027-03-28 |
| RUSTSEC-2026-0049, -0098, -0099, -0104, -0382 | `rustls-webpki` 0.102.8 via `rumqttc` 0.25.1 | Phase 3.2 unified TLS on rustls 0.23 / webpki 0.103 and removed rustls 0.22, but rumqttc (latest release) still pins webpki 0.102 directly — only as the type of its `tls::Error::WebPki` variant, which rumqttc never constructs. The MQTT handshake verifies through rustls 0.23/webpki 0.103, so the 0.102 verification code is unreachable; `cargo audit` flags presence, not reachability. | rumqttc bumps its `rustls-webpki` pin to 0.103 | 2027-03-28 (or the next rumqttc release, whichever comes first) |

Fixed in Phase 3.2 instead of allowlisted: `curve25519-dalek`
4.1.3 → 5.1.1 via ed25519-dalek 3 (RUSTSEC-2026-0620),
`libsqlite3-sys` 0.30.1 → 0.41 via rusqlite 0.44
(RUSTSEC-2026-0459), `rustls` 0.22.4 removed via rumqttc 0.25 +
axum 0.8 + reqwest 0.13 (RUSTSEC-2026-0346/-0349), Capacitor
6 → 9 in `mobile/` (dev-only `tar` GHSA via `@capacitor/cli`),
`serde_yaml` (archived) → `serde_yaml_ng`, TypeScript 5 → 7.1
(the held dependabot #144) with svelte-check's TS7 content
mapper. Remaining duplicate versions are upstream-pinned at
their latest releases (axum 0.8: base64 0.22/sha1 0.10;
reqwest 0.13: tower-http 0.6; serialport 4.10: nix 0.26/
bitflags 1; tungstenite 0.29: rand 0.9) and clear when those
upstreams move. Both AEADs stay: AES-256-GCM is the current
secrets-at-rest envelope (CNSA 2.0) and ChaCha20-Poly1305 is
the backup format plus legacy v1 TOTP decrypt — dropping
either breaks stored data; both moved to the 0.11
RustCrypto stack in Phase 3.2.

Fixed in Phase 3.1 instead of allowlisted: `serde_json`
1.0.154 → 1.0.157 (RUSTSEC-2026-0649/-0650/-0659, patch bump).
Unmaintained warnings (chrono, rustls-pemfile via rumqttc,
unsafe-libyaml via serde_yaml_ng) do not fail `cargo audit`;
they clear with the same upstream bumps tracked above.

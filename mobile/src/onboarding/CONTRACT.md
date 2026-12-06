# Onboarding endpoint contract (phone ↔ daemon)

Agreed shape the mobile claim/wizard code is built against (Phase 1 #3–#7,
Phase 1b #4). **Status Dec 6, 2026: none of the new endpoints below exist
yet in the daemon** — the daemon backend agent owns them. The mobile code
treats a missing endpoint as a clean, surfaced error, never as a silent
success. Update this file when the daemon lands them.

## 1. Claim handshake — `POST /api/v1/setup/claim` (NEW, Phase 1 #4)

Phone presents the claim code (+ its own device id) → daemon verifies,
marks the site claimed, mints the owner credential.

Request (LAN / SoftAP only, never via the relay):

```json
{
  "claim_code": "OSP-XXXX-XXXX",
  "phone_device_id": "<uuid, stable per phone>",
  "phone_public_key": "ed25519:<base64>"
}
```

`phone_public_key` is optional — WebCrypto only exposes Ed25519 in recent
browsers, so the phone omits it when unavailable and the daemon decides
whether `phone_device_id` alone is enough.

Response `200`:

```json
{ "owner_token": "<device-bound long-lived token>", "site_id": "<id>", "site_name": "<name>" }
```

Errors: `404` claim unknown · `410` claim expired / already used (single-use)
· `429` too many attempts (per-IP backoff; rotate after repeated failures,
same pattern as the relay claim) · `5xx` server error.

Daemon behaviour (plan Phase 1 security notes): claim code single-use +
expiry, rotates/invalidates after use, owner claim over LAN/SoftAP only,
one credential per phone, revocable in Settings.

## 2. Remote status — `GET /api/v1/remote/status` (EXISTS)

Already returns a `tailscale` block from `detect_tailscale_status` /
`parse_tailscale_status_json` (`providers.rs`, as landed by the daemon
agent in this worktree):

```json
{ "installed": true, "running": true, "ip_addresses": ["100.64.0.1"],
  "dns_name": "opensolarpi.tail123.ts.net", "detail": "BackendState: Running",
  "tailnet": "user@gmail.com",
  "key_expiry": "2026-06-04T12:00:00Z",
  "key_expires_in_days": 180, "key_expiry_warning": false,
  "disable_key_expiry_url": "https://login.tailscale.com/admin/machines" }
```

- `key_expiry` is the node-key expiry from `tailscale status --json`
  (`Self.KeyExpiry`, RFC 3339); omitted when the node has none.
  `key_expiry_warning` is true within 14 days / expired.
- `disable_key_expiry_url` is present only while connected; the phone
  uses it for the Admin Console link, falling back to the same URL.
- Absence of `key_expiry` is ambiguous (expiry disabled OR an older
  daemon build) — the phone reports it as "unknown" and never guesses
  "disabled".

## 3. Detection — `POST /api/v1/setup/detect` (NEW, Phase 2 — stub only)

The wizard shell calls this; the engine is Phase 2 (plan #10–#11).
Proposed contract (Phase 2 agent to confirm):

```json
// request
{ "kind": "inverter" | "battery" | "generator" }
// response 200
{ "kind": "inverter", "status": "found" | "multiple" | "none",
  "candidates": [{ "profile": "ruixu_rx12k_saj_h2", "label": "RUiXU RX-12K",
                   "confidence": 0.97, "transport": "modbus-tcp",
                   "address": "192.168.1.10:502" }] }
```

While the endpoint is absent the daemon answers `404` and the mobile
`detection.ts` stub maps that to `status: "not-available"` — the wizard
stays navigable and tells the user detection is not in this Pi build yet.

## 4. QR payload — `osp://onboard?...` (Phase 1 #3, LANDED in daemon)

Source of truth: `edge/crates/opensolar-core/src/onboarding.rs`
(`OnboardingPayload::to_uri` / `parse`, `normalize_claim_code`).
The phone parser in `mobile/src/onboarding/payload.ts` mirrors it,
including its claim-code alphabet (`23456789ABCDEFGHJKLMNPQRSTUVWXYZ` —
2–9 and A–Z except I and O; L and U allowed, 0/1 not) and its 900 s
payload TTL.

```
osp://onboard?v=1&host=opensolar.local&ip=<lan-ip>&site=<site-id>
  &name=<site-name>?&pub=<ed25519 device key>&claim=OSP-XXXX-XXXX&exp=<unix-expiry>
```

Parsed by `mobile/src/onboarding/payload.ts`. `host` and `ip` are each
optional but at least one must be present; `exp` is unix seconds and an
expired payload is rejected on the phone before any network call.
Reach order is the daemon spec's: mDNS `host` first, `ip` fallback.

Known leniency (deliberate, phone-side only): the daemon's `parse`
requires `host`, `pub` and `exp`; the phone accepts payloads missing
any of those so an older or partial QR still gets the user to the typed-
code / discovery fallbacks instead of a dead end.

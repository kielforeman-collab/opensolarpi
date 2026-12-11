# Owner authentication — passwordless, CNSA 2.0

Approved Dec 11, 2026 (voice call): device-token base, Tailscale identity
for remote, passkeys later, admin password demoted to an optional Settings
fallback. Kiel's requirement: post-quantum ready, highest recommended NSA
algorithms — **CNSA 2.0 highest category** throughout.

## The model

1. **Device token is the owner credential.** Scanning the first-run QR
   (plain `http://<lan-ip>:8080/setup?…` link) auto-claims; the daemon
   mints that phone a 256-bit CSPRNG token and shows it exactly once.
   Nothing is typed, no password exists in the happy path.
   - Format: `osp_dev_v1.sha-512.<64 hex>` — version and hash algorithm
     explicit in the token and in the stored record (crypto agility).
   - At rest: only the **SHA-512** hash is stored; constant-time compare.
   - Per-device records (name, created, last used) in Settings → Security;
     revoke there. Failed token guesses get exponential-backoff lockout.
   - Recovery is physical: re-pair from the panel / Remote-settings QR.
     Physical access is the root of trust.
   - Legacy Phase 1 tokens (`osp_dev_<hex>`, SHA-256 at rest) still verify
     and are upgraded to SHA-512 at rest on first use; the phone's existing
     token string keeps working.
2. **Tailscale identity for remote (opt-in).** Set
   `OPENSOLAR_TAILNET_OWNER_LOGIN=<your tailscale login>` on the daemon.
   Requests from a tailnet peer (100.64.0.0/10) that `tailscale whois`
   resolves to that login authenticate as the owner. Being on the tailnet
   alone is **not** trusted — a shared tailnet's other members must not
   administer the device — so without the configured login, tailnet
   identity grants nothing. Verdicts are cached 5 minutes per IP.
3. **Passkeys later.** WebAuthn needs HTTPS; raw LAN HTTP can't do it.
   Nothing in the credential format blocks adding them once an HTTPS
   story exists (e.g. over Tailscale).
4. **Admin password is an optional fallback** (Settings → Security),
   never a first-boot gate. Existing password installs keep working,
   including TOTP 2FA and recovery codes. `setup_required` now means
   "no owner exists" (no paired device and no password), so a claimed
   Pi never demands a password. The bootstrap token retires once any
   owner exists.

## CNSA 2.0 highest-category suite

| Purpose | Algorithm | Status |
|---|---|---|
| Symmetric encryption | **AES-256-GCM** | Applied: TOTP secret at rest (`v2.aes-256-gcm.…` envelope) |
| Hashing | **SHA-512** | Applied: device-token hash, recovery-code hash, HMAC-SHA-512 session tokens (`osp2.…`) |
| Key establishment | **ML-KEM-1024** | Staged: hybrid PQ TLS; identifier reserved in the credential format |
| Signatures | **ML-DSA-87** | Applied to OTA release signing (PR #47); staged for identity/passkey path |

Notes:

- Opaque symmetric tokens are already post-quantum resistant; no
  classically-signed JWT (Ed25519/ECDSA) is ever the credential.
- The TOTP wrap key is an independent random 256-bit secret
  (`keys/wrap.key`, mode 0600), **not** derived from the Ed25519 device
  identity: that public key is published in the onboarding QR, and Shor
  would recover the private key — and anything derived from it. Legacy
  v1 envelopes (XChaCha20-Poly1305, Ed25519-derived key) decrypt once at
  load and are re-wrapped as v2.
- Session tokens: `osp2` = HMAC-SHA-512; legacy `osp1` (HMAC-SHA-256)
  verifies until its 1-hour TTL expires, never issued again.
- SHA-2 family (SHA-512) is used rather than SHA-3 because CNSA 2.0
  specifies SHA-2.
- Honest gaps, staged not built: PQ/hybrid TLS (ML-KEM-1024), passkeys,
  and migrating the Ed25519 device identity itself to ML-DSA-87 (it is
  still used for device identity signing, no longer for wrapping keys).

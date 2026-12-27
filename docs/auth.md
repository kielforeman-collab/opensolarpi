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

## Google sign-in online + local password offline (Dec 14 2026)

Kiel's direction: sign in with Google when online — the username is the
Gmail address, no invented username/password — and a local password
fallback when the Pi has no internet.

- **Online:** "Sign in with Google" (OIDC authorization-code flow with
  PKCE S256, state + nonce, scopes `openid email`). The ID token is
  validated via Google's tokeninfo endpoint plus local aud/iss/exp/
  nonce/email_verified checks; success mints the usual `osp2` session.
  No Google password or refresh token is ever stored.
- **First sign-in** creates the owner account (email + Google `sub` in
  SQLite KV) and the UI prompts once to set a **local fallback
  password** — not the Google password, Argon2id-hashed on device
  (`POST /api/v1/auth/local-password`, authenticated session only).
- **Offline:** `POST /api/v1/auth/login` with `{email, password}` —
  Gmail address + local password. Same rate limiting as admin login.
  The legacy admin-password/bootstrap login and paired-device tokens
  keep working unchanged.
- **First-claim guard:** the first Google account to sign in becomes
  the owner, so that first sign-in must come from the LAN/tailnet —
  unless an allowed email is configured (Settings, or
  `OPENSOLAR_GOOGLE_ALLOWED_EMAIL`), in which case only that Gmail may
  ever claim or sign in (recommended).
- **Configuration:** entered in **Settings → Security → Google
  Sign-In** (client ID, client secret, redirect URIs, optional allowed
  Gmail) and effective immediately — the sign-in button appears once
  saved. The secret is stored on device **encrypted** (AES-256-GCM
  under the same independent wrap key as the TOTP secret), is never
  returned to the browser, logged, or committed, and a blank secret on
  re-save keeps the saved one. The `OPENSOLAR_GOOGLE_*` env vars remain
  as a **fallback** when nothing is saved in Settings; a saved config
  takes precedence, and removing it reverts to the env fallback.
  Reading/saving/removing the config is admin-gated like TOTP setup
  (`GET|PUT|DELETE /api/v1/auth/google/config`, owner credential
  required).
- **Multiple redirect URIs:** register one per address you open the UI
  at — tailnet hostname, `localhost`, LAN — in Google Cloud Console
  *and* in Settings (one per line). Starting sign-in picks the URI
  matching the request's origin/host; the callback validates that the
  URI pinned for the flow is still configured and that the flow did
  not return on a different configured address. With a single URI it
  is used unconditionally, as before. Env form:
  `OPENSOLAR_GOOGLE_REDIRECT_URIS` (comma/semicolon/newline separated);
  the original single `OPENSOLAR_GOOGLE_REDIRECT_URI` still works and
  is merged in when both are set.
- `OPENSOLAR_DISABLE_AUTH=1` (also `true`/`yes`/`on`) disables all gating
  (demo mode) — **loopback binds only**: with any truthy spelling the
  daemon refuses to start on a non-loopback bind (e.g. `0.0.0.0:8080`),
  so demo mode can never expose the API unauthenticated on the LAN.

### One-time Google Cloud Console setup (owner does this)

Google requires a registered OAuth client; nobody can create it for
you. Exact steps:

1. Open https://console.cloud.google.com/ and create/select a project
   (e.g. `opensolarpi`).
2. **APIs & Services → OAuth consent screen**: User type **External**,
   app name `OpenSolarPi`, your email for support/developer contact.
   Add yourself under **Test users** (keeps it in Testing mode — fine
   for a single-owner device, no Google verification needed).
3. **APIs & Services → Credentials → Create credentials → OAuth client
   ID**: Application type **Web application**, name `OpenSolarPi`.
4. **Authorized redirect URIs** — add every address you open the UI
   at, plus the callback path. Tailscale HTTPS example:
   `https://<your-pi>.<your-tailnet>.ts.net/api/v1/auth/google/callback`
   (enable HTTPS certs + `tailscale serve` on the Pi so that name
   reaches the daemon). For desktop dev also add:
   `http://localhost:18081/api/v1/auth/google/callback`
   (Google allows plain HTTP only for localhost.)
5. In the UI, open **Settings → Security → Google Sign-In**, enter the
   **Client ID** and **Client secret**, the same redirect URIs (one per
   line — **Add This Address** fills in the current one), and
   optionally your Gmail as the allowed account, then save. No restart
   needed; the secret is stored encrypted on the Pi and never shown
   again.

   Alternatively (fallback, e.g. for provisioning), set the daemon
   environment instead — never commit these values:

   ```sh
   OPENSOLAR_GOOGLE_CLIENT_ID=<client id>
   OPENSOLAR_GOOGLE_CLIENT_SECRET=<client secret>
   OPENSOLAR_GOOGLE_REDIRECT_URIS=https://<your-pi>.<your-tailnet>.ts.net/api/v1/auth/google/callback,http://localhost:18081/api/v1/auth/google/callback
   OPENSOLAR_GOOGLE_ALLOWED_EMAIL=<your gmail>
   ```

   (`OPENSOLAR_GOOGLE_REDIRECT_URI` with a single URI still works.) A
   config saved in Settings takes precedence over these; removing the
   saved config reverts to them.

6. Open the UI at one of the configured addresses, click **Sign in
   with Google**, consent, then set the local password when prompted.
   Done — online is Google, offline is Gmail + local password.

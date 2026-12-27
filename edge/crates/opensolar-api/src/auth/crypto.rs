#[allow(unused_imports)]
use super::*;

pub(super) type HmacSha256 = Hmac<Sha256>;
pub(super) type HmacSha512 = Hmac<Sha512>;
/// CNSA 2.0 highest-category algorithm suite for owner auth (Kiel's
/// direction, Dec 11 2026). Applied now: opaque 256-bit device tokens
/// hashed at rest with SHA-512, HMAC-SHA-512 session tokens, AES-256-GCM
/// for the TOTP secret at rest. Staged for later, named here so the
/// versioned credential format can slot them in without breaking paired
/// devices: ML-KEM-1024 hybrid key establishment (PQ TLS) and ML-DSA-87
/// signatures (already the OTA release-signing choice, PR #47). Passkeys
/// (WebAuthn) are also later — they need HTTPS, which raw LAN HTTP lacks.
/// No classically-signed token (Ed25519/ECDSA JWT) is ever the credential:
/// symmetric tokens are already post-quantum resistant.
pub const CNSA_SYMMETRIC_ALG: &str = "aes-256-gcm";
pub const CNSA_HASH_ALG: &str = "sha-512";
pub const CNSA_KEM_ALG: &str = "ml-kem-1024";
pub const CNSA_SIGNATURE_ALG: &str = "ml-dsa-87";
/// Current device-credential format version. v1 tokens look like
/// `osp_dev_v1.sha-512.<64 hex chars>` — version and hash algorithm are
/// explicit in the token and in the stored record (crypto agility).
/// Legacy Phase 1 tokens (`osp_dev_<64 hex>`, SHA-256 at rest) still
/// verify and are upgraded to v1/SHA-512 on first use.
pub const DEVICE_CREDENTIAL_VERSION: u32 = 1;
pub(super) const DEVICE_TOKEN_PREFIX_V1: &str = "osp_dev_v1.sha-512.";
pub(super) const DEVICE_TOKEN_PREFIX_LEGACY: &str = "osp_dev_";
pub(super) const ADMIN_HASH_KV_KEY: &str = "edge_admin_hash";
pub(super) const TOKEN_EPOCH_KV_KEY: &str = "edge_token_epoch";
pub(super) const REVOKED_JTIS_KV_KEY: &str = "edge_revoked_jtis_json";
pub(super) const BOOTSTRAP_CREATED_AT_KV_KEY: &str = "edge_bootstrap_created_at_ts";
/// Persisted TOTP (RFC 6238) second factor for the single Edge admin.
///
/// The secret is stored **encrypted** in the SQLite KV
/// (`edge_totp_secret_enc`, XChaCha20-Poly1305, see
/// [`encrypt_totp_secret`]): the wrapping key is derived from the
/// on-device Ed25519 identity key (`DeviceIdentity::derive_wrapping_key`),
/// so a bare database leak no longer hands out the secret. The legacy
/// plaintext key (`edge_totp_secret`) is only ever *read* — on startup an
/// existing plaintext secret is migrated to the encrypted form and the
/// plaintext KV entry is cleared (see `load_or_init`); nothing ever writes
/// plaintext again. The pending (not-yet-verified) enrolment secret is kept
/// only in memory so an abandoned enrolment never lands on disk.
pub(super) const TOTP_SECRET_KV_KEY: &str = "edge_totp_secret";
pub(super) const TOTP_SECRET_ENC_KV_KEY: &str = "edge_totp_secret_enc";
pub(super) const TOTP_ENABLED_KV_KEY: &str = "edge_totp_enabled";
/// Domain-separation label for the TOTP wrapping key derived from the
/// device Ed25519 private key.
pub(super) const TOTP_WRAP_LABEL: &str = "opensolarpi/totp-secret-wrap/v1";
/// Single-use TOTP recovery codes for the Edge admin (Phase 4 #22): JSON
/// list of [`RecoveryCodeRecord`]s. Only SHA-512 hashes are stored — the
/// raw codes are shown to the admin exactly once, when generated.
pub(super) const TOTP_RECOVERY_CODES_KV_KEY: &str = "edge_totp_recovery_codes_json";
/// How many recovery codes a fresh set contains.
pub const RECOVERY_CODE_COUNT: usize = 10;
/// Paired phones from the first-boot QR claim flow (Phase 1 #5): JSON list
/// of [`PairedDevice`] records. Only SHA-512 hashes of the device tokens
/// are stored — the token itself is shown once, to the phone that claimed.
pub(super) const PAIRED_DEVICES_KV_KEY: &str = "edge_paired_devices_json";
/// Google account owner (Dec 14 2026 direction): the owner's Gmail address
/// is the username. Online sign-in is Google OIDC; the existing Argon2id
/// admin-password hash becomes the *local fallback password* for offline
/// sign-in with that same Gmail address. Only the email + Google `sub`
/// are stored — never a Google password or refresh token.
pub(super) const OWNER_EMAIL_KV_KEY: &str = "edge_owner_email";
pub(super) const OWNER_GOOGLE_SUB_KV_KEY: &str = "edge_owner_google_sub";
/// GUI-saved Google OIDC client config (Settings → Security): one JSON KV
/// value holding client id, redirect URIs, optional allowed email, and the
/// client secret **encrypted** (AES-256-GCM under the same independent
/// wrap key as the TOTP secret — see [`encrypt_secret_at_rest`]). The
/// plaintext secret is never returned to a client, logged, or committed.
/// A saved config takes precedence; the `OPENSOLAR_GOOGLE_*` env vars are
/// the fallback when nothing is saved (deleting the saved config reverts
/// to them).
pub(super) const GOOGLE_CONFIG_KV_KEY: &str = "edge_google_config_json";
/// The one callback path every redirect URI must end with.
pub const GOOGLE_CALLBACK_PATH: &str = "/api/v1/auth/google/callback";
/// RFC 6265bis `__Host-` cookie prefix requires `Secure`, `Path=/`, and no `Domain`.
/// TLS termination is expected at a reverse proxy (e.g., Caddy/nginx) in front of `:8080`.
pub const SESSION_COOKIE_NAME: &str = "__Host-osp_session";
/// Edge session token TTL: 1 hour (paired with `POST /api/v1/auth/refresh`).
pub const SESSION_TTL_SECS: i64 = 3600;
/// Bootstrap-token rotation interval while the device is UNCLAIMED:
/// on startup, a token older than this is rotated (fresh token file +
/// timestamp) so a stale leaked copy dies — but expiry must never
/// brick setup, so while no owner exists the bootstrap path and the
/// token-free local setup stay available indefinitely (the claim
/// code/QR already rotates every 10 minutes; the panel is the root
/// of trust). Once an owner exists the token retires immediately,
/// unless explicitly pinned via `OPENSOLAR_ADMIN_TOKEN`.
pub(super) const BOOTSTRAP_TOKEN_TTL_SECS: i64 = 24 * 3600;
pub(super) const RATE_LIMIT_FREE_ATTEMPTS: u32 = 5;
pub(super) const RATE_LIMIT_MAX_BACKOFF_SECS: u64 = 900;
/// Hard cap on rate-limiter buckets (Phase 0.1, audit 1.9): distinct
/// client IPs must not grow the map without bound. Eviction prefers
/// expired, then oldest-unlocked buckets, so an actively locked-out
/// global key (`edge:admin`, `edge:device-token`, …) is evicted last.
pub(super) const RATE_LIMIT_MAX_BUCKETS: usize = 4096;
/// A bucket idle this long (and not locked) is forgotten: stale failure
/// counts must not lock the owner out months later.
pub(super) const RATE_LIMIT_BUCKET_TTL: StdDuration = StdDuration::from_secs(3600);
/// Cap/TTL for in-flight Google OAuth flows (Phase 0.1, audit 1.9).
/// Single-owner daemon: a handful of concurrent flows is plenty; the
/// public start endpoint must not be a memory-flood vector.
pub(super) const GOOGLE_PENDING_MAX: usize = 32;
pub(super) const GOOGLE_PENDING_TTL_SECS: i64 = 600;
/// Google sign-in starts allowed per IP (and globally) per minute.
pub(super) const GOOGLE_START_MAX_PER_MIN: u32 = 10;
/// Cap on cached `tailscale whois` verdicts (5-minute TTL per entry).
pub(super) const WHOIS_CACHE_MAX: usize = 256;
pub(super) const WHOIS_CACHE_TTL: StdDuration = StdDuration::from_secs(300);
/// Paired-device `last_seen_at` persistence debounce: at most one
/// background write per hour (legacy-credential upgrade excepted).
pub(super) const PAIRED_PERSIST_INTERVAL_SECS: i64 = 3600;
pub(super) const PAIRED_PERSIST_RETRY_SECS: i64 = 60;

#[allow(unused_imports)]
use super::*;

/// One phone paired by the first-boot claim flow (Phase 1 #5).
///
/// The phone holds the raw token (`osp_dev_<64 hex chars>`) in secure
/// storage; the daemon stores only its SHA-512 hash, so a database leak
/// does not hand out the credential. The token authenticates as the owner
/// (same rights as an admin session) until revoked in Settings or the
/// admin password rotates the epoch. Full WebAuthn passkeys are a
/// follow-up — the relay already has Passkey auth, but porting its server
/// flow to the Edge is a larger piece than this token path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_public_key: Option<String>,
    /// Hash of the raw device token, hex. SHA-512 for v1 credentials;
    /// legacy Phase 1 records hold SHA-256 until upgraded on first use.
    pub token_hash: String,
    /// Credential format version (0 = legacy Phase 1, 1 = current).
    #[serde(default)]
    pub credential_version: u32,
    /// Hash algorithm identifier for `token_hash` (crypto agility).
    #[serde(default = "default_legacy_hash_alg")]
    pub hash_alg: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<i64>,
}
pub(super) fn default_legacy_hash_alg() -> String {
    "sha-256".to_string()
}
/// Public view of a paired device (no token hash) for Settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDeviceInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_public_key: Option<String>,
    pub credential_version: u32,
    pub hash_alg: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<i64>,
}
/// Runtime paired-device record: the persisted form plus an atomic
/// `last_seen_at`, so noting a token use never needs a write lock
/// (Phase 0.1, audit 1.2). The atomic is authoritative in memory;
/// `record.last_used_at` is the last persisted value.
pub(super) struct PairedDeviceEntry {
    pub(super) record: PairedDevice,
    pub(super) last_seen: AtomicI64,
}
impl PairedDeviceEntry {
    pub(super) fn new(record: PairedDevice) -> Self {
        let last_seen = AtomicI64::new(record.last_used_at.unwrap_or(0));
        Self { record, last_seen }
    }

    pub(super) fn clone_entry(&self) -> Self {
        Self {
            record: self.record.clone(),
            last_seen: AtomicI64::new(self.last_seen.load(Ordering::Relaxed)),
        }
    }

    pub(super) fn last_seen_at(&self) -> Option<i64> {
        let ts = self.last_seen.load(Ordering::Relaxed);
        (ts > 0).then_some(ts)
    }

    pub(super) fn info(&self) -> PairedDeviceInfo {
        let mut info = self.record.info();
        info.last_used_at = self.last_seen_at();
        info
    }

    /// The form written to SQLite, with the atomic last-seen folded in.
    pub(super) fn persisted(&self) -> PairedDevice {
        let mut record = self.record.clone();
        record.last_used_at = self.last_seen_at();
        record
    }
}
impl PairedDevice {
    pub fn info(&self) -> PairedDeviceInfo {
        PairedDeviceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            device_public_key: self.device_public_key.clone(),
            credential_version: self.credential_version,
            hash_alg: self.hash_alg.clone(),
            created_at: self.created_at,
            last_used_at: self.last_used_at,
        }
    }
}
/// SHA-512 hex of a v1 device token (CNSA 2.0 hashing).
pub(super) fn hash_device_token(token: &str) -> String {
    use sha2::Digest;
    let mut hasher = Sha512::new();
    hasher.update(token.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
/// SHA-256 hex, only for verifying legacy Phase 1 device tokens and
/// recovery codes minted before the CNSA 2.0 upgrade.
pub(super) fn hash_legacy_sha256(value: &str) -> String {
    use sha2::Digest;
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub(super) fn is_device_token(token: &str) -> bool {
    token.starts_with(DEVICE_TOKEN_PREFIX_V1) || token.starts_with(DEVICE_TOKEN_PREFIX_LEGACY)
}
/// Whether `device`'s stored hash matches the presented token. A legacy
/// presentation matches either its original SHA-256 record or the
/// upgraded SHA-512 record (rehash of the same presented string), so a
/// phone paired before the CNSA upgrade keeps working with the token it
/// already holds. A v1 presentation only ever matches a SHA-512 record.
pub(super) fn device_token_matches(device: &PairedDevice, token: &str) -> bool {
    if is_legacy_device_token(token) {
        (device.hash_alg == "sha-256"
            && constant_time_str_eq(&device.token_hash, &hash_legacy_sha256(token)))
            || (device.hash_alg == CNSA_HASH_ALG
                && constant_time_str_eq(&device.token_hash, &hash_device_token(token)))
    } else {
        device.hash_alg == CNSA_HASH_ALG
            && constant_time_str_eq(&device.token_hash, &hash_device_token(token))
    }
}
pub(super) fn is_legacy_device_token(token: &str) -> bool {
    token.starts_with(DEVICE_TOKEN_PREFIX_LEGACY) && !token.starts_with(DEVICE_TOKEN_PREFIX_V1)
}

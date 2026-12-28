#[allow(unused_imports)]
use super::*;

/// One single-use TOTP recovery code (Phase 4 #22).
///
/// The raw code (`XXXX-XXXX-XXXX`, 12 Crockford-alphabet chars) is shown
/// to the admin exactly once, when the set is generated; only its SHA-256
/// hash is persisted, so a database leak does not hand out the codes. The
/// `suffix` (last 4 chars) is stored alongside so Settings can tell codes
/// apart without revealing enough to guess one (4 chars of a 12-char code
/// from a 32-char alphabet leaves 40 bits of entropy).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct RecoveryCodeRecord {
    pub(super) id: String,
    /// Hash of the normalized code (dashes stripped, uppercased), hex.
    /// SHA-512 for current sets; legacy sets hold SHA-256 (see `hash_alg`).
    pub(super) hash: String,
    #[serde(default = "default_legacy_hash_alg")]
    pub(super) hash_alg: String,
    /// Last 4 chars of the raw code, for display only.
    pub(super) suffix: String,
    pub(super) created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) used_at: Option<i64>,
}
/// Public view of a recovery code (no hash) for Settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryCodeInfo {
    pub id: String,
    pub suffix: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_at: Option<i64>,
}
impl RecoveryCodeRecord {
    pub(super) fn info(&self) -> RecoveryCodeInfo {
        RecoveryCodeInfo {
            id: self.id.clone(),
            suffix: self.suffix.clone(),
            created_at: self.created_at,
            used_at: self.used_at,
        }
    }
}
/// Normalizes a recovery code for comparison: strips dashes/spaces and
/// uppercases. Returns `None` when the result is not 12 Crockford-alphabet
/// characters.
pub(super) fn normalize_recovery_code(code: &str) -> Option<String> {
    const ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    let normalized: String = code
        .chars()
        .filter(|c| *c != '-' && *c != ' ')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if normalized.len() != 12 || !normalized.bytes().all(|b| ALPHABET.contains(&b)) {
        return None;
    }
    Some(normalized)
}
pub(super) fn hash_recovery_code(normalized: &str) -> String {
    use sha2::Digest;
    let mut hasher = Sha512::new();
    hasher.update(normalized.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct SessionPayload {
    pub(super) sub: String,
    pub(super) jti: String,
    pub(super) epoch: u64,
    pub(super) iat: i64,
    pub(super) exp: i64,
}

#[allow(unused_imports)]
use super::*;

pub(super) type HmacSha256 = Hmac<Sha256>;
pub(super) const BACKUP_MAGIC: &str = "OPENSOLARPI-ENC-BACKUP";
pub(super) const BACKUP_ENVELOPE_VERSION: u32 = 2;
pub const MIN_BACKUP_PASSPHRASE_LEN: usize = 12;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupFileInfo {
    pub filename: String,
    pub path: String,
    pub size_bytes: u64,
    pub created_at: String,
    pub encrypted: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupInventory {
    pub target_dir: String,
    pub keep_last: usize,
    pub backups: Vec<BackupFileInfo>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupActionResult {
    pub ok: bool,
    pub path: String,
    pub size_bytes: u64,
    pub sha256_hex: String,
    pub files_included: Vec<String>,
    pub message: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct BackupBundlePlaintext {
    pub(super) version: u32,
    pub(super) created_at: String,
    pub(super) site_id: String,
    pub(super) config_json: String,
    pub(super) sqlite_db_b64: String,
    pub(super) device_key_b64: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct EncryptedBackupEnvelope {
    pub(super) magic: String,
    pub(super) version: u32,
    pub(super) created_at: String,
    pub(super) salt_b64: String,
    pub(super) nonce_b64: String,
    pub(super) ciphertext_b64: String,
    pub(super) hmac_sha256_b64: String,
}

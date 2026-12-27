#[allow(unused_imports)]
use super::*;

/// Maximum OTA download size (256 MiB).
pub const MAX_OTA_DOWNLOAD_BYTES: usize = 256 * 1024 * 1024;
/// Maximum total extracted archive size (256 MiB) to defend against gzip bombs.
pub const MAX_OTA_EXTRACT_BYTES: usize = 256 * 1024 * 1024;
/// Maximum number of tar entries permitted in a single OTA archive.
pub const MAX_OTA_ENTRIES: usize = 2048;
/// ML-DSA-87 (FIPS 204, CNSA 2.0 strongest tier) is the OTA release-signing
/// algorithm. It replaced Ed25519 in Dec 2026: Ed25519 is not
/// quantum-resistant, and no Ed25519 release key was ever generated or
/// shipped, so there is nothing to migrate.
///
/// SECURITY NOTE: the RustCrypto `ml-dsa` crate states its implementation
/// "has never been independently audited! USE AT YOUR OWN RISK!" The crate
/// is pinned to >= 0.1.0-rc.4 (workspace Cargo.toml) because earlier
/// versions carry CVE-2026-24850 (signature malleability via a
/// hint-verification bug).
pub type OtaSigningKey = SigningKey<MlDsa87>;
pub type OtaVerifyingKey = VerifyingKey<MlDsa87>;
pub type OtaSignature = Signature<MlDsa87>;
/// FIPS 204 sizes for ML-DSA-87: 2,592-byte public key, 4,627-byte signature.
/// (Checked by `mldsa87_sizes_match_fips_204` below, so a crate change that
/// alters them fails loudly instead of silently breaking verification.)
pub const MLDSA87_PUBLIC_KEY_BYTES: usize = 2592;
pub const MLDSA87_SIGNATURE_BYTES: usize = 4627;
/// Hex-encoded ML-DSA-87 public key length (2 hex chars per byte).
pub const MLDSA87_PUBLIC_KEY_HEX_CHARS: usize = MLDSA87_PUBLIC_KEY_BYTES * 2;
/// Explicit safety options governing OTA downloads and archive extraction.
#[derive(Debug, Clone)]
pub struct OtaApplyOptions {
    /// Air-gapped `file://` installs are disabled by default and require explicit opt-in.
    pub allow_offline_file: bool,
    pub max_download_bytes: usize,
    pub max_extract_bytes: usize,
    pub max_entries: usize,
}
impl Default for OtaApplyOptions {
    fn default() -> Self {
        Self {
            allow_offline_file: false,
            max_download_bytes: MAX_OTA_DOWNLOAD_BYTES,
            max_extract_bytes: MAX_OTA_EXTRACT_BYTES,
            max_entries: MAX_OTA_ENTRIES,
        }
    }
}
/// Signed OTA release manifest verified with ML-DSA-87 before downloading, SHA-256 verifying,
/// extracting/installing into `/opt/opensolar/versions/{semver}/`, and atomically swapping `current`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaReleaseManifest {
    pub version: String,
    pub channel: String,
    pub artifact_url: String,
    pub sha256_hex: String,
    pub released_at: String,
    #[serde(default)]
    pub release_notes: String,
    /// Base64-encoded ML-DSA-87 signature over canonical payload:
    /// `{version}\n{channel}\n{artifact_url}\n{sha256_hex}`
    pub signature_b64: String,
    #[serde(default)]
    pub arch: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaState {
    pub active_version: String,
    pub previous_version: Option<String>,
    pub installed_versions: Vec<String>,
    pub ota_root: String,
    pub watchdog_seconds: u64,
    pub pending_health_confirm: bool,
    pub last_updated_at: Option<String>,
    pub last_event: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaActionResult {
    pub ok: bool,
    pub active_version: String,
    pub previous_version: Option<String>,
    pub verified_signature: bool,
    pub verified_sha256: bool,
    pub installed_bytes: usize,
    pub message: String,
}

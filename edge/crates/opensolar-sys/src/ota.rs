use anyhow::{anyhow, Context, Result};
use base64::Engine;
use chrono::{DateTime, Utc};
use flate2::read::GzDecoder;
use futures_util::StreamExt;
use ml_dsa::{
    Generate, KeyExport, KeyInit, Keypair, MlDsa87, Signature, SignatureEncoding, Signer,
    SigningKey, Verifier, VerifyingKey,
};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read, Write as _};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tar::{Archive, EntryType};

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

pub fn canonical_manifest_message(m: &OtaReleaseManifest) -> String {
    if m.arch.trim().is_empty() {
        format!(
            "{}\n{}\n{}\n{}",
            m.version.trim(),
            m.channel.trim(),
            m.artifact_url.trim(),
            m.sha256_hex.trim().to_lowercase()
        )
    } else {
        format!(
            "{}\n{}\n{}\n{}\n{}",
            m.version.trim(),
            m.channel.trim(),
            m.artifact_url.trim(),
            m.sha256_hex.trim().to_lowercase(),
            m.arch.trim()
        )
    }
}

/// Sign an OTA manifest using an ML-DSA-87 signing key (used by release CI
/// and tests). The signature is deterministic (FIPS 204, empty context).
pub fn sign_ota_manifest(manifest: &mut OtaReleaseManifest, signing_key: &OtaSigningKey) {
    let msg = canonical_manifest_message(manifest);
    let sig = signing_key.sign(msg.as_bytes());
    manifest.signature_b64 = base64::engine::general_purpose::STANDARD.encode(sig.to_bytes());
}

/// Generate a fresh ML-DSA-87 release-signing keypair. Returns the signing
/// key and the hex-encoded public key. The signing key's 32-byte seed
/// (`signing_key.to_seed()`) is the private key material: it must be stored
/// as a CI secret, never committed or logged.
pub fn generate_mldsa87_keypair() -> (OtaSigningKey, String) {
    let sk = OtaSigningKey::generate();
    let pk_hex = mldsa87_public_key_hex(&sk);
    (sk, pk_hex)
}

/// Hex-encoded ML-DSA-87 public key for a signing key (5,184 chars).
pub fn mldsa87_public_key_hex(signing_key: &OtaSigningKey) -> String {
    hex_encode(signing_key.verifying_key().to_bytes().as_slice())
}

/// Rebuild an ML-DSA-87 signing key from its 32-byte seed, given as 64 hex
/// chars. Used by release CI (`oscli ota sign-manifest`), which takes the
/// seed from the `OTA_MLDSA87_SIGNING_KEY` secret.
pub fn mldsa87_signing_key_from_seed_hex(seed_hex: &str) -> Result<OtaSigningKey> {
    let seed_bytes = hex_decode(seed_hex.trim())
        .context("ML-DSA-87 seed must be 64 hex characters (32-byte seed)")?;
    let seed = ml_dsa::Seed::try_from(seed_bytes.as_slice())
        .map_err(|_| anyhow!("ML-DSA-87 seed must be 32 bytes"))?;
    Ok(OtaSigningKey::from_seed(&seed))
}

/// Detached ML-DSA-87 signature of raw bytes, base64-encoded. Used for the
/// release tarball's `.sig` file (the daemon verifies the signed manifest,
/// not this file — the `.sig` lets anyone verify the tarball itself).
pub fn sign_bytes_detached(signing_key: &OtaSigningKey, bytes: &[u8]) -> String {
    let sig = signing_key.sign(bytes);
    base64::engine::general_purpose::STANDARD.encode(sig.to_bytes())
}

/// Verify a detached ML-DSA-87 signature over raw bytes against the
/// configured release public key (hex or base64).
pub fn verify_bytes_detached(
    public_key_encoded: &str,
    bytes: &[u8],
    signature_b64: &str,
) -> Result<()> {
    let key_bytes = decode_key_bytes(public_key_encoded)?;
    let vk = OtaVerifyingKey::new_from_slice(&key_bytes)
        .map_err(|_| anyhow!("ML-DSA-87 public key must be 2592 bytes"))?;
    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(signature_b64.trim())
        .context("Invalid base64 detached signature")?;
    let sig = OtaSignature::try_from(sig_bytes.as_slice())
        .map_err(|_| anyhow!("ML-DSA-87 signature must be 4627 bytes"))?;
    vk.verify(bytes, &sig)
        .map_err(|_| anyhow!("Detached ML-DSA-87 signature verification failed"))
}

/// Verify an OTA manifest's ML-DSA-87 signature against the configured
/// release public key (5,184-char hex or base64 of the 2,592-byte key).
pub fn verify_ota_manifest_signature(
    manifest: &OtaReleaseManifest,
    public_key_encoded: &str,
) -> Result<()> {
    let key_bytes = decode_key_bytes(public_key_encoded)?;
    let vk = OtaVerifyingKey::new_from_slice(&key_bytes)
        .map_err(|_| anyhow!("ML-DSA-87 public key must be 2592 bytes"))?;

    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(manifest.signature_b64.trim())
        .context("Invalid base64 OTA signature")?;
    let sig = OtaSignature::try_from(sig_bytes.as_slice())
        .map_err(|_| anyhow!("ML-DSA-87 signature must be 4627 bytes"))?;

    let msg = canonical_manifest_message(manifest);
    vk.verify(msg.as_bytes(), &sig)
        .map_err(|_| anyhow!("OTA ML-DSA-87 signature verification failed — refusing update"))
}

/// Decode a configured ML-DSA-87 release public key: 5,184-char hex
/// (canonical, as stored in config) or base64 of the 2,592-byte key.
/// An optional `mldsa87:` prefix is accepted and stripped.
fn decode_key_bytes(encoded: &str) -> Result<Vec<u8>> {
    let trimmed = encoded.trim().trim_start_matches("mldsa87:");
    if trimmed.len() == MLDSA87_PUBLIC_KEY_HEX_CHARS
        && trimmed.chars().all(|c| c.is_ascii_hexdigit())
    {
        return hex_decode(trimmed);
    }
    base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .context("Public key must be 5184-char hex or base64")
}

pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Decode a hex string into bytes (odd length or non-hex input errors).
pub fn hex_decode(hex: &str) -> Result<Vec<u8>> {
    let hex = hex.trim();
    if hex.len() % 2 != 0 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        anyhow::bail!("Invalid hex string (must be even-length hex)");
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    for i in (0..hex.len()).step_by(2) {
        out.push(u8::from_str_radix(&hex[i..i + 2], 16)?);
    }
    Ok(out)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex_encode(&h.finalize())
}

fn resolve_ota_root(data_dir: &Path) -> PathBuf {
    // Phase 1.2: probe prod-root writability once per process —
    // get_ota_state is polled and must not create/delete a file
    // on every read.
    static PROD_WRITABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let prod = Path::new("/opt/opensolar/versions");
    let writable = *PROD_WRITABLE.get_or_init(|| {
        prod.exists()
            && std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(prod.join(".writable_check"))
                .map(|_| {
                    let _ = std::fs::remove_file(prod.join(".writable_check"));
                    true
                })
                .unwrap_or(false)
    });
    if writable {
        return prod.to_path_buf();
    }
    data_dir.join("ota").join("versions")
}

/// Phase 1.2: atomic ota-state.json write (temp + fsync + rename +
/// dir fsync) — a power cut never leaves a torn state file.
fn save_meta(root: &Path, meta: &PersistedOtaMeta) -> Result<()> {
    opensolar_core::atomic_write_file(
        &root.join("ota-state.json"),
        serde_json::to_string_pretty(meta)?.as_bytes(),
        false,
    )
}

fn sha256_file_hex(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex_encode(&h.finalize()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedOtaMeta {
    active_version: String,
    previous_version: Option<String>,
    #[serde(default)]
    pending_health_confirm: bool,
    last_updated_at: Option<String>,
    last_event: String,
}

fn load_or_init_meta(root: &Path) -> Result<PersistedOtaMeta> {
    std::fs::create_dir_all(root)?;
    let meta_path = root.join("ota-state.json");
    if meta_path.exists() {
        let raw = std::fs::read_to_string(&meta_path)?;
        return serde_json::from_str::<PersistedOtaMeta>(&raw).map_err(|e| {
            anyhow!(
                "Corrupt OTA state file {}: {e} — refusing to reset",
                meta_path.display()
            )
        });
    }
    let current_ver = env!("CARGO_PKG_VERSION").to_string();
    let vdir = root.join(&current_ver);
    std::fs::create_dir_all(&vdir)?;
    let meta = PersistedOtaMeta {
        active_version: current_ver,
        previous_version: None,
        pending_health_confirm: false,
        last_updated_at: Some(Utc::now().to_rfc3339()),
        last_event: "Initialized baseline version slot".into(),
    };
    save_meta(root, &meta)?;
    Ok(meta)
}

pub fn get_ota_state(data_dir: &Path, watchdog_seconds: u64) -> Result<OtaState> {
    let root = resolve_ota_root(data_dir);
    let meta = load_or_init_meta(&root)?;
    let mut installed = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if !name.starts_with('.') {
                        installed.push(name.to_string());
                    }
                }
            }
        }
    }
    installed.sort();
    Ok(OtaState {
        active_version: meta.active_version,
        previous_version: meta.previous_version,
        installed_versions: installed,
        ota_root: root.display().to_string(),
        watchdog_seconds,
        pending_health_confirm: meta.pending_health_confirm,
        last_updated_at: meta.last_updated_at,
        last_event: meta.last_event,
    })
}

/// Fetches the OTA artifact strictly enforcing `https://` (or
/// `file://` ONLY when `opts.allow_offline_file` is explicitly
/// enabled), streaming it to `dest` while hashing — Phase 1.2
/// (audit 2.3): a 256 MiB artifact is never buffered in RAM.
/// Returns (bytes_written, sha256_hex). On any error the partial
/// file is removed.
async fn fetch_artifact_to_file(
    url: &str,
    opts: &OtaApplyOptions,
    dest: &Path,
) -> Result<(u64, String)> {
    use tokio::io::AsyncWriteExt as _;
    let result = async {
        let mut out = tokio::fs::File::create(dest).await?;
        let mut hasher = Sha256::new();
        let mut written: u64 = 0;
        let emit = |hasher: &mut Sha256, written: &mut u64, chunk: &[u8]| -> Result<()> {
            if *written + chunk.len() as u64 > opts.max_download_bytes as u64 {
                anyhow::bail!(
                    "OTA download exceeded maximum size limit of {} bytes",
                    opts.max_download_bytes
                );
            }
            hasher.update(chunk);
            *written += chunk.len() as u64;
            Ok(())
        };

        if let Some(local_path) = url.strip_prefix("file://") {
            if !opts.allow_offline_file {
                anyhow::bail!(
                    "Offline file:// OTA artifacts are disabled by default; enable explicit offline mode to allow them"
                );
            }
            let meta = tokio::fs::metadata(local_path).await.with_context(|| {
                format!("Failed inspecting local OTA artifact `{local_path}`")
            })?;
            if meta.len() as usize > opts.max_download_bytes {
                anyhow::bail!(
                    "OTA artifact exceeds maximum size limit ({} > {} bytes)",
                    meta.len(),
                    opts.max_download_bytes
                );
            }
            let mut f = tokio::fs::File::open(local_path).await.with_context(|| {
                format!("Failed opening local OTA artifact `{local_path}`")
            })?;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = tokio::io::AsyncReadExt::read(&mut f, &mut buf).await?;
                if n == 0 {
                    break;
                }
                emit(&mut hasher, &mut written, &buf[..n])?;
                out.write_all(&buf[..n]).await?;
            }
        } else {
            if !url.starts_with("https://") {
                anyhow::bail!(
                    "OTA artifact_url must use https:// (plaintext http:// is rejected)"
                );
            }
            // Phase 1.2: shared client; 120 s applied per request.
            let client = opensolar_core::shared_http_client();
            let resp = client
                .get(url)
                .timeout(Duration::from_secs(120))
                .send()
                .await
                .with_context(|| format!("Failed downloading OTA artifact from {url}"))?;
            if !resp.status().is_success() {
                anyhow::bail!("OTA download failed with HTTP {}", resp.status());
            }
            if let Some(cl) = resp.content_length() {
                if cl as usize > opts.max_download_bytes {
                    anyhow::bail!(
                        "OTA download Content-Length ({cl} bytes) exceeds maximum limit ({} bytes)",
                        opts.max_download_bytes
                    );
                }
            }
            let mut stream = resp.bytes_stream();
            while let Some(chunk_res) = stream.next().await {
                let chunk = chunk_res.context("OTA download stream error")?;
                emit(&mut hasher, &mut written, &chunk)?;
                out.write_all(&chunk).await?;
            }
        }
        out.flush().await?;
        out.sync_all().await?;
        Ok::<(u64, String), anyhow::Error>((written, hex_encode(&hasher.finalize())))
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(dest).await;
    }
    result
}

/// Safely extracts a `.tar.gz` OTA bundle in pure Rust, defending against tar-slip,
/// absolute paths, symlinks/hardlinks, special device files, entry floods, and gzip bombs.
pub fn extract_tar_gz_safely(
    archive_bytes: &[u8],
    dest_dir: &Path,
    max_extract_bytes: usize,
    max_entries: usize,
) -> Result<usize> {
    extract_tar_gz_safely_reader(
        Cursor::new(archive_bytes),
        dest_dir,
        max_extract_bytes,
        max_entries,
    )
}

/// Phase 1.2 (audit 2.3): streaming extraction from any reader
/// (the staged artifact file) — entries are copied to disk in
/// chunks, never buffered whole. Same tar-slip/symlink/bomb guards.
pub fn extract_tar_gz_safely_reader<R: Read>(
    reader: R,
    dest_dir: &Path,
    max_extract_bytes: usize,
    max_entries: usize,
) -> Result<usize> {
    std::fs::create_dir_all(dest_dir)?;
    let gz = GzDecoder::new(reader);
    let mut archive = Archive::new(gz);

    let mut entry_count: usize = 0;
    let mut total_bytes: usize = 0;

    for entry_res in archive
        .entries()
        .context("Failed reading tar archive entries")?
    {
        entry_count += 1;
        if entry_count > max_entries {
            anyhow::bail!("OTA archive exceeds maximum entry count ({max_entries})");
        }

        let mut entry = entry_res.context("Corrupt tar entry in OTA archive")?;
        let entry_type = entry.header().entry_type();
        match entry_type {
            EntryType::Regular | EntryType::Directory => {}
            other => {
                anyhow::bail!(
                    "Refusing unsafe tar entry type {:?} (symlinks, hardlinks, and device nodes are forbidden)",
                    other
                );
            }
        }

        let raw_path = entry
            .path()
            .context("Invalid path in OTA tar archive")?
            .into_owned();
        let mut clean_rel = PathBuf::new();
        for comp in raw_path.components() {
            match comp {
                Component::Normal(part) => clean_rel.push(part),
                Component::CurDir => {}
                Component::RootDir | Component::Prefix(_) => {
                    anyhow::bail!(
                        "Refusing absolute path in OTA archive: {}",
                        raw_path.display()
                    );
                }
                Component::ParentDir => {
                    anyhow::bail!(
                        "Refusing path traversal (`..`) in OTA archive: {}",
                        raw_path.display()
                    );
                }
            }
        }
        if clean_rel.as_os_str().is_empty() {
            if entry_type == EntryType::Directory {
                continue;
            }
            anyhow::bail!("Refusing empty file path in OTA archive");
        }

        let target_path = dest_dir.join(&clean_rel);
        if !target_path.starts_with(dest_dir) {
            anyhow::bail!(
                "Resolved OTA entry escaped destination directory: {}",
                raw_path.display()
            );
        }

        if entry_type == EntryType::Directory {
            std::fs::create_dir_all(&target_path)?;
            continue;
        }

        if let Some(parent) = target_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let remaining = max_extract_bytes.saturating_sub(total_bytes);
        let mut out = std::fs::File::create(&target_path)?;
        let copied =
            std::io::copy(&mut entry.by_ref().take((remaining + 1) as u64), &mut out)? as usize;
        if copied > remaining {
            drop(out);
            let _ = std::fs::remove_file(&target_path);
            anyhow::bail!(
                "OTA archive extracted size exceeded maximum limit ({max_extract_bytes} bytes)"
            );
        }
        out.flush()?;
        total_bytes += copied;

        #[cfg(unix)]
        if let Ok(mode) = entry.header().mode() {
            use std::os::unix::fs::PermissionsExt;
            // Strip setuid/setgid/sticky bits from extracted files
            let safe_mode = mode & 0o755;
            if safe_mode != 0 {
                let _ = std::fs::set_permissions(
                    &target_path,
                    std::fs::Permissions::from_mode(safe_mode),
                );
            }
        }
    }

    Ok(total_bytes)
}

/// Full signed OTA install flow with default strict options (`https://` only, 256 MiB cap).
pub async fn apply_signed_ota_update(
    data_dir: &Path,
    manifest: &OtaReleaseManifest,
    public_key_encoded: Option<&str>,
) -> Result<OtaActionResult> {
    apply_signed_ota_update_with_options(
        data_dir,
        manifest,
        public_key_encoded,
        &OtaApplyOptions::default(),
    )
    .await
}

/// Full signed OTA install flow with explicit options:
/// 1. Parse `manifest.version` strictly as SemVer
/// 2. Verify ML-DSA-87 signature ONLY against configured public key (fail closed if unset)
/// 3. Download artifact (`https://` only unless `allow_offline_file` is enabled) with byte cap
/// 4. Verify exact SHA-256 digest against `manifest.sha256_hex`
/// 5. Stage safely into temporary dir (Rust tar extraction with tar-slip/symlink/size guards)
/// 6. Atomically promote slot and swap `versions/current` symlink with `pending_health_confirm`
pub async fn apply_signed_ota_update_with_options(
    data_dir: &Path,
    manifest: &OtaReleaseManifest,
    public_key_encoded: Option<&str>,
    opts: &OtaApplyOptions,
) -> Result<OtaActionResult> {
    let parsed_ver = Version::parse(manifest.version.trim()).with_context(|| {
        format!(
            "Invalid SemVer version '{}' in OTA manifest",
            manifest.version
        )
    })?;
    let ver_str = parsed_ver.to_string();

    let pk = public_key_encoded
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            anyhow!(
                "OTA signing public key is not configured; configure appliance.ota_mldsa87_public_key_hex before applying OTA updates"
            )
        })?;
    if manifest.channel.trim() != "stable" {
        anyhow::bail!("OTA channel '{}' refused (stable only)", manifest.channel);
    }
    if !manifest.arch.trim().is_empty() && manifest.arch.trim() != std::env::consts::ARCH {
        anyhow::bail!(
            "OTA arch '{}' does not match {}",
            manifest.arch,
            std::env::consts::ARCH
        );
    }
    verify_ota_manifest_signature(manifest, pk)?;
    {
        let root0 = resolve_ota_root(data_dir);
        let meta0 = load_or_init_meta(&root0)?;
        if let Ok(active) = Version::parse(meta0.active_version.trim()) {
            if parsed_ver <= active {
                anyhow::bail!(
                    "OTA downgrade/replay refused: {} <= active {}",
                    parsed_ver,
                    active
                );
            }
        }
    }

    let root = resolve_ota_root(data_dir);
    let mut meta = load_or_init_meta(&root)?;

    let staging_dir = root.join(format!(
        ".staging-{ver_str}-{}",
        Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&staging_dir);
    std::fs::create_dir_all(&staging_dir)?;

    // Phase 1.2 (audit 2.3): stream the artifact to a staging file
    // while hashing; strictly verify SHA-256 before installing.
    // Extraction runs on the blocking pool (tar/gzip + fsyncs).
    let artifact_part = staging_dir.join(".artifact.part");
    let (artifact_len, actual_sha) =
        match fetch_artifact_to_file(&manifest.artifact_url, opts, &artifact_part).await {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&staging_dir);
                return Err(e);
            }
        };
    let expected_sha = manifest.sha256_hex.trim().to_lowercase();
    if actual_sha != expected_sha {
        let _ = std::fs::remove_dir_all(&staging_dir);
        anyhow::bail!(
            "OTA artifact SHA-256 mismatch (expected {expected_sha}, got {actual_sha}) — refusing install"
        );
    }

    let install_res: Result<()> = {
        let staging_dir = staging_dir.clone();
        let artifact_part = artifact_part.clone();
        let manifest = manifest.clone();
        let opts = opts.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            if manifest.artifact_url.ends_with(".tar.gz") || manifest.artifact_url.ends_with(".tgz")
            {
                let f = std::fs::File::open(&artifact_part)?;
                extract_tar_gz_safely_reader(
                    f,
                    &staging_dir,
                    opts.max_extract_bytes,
                    opts.max_entries,
                )?;
                // Persist the verified archive alongside extracted
                // files so rollback can verify both the signed
                // SHA-256 digest and every extracted file on disk.
                std::fs::rename(&artifact_part, staging_dir.join("artifact.tar.gz"))?;
            } else {
                let bin_path = staging_dir.join("opensolarpi");
                std::fs::rename(&artifact_part, &bin_path)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ =
                        std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o755));
                }
            }
            opensolar_core::atomic_write_file(
                &staging_dir.join("manifest.json"),
                serde_json::to_string_pretty(&manifest)?.as_bytes(),
                false,
            )?;
            Ok(())
        })
        .await
        .unwrap_or_else(|e| Err(anyhow!("OTA install task failed: {e}")))
    };

    if let Err(e) = install_res {
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(e);
    }

    let target_dir = root.join(&ver_str);
    if target_dir.exists() {
        anyhow::bail!(
            "OTA slot {} already exists — refusing to delete/replace",
            ver_str
        );
    }
    std::fs::rename(&staging_dir, &target_dir)?;

    // Atomic symlink swap (`current.tmp-<pid>-<nanos>` -> rename over
    // `current`). The tmp name is unique per call (F3): the old fixed
    // `current.tmp` let a concurrent apply/rollback — e.g. via oscli,
    // outside the daemon's mutex — delete the other's link mid-swap.
    #[cfg(unix)]
    {
        let tmp_link = root.join(format!(
            "current.tmp-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let cur_link = root.join("current");
        let _ = std::fs::remove_file(&tmp_link);
        std::os::unix::fs::symlink(&target_dir, &tmp_link)?;
        std::fs::rename(&tmp_link, &cur_link)?;
    }

    if meta.active_version != ver_str {
        meta.previous_version = Some(meta.active_version.clone());
        meta.active_version = ver_str.clone();
    }
    meta.pending_health_confirm = true;
    meta.last_updated_at = Some(Utc::now().to_rfc3339());
    meta.last_event = format!(
        "Verified ML-DSA-87 + SHA-256 ({} bytes) and installed {} (pending boot health confirm)",
        artifact_len, ver_str
    );
    save_meta(&root, &meta)?;

    Ok(OtaActionResult {
        ok: true,
        active_version: meta.active_version,
        previous_version: meta.previous_version,
        verified_signature: true,
        verified_sha256: true,
        installed_bytes: artifact_len as usize,
        message: format!(
            "Downloaded, verified ML-DSA-87 + SHA-256 ({} bytes), and installed release {} into {}. Restart service to boot new version.",
            artifact_len,
            ver_str,
            target_dir.display()
        ),
    })
}

/// Verifies on-disk slot payload integrity against the signed manifest's `sha256_hex`.
fn verify_slot_artifacts(slot_dir: &Path, manifest: &OtaReleaseManifest) -> Result<()> {
    let expected_sha = manifest.sha256_hex.trim().to_lowercase();
    if manifest.artifact_url.ends_with(".tar.gz") || manifest.artifact_url.ends_with(".tgz") {
        let archive_path = slot_dir.join("artifact.tar.gz");
        // Phase 1.2: stream-hash the archive; never read it whole.
        let actual_sha = sha256_file_hex(&archive_path).with_context(|| {
            format!(
                "Rollback slot {} is missing verified artifact.tar.gz — refusing rollback",
                slot_dir.display()
            )
        })?;
        if actual_sha != expected_sha {
            anyhow::bail!(
                "Rollback slot artifact.tar.gz SHA-256 mismatch (expected {expected_sha}, got {actual_sha})"
            );
        }
        // Re-verify every extracted regular file on disk against the signed archive contents.
        let gz = GzDecoder::new(std::fs::File::open(&archive_path)?);
        let mut archive = Archive::new(gz);
        for entry_res in archive
            .entries()
            .context("Failed reading rollback archive entries")?
        {
            let mut entry = entry_res.context("Corrupt tar entry in rollback archive")?;
            if entry.header().entry_type() != EntryType::Regular {
                continue;
            }
            let raw_path = entry
                .path()
                .context("Invalid path in rollback archive")?
                .into_owned();
            let mut clean_rel = PathBuf::new();
            for comp in raw_path.components() {
                match comp {
                    Component::Normal(part) => clean_rel.push(part),
                    Component::CurDir => {}
                    Component::RootDir | Component::Prefix(_) | Component::ParentDir => {
                        anyhow::bail!(
                            "Refusing unsafe path '{}' in rollback archive",
                            raw_path.display()
                        );
                    }
                }
            }
            // Stream-hash both sides (Phase 1.2).
            let mut entry_hasher = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = entry.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                entry_hasher.update(&buf[..n]);
            }
            let disk_path = slot_dir.join(&clean_rel);
            let disk_sha = sha256_file_hex(&disk_path).with_context(|| {
                format!(
                    "Rollback slot missing extracted file '{}'",
                    disk_path.display()
                )
            })?;
            if disk_sha != hex_encode(&entry_hasher.finalize()) {
                anyhow::bail!(
                    "Rollback slot file '{}' failed integrity check against signed archive",
                    clean_rel.display()
                );
            }
        }
        Ok(())
    } else {
        let bin_path = slot_dir.join("opensolarpi");
        let actual_sha = sha256_file_hex(&bin_path).with_context(|| {
            format!(
                "Rollback slot {} is missing opensolarpi binary — refusing rollback",
                slot_dir.display()
            )
        })?;
        if actual_sha != expected_sha {
            anyhow::bail!(
                "Rollback slot binary SHA-256 mismatch (expected {expected_sha}, got {actual_sha})"
            );
        }
        Ok(())
    }
}

/// Called by the daemon after binding & passing startup checks to confirm an OTA boot succeeded.
pub fn confirm_ota_boot_health(data_dir: &Path) -> Result<()> {
    let root = resolve_ota_root(data_dir);
    let meta_path = root.join("ota-state.json");
    if !meta_path.exists() {
        return Ok(());
    }
    let raw = std::fs::read_to_string(&meta_path)?;
    let mut meta: PersistedOtaMeta = serde_json::from_str(&raw)?;
    if meta.pending_health_confirm {
        meta.pending_health_confirm = false;
        meta.last_updated_at = Some(Utc::now().to_rfc3339());
        meta.last_event = format!("Health watchdog confirmed boot of {}", meta.active_version);
        save_meta(&root, &meta)?;
    }
    Ok(())
}

/// Enforces the OTA boot watchdog: if an upgrade slot is still `pending_health_confirm` past
/// `watchdog_seconds` without confirmation, automatically rolls back to the verified previous slot.
pub fn enforce_ota_boot_watchdog(
    data_dir: &Path,
    watchdog_seconds: u64,
    public_key_encoded: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Option<OtaActionResult>> {
    let root = resolve_ota_root(data_dir);
    let meta_path = root.join("ota-state.json");
    if !meta_path.exists() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&meta_path)?;
    let meta: PersistedOtaMeta = serde_json::from_str(&raw)?;
    if !meta.pending_health_confirm {
        return Ok(None);
    }
    if meta.last_updated_at.is_none() {
        let rolled = rollback_ota_version(data_dir, public_key_encoded)?;
        return Ok(Some(rolled));
    }
    if let Some(ts_str) = &meta.last_updated_at {
        if let Ok(updated) = DateTime::parse_from_rfc3339(ts_str) {
            let elapsed = (now - updated.with_timezone(&Utc)).num_seconds().max(0) as u64;
            if elapsed >= watchdog_seconds {
                let rolled = rollback_ota_version(data_dir, public_key_encoded)?;
                return Ok(Some(rolled));
            }
        }
    }
    Ok(None)
}

/// 1-click UI / watchdog rollback to the previous versioned release slot.
/// Verifies the previous slot's ML-DSA-87 manifest signature against the configured signing key
/// AND verifies the on-disk slot payload SHA-256 before swapping the `current` symlink.
pub fn rollback_ota_version(
    data_dir: &Path,
    public_key_encoded: Option<&str>,
) -> Result<OtaActionResult> {
    let pk = public_key_encoded
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            anyhow!("OTA signing public key is not configured — cannot verify rollback target")
        })?;

    let root = resolve_ota_root(data_dir);
    let mut meta = load_or_init_meta(&root)?;
    let prev = meta
        .previous_version
        .clone()
        .ok_or_else(|| anyhow!("No previous OTA version available to restore"))?;

    let parsed_prev = Version::parse(prev.trim())
        .with_context(|| format!("Previous OTA version '{prev}' is not valid SemVer"))?;
    let prev_clean = parsed_prev.to_string();

    let prev_dir = root.join(&prev_clean);
    if !prev_dir.exists() {
        anyhow::bail!(
            "Previous version directory {} not found",
            prev_dir.display()
        );
    }

    // Verify previous slot's signed manifest AND on-disk artifact hash before rolling back
    let prev_manifest_path = prev_dir.join("manifest.json");
    let manifest_raw = std::fs::read_to_string(&prev_manifest_path).with_context(|| {
        format!(
            "Previous OTA slot `{prev_clean}` is missing signed manifest.json — refusing unverified rollback"
        )
    })?;
    let prev_manifest: OtaReleaseManifest = serde_json::from_str(&manifest_raw)
        .context("Previous OTA slot manifest.json is malformed")?;
    if prev_manifest.version.trim() != prev_clean {
        anyhow::bail!(
            "Previous slot manifest version '{}' does not match slot '{}'",
            prev_manifest.version,
            prev_clean
        );
    }
    verify_ota_manifest_signature(&prev_manifest, pk)?;
    verify_slot_artifacts(&prev_dir, &prev_manifest)?;

    // Unique tmp link per call (F3) — same reason as in apply: the old
    // fixed `current.tmp` could be deleted mid-swap by a concurrent
    // apply/rollback from another process.
    #[cfg(unix)]
    {
        let tmp_link = root.join(format!(
            "current.tmp-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let cur_link = root.join("current");
        let _ = std::fs::remove_file(&tmp_link);
        std::os::unix::fs::symlink(&prev_dir, &tmp_link)?;
        std::fs::rename(&tmp_link, &cur_link)?;
    }

    let rolled_back_from = meta.active_version.clone();
    meta.active_version = prev_clean.clone();
    meta.previous_version = Some(rolled_back_from.clone());
    meta.pending_health_confirm = false;
    meta.last_updated_at = Some(Utc::now().to_rfc3339());
    meta.last_event = format!("Verified & rolled back from {rolled_back_from} to {prev_clean}");
    save_meta(&root, &meta)?;

    Ok(OtaActionResult {
        ok: true,
        active_version: meta.active_version,
        previous_version: meta.previous_version,
        verified_signature: true,
        verified_sha256: true,
        installed_bytes: 0,
        message: format!(
            "Verified ML-DSA-87 signature and SHA-256 digest and restored previous version {prev_clean} (rolled back from {rolled_back_from})."
        ),
    })
}

/// Result of a "check for updates" against the configured manifest URL:
/// the signed manifest for the newest release, whether it is newer than
/// the running version, and whether its ML-DSA-87 signature verified.
/// The check never installs anything — apply is a separate, explicit
/// POST to `/api/v1/sys/ota/apply` with this manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtaCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub channel: String,
    pub released_at: String,
    pub release_notes: String,
    /// True only when the manifest signature verified against the
    /// configured appliance key. False when no key is configured (the
    /// check still reports the version, but apply will fail closed
    /// until a key is set) — never true on a failed verification.
    pub signature_verified: bool,
    pub key_configured: bool,
    pub manifest: OtaReleaseManifest,
}

/// Maximum manifest JSON size for a check (1 MiB — a manifest is a few
/// hundred bytes; anything larger is not a manifest).
pub const MAX_OTA_MANIFEST_BYTES: usize = 1024 * 1024;

/// Fetches the signed release manifest JSON from `url` (https only,
/// 30 s timeout, 1 MiB cap). Redirects are followed (the default
/// manifest URL is a GitHub `releases/latest/download` link).
pub async fn fetch_ota_manifest(url: &str) -> Result<OtaReleaseManifest> {
    if !url.starts_with("https://") {
        anyhow::bail!("OTA manifest URL must use https:// (plaintext http:// is rejected)");
    }
    let client = opensolar_core::shared_http_client();
    let resp = client
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .with_context(|| format!("Failed fetching OTA manifest from {url}"))?;
    if !resp.status().is_success() {
        anyhow::bail!("OTA manifest fetch failed with HTTP {}", resp.status());
    }
    if let Some(cl) = resp.content_length() {
        if cl as usize > MAX_OTA_MANIFEST_BYTES {
            anyhow::bail!(
                "OTA manifest Content-Length ({cl} bytes) exceeds maximum limit ({} bytes)",
                MAX_OTA_MANIFEST_BYTES
            );
        }
    }
    // Phase 1.2: stream with the cap enforced per chunk — never
    // buffer an unbounded body before checking its size.
    let mut bytes = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.context("OTA manifest stream error")?;
        if bytes.len() + chunk.len() > MAX_OTA_MANIFEST_BYTES {
            anyhow::bail!(
                "OTA manifest exceeded maximum size limit of {} bytes",
                MAX_OTA_MANIFEST_BYTES
            );
        }
        bytes.extend_from_slice(&chunk);
    }
    let manifest: OtaReleaseManifest =
        serde_json::from_slice(&bytes).context("OTA manifest is not valid JSON")?;
    Ok(manifest)
}

/// Checks the configured manifest URL for a newer signed release.
/// Fails closed on a bad signature when a key IS configured (a
/// tampered manifest must never be offered as an update); with no key
/// configured the version is still reported with
/// `signature_verified: false` so the UI can say plainly that apply
/// will fail until a key is set. Never downloads the artifact.
pub async fn check_ota_update(
    data_dir: &Path,
    manifest_url: &str,
    public_key_encoded: Option<&str>,
    watchdog_seconds: u64,
) -> Result<OtaCheckResult> {
    if manifest_url.trim().is_empty() {
        anyhow::bail!("No OTA manifest URL is configured");
    }
    let current_version = get_ota_state(data_dir, watchdog_seconds)?.active_version;
    let manifest = fetch_ota_manifest(manifest_url).await?;
    let key_configured = public_key_encoded
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let signature_verified = if key_configured {
        // Fail closed: a configured key that does NOT verify means the
        // manifest is not trustworthy — do not report it as an update.
        verify_ota_manifest_signature(&manifest, public_key_encoded.unwrap())?;
        true
    } else {
        false
    };
    let latest = Version::parse(manifest.version.trim()).with_context(|| {
        format!(
            "Invalid SemVer version '{}' in OTA manifest",
            manifest.version
        )
    })?;
    let current = Version::parse(current_version.trim()).unwrap_or_else(|_| Version::new(0, 0, 0));
    Ok(OtaCheckResult {
        current_version,
        latest_version: latest.to_string(),
        update_available: latest > current,
        channel: manifest.channel.clone(),
        released_at: manifest.released_at.clone(),
        release_notes: manifest.release_notes.clone(),
        signature_verified,
        key_configured,
        manifest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    /// Builds a minimal POSIX ustar `.tar.gz` archive containing a single raw entry
    /// (allowing arbitrary unsafe paths such as `../escape.txt`, `/tmp/abs`, or symlinks).
    fn craft_raw_tar_gz(entry_name: &str, typeflag: u8, payload: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 512];
        let name_bytes = entry_name.as_bytes();
        header[..name_bytes.len().min(100)]
            .copy_from_slice(&name_bytes[..name_bytes.len().min(100)]);
        header[100..108].copy_from_slice(b"0000755\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        let size_oct = format!("{:011o}\0", payload.len());
        header[124..136].copy_from_slice(size_oct.as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        // Checksum field filled with spaces during checksum calculation
        header[148..156].copy_from_slice(b"        ");
        header[156] = typeflag;
        if typeflag == b'2' {
            // Symlink target
            header[157..167].copy_from_slice(b"/etc/hosts");
        }
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");

        let csum: u32 = header.iter().map(|&b| b as u32).sum();
        let csum_str = format!("{csum:06o}\0 ");
        header[148..156].copy_from_slice(csum_str.as_bytes());

        let mut tar_raw = Vec::new();
        tar_raw.extend_from_slice(&header);
        tar_raw.extend_from_slice(payload);
        let rem = payload.len() % 512;
        if rem != 0 {
            tar_raw.resize(tar_raw.len() + (512 - rem), 0);
        }
        // Two 512-byte EOF blocks
        tar_raw.resize(tar_raw.len() + 1024, 0);

        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&tar_raw).unwrap();
        enc.finish().unwrap()
    }

    #[tokio::test]
    async fn mldsa87_signed_ota_downloads_verifies_sha256_installs_binary_and_rolls_back() {
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_ota_test_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let signing_key = OtaSigningKey::generate();
        let pub_hex = mldsa87_public_key_hex(&signing_key);
        let offline_opts = OtaApplyOptions {
            allow_offline_file: true,
            ..Default::default()
        };

        // Install v0.4.0 first so rollback has a signed previous slot
        let payload_v1 = b"#!/bin/sh\necho opensolarpi-0.4.0\n";
        let f_v1 = tmp.join("opensolarpi-0.4.0-arm64");
        std::fs::write(&f_v1, payload_v1).unwrap();
        let mut m1 = OtaReleaseManifest {
            version: "0.4.0".into(),
            channel: "stable".into(),
            artifact_url: format!("file://{}", f_v1.display()),
            sha256_hex: sha256_hex(payload_v1),
            released_at: Utc::now().to_rfc3339(),
            release_notes: "v0.4.0".into(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        sign_ota_manifest(&mut m1, &signing_key);

        let r1 = apply_signed_ota_update_with_options(&tmp, &m1, Some(&pub_hex), &offline_opts)
            .await
            .unwrap();
        assert!(r1.ok);
        assert_eq!(r1.active_version, "0.4.0");
        confirm_ota_boot_health(&tmp).unwrap();

        // Install v0.5.0 on top
        let payload_v2 = b"#!/bin/sh\necho opensolarpi-0.5.0\n";
        let f_v2 = tmp.join("opensolarpi-0.5.0-arm64");
        std::fs::write(&f_v2, payload_v2).unwrap();
        let mut m2 = OtaReleaseManifest {
            version: "0.5.0".into(),
            channel: "stable".into(),
            artifact_url: format!("file://{}", f_v2.display()),
            sha256_hex: sha256_hex(payload_v2),
            released_at: Utc::now().to_rfc3339(),
            release_notes: "v0.5.0".into(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        sign_ota_manifest(&mut m2, &signing_key);

        let r2 = apply_signed_ota_update_with_options(&tmp, &m2, Some(&pub_hex), &offline_opts)
            .await
            .unwrap();
        assert_eq!(r2.active_version, "0.5.0");
        assert_eq!(r2.previous_version.as_deref(), Some("0.4.0"));

        // Rollback without signing key must fail closed
        assert!(rollback_ota_version(&tmp, None).is_err());

        // Rollback with wrong key must fail
        let wrong_key = OtaSigningKey::generate();
        let wrong_hex = mldsa87_public_key_hex(&wrong_key);
        assert!(rollback_ota_version(&tmp, Some(&wrong_hex)).is_err());

        // Boot watchdog rollback after timeout restores verified v0.4.0
        let rolled = enforce_ota_boot_watchdog(
            &tmp,
            60,
            Some(&pub_hex),
            Utc::now() + chrono::Duration::seconds(120),
        )
        .unwrap()
        .expect("Watchdog should have triggered rollback");
        assert_eq!(rolled.active_version, "0.4.0");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn ota_rejects_tar_slip_absolute_path_and_symlink_entries() {
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_ota_tarslip_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let signing_key = OtaSigningKey::generate();
        let pub_hex = mldsa87_public_key_hex(&signing_key);
        let opts = OtaApplyOptions {
            allow_offline_file: true,
            ..Default::default()
        };

        let cases = [
            ("traversal.tar.gz", "../escape.txt", b'0'),
            ("absolute.tar.gz", "/tmp/evil_abs.txt", b'0'),
            ("symlink.tar.gz", "link_out", b'2'),
        ];

        for (idx, (fname, entry_name, typeflag)) in cases.iter().enumerate() {
            let gz = craft_raw_tar_gz(entry_name, *typeflag, b"evil");
            let archive_path = tmp.join(fname);
            std::fs::write(&archive_path, &gz).unwrap();

            let mut manifest = OtaReleaseManifest {
                version: format!("1.0.{idx}"),
                channel: "stable".into(),
                artifact_url: format!("file://{}", archive_path.display()),
                sha256_hex: sha256_hex(&gz),
                released_at: Utc::now().to_rfc3339(),
                release_notes: String::new(),
                signature_b64: String::new(),
                arch: String::new(),
            };
            sign_ota_manifest(&mut manifest, &signing_key);

            let res =
                apply_signed_ota_update_with_options(&tmp, &manifest, Some(&pub_hex), &opts).await;
            assert!(
                res.is_err(),
                "Expected tar-slip / unsafe archive `{entry_name}` to be rejected"
            );
        }

        // Verify valid clean tar.gz succeeds
        let clean_gz = craft_raw_tar_gz("bin/opensolarpi", b'0', b"clean-binary");
        let clean_path = tmp.join("clean.tar.gz");
        std::fs::write(&clean_path, &clean_gz).unwrap();
        let mut clean_m = OtaReleaseManifest {
            version: "1.1.0".into(),
            channel: "stable".into(),
            artifact_url: format!("file://{}", clean_path.display()),
            sha256_hex: sha256_hex(&clean_gz),
            released_at: Utc::now().to_rfc3339(),
            release_notes: String::new(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        sign_ota_manifest(&mut clean_m, &signing_key);
        let ok = apply_signed_ota_update_with_options(&tmp, &clean_m, Some(&pub_hex), &opts)
            .await
            .unwrap();
        assert_eq!(ok.active_version, "1.1.0");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn ota_rejects_oversized_download_non_https_and_invalid_semver() {
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_ota_limits_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let signing_key = OtaSigningKey::generate();
        let pub_hex = mldsa87_public_key_hex(&signing_key);

        // 1. Oversized download rejected
        let big = vec![0x42u8; 2048];
        let big_file = tmp.join("big.bin");
        std::fs::write(&big_file, &big).unwrap();
        let mut big_m = OtaReleaseManifest {
            version: "2.0.0".into(),
            channel: "stable".into(),
            artifact_url: format!("file://{}", big_file.display()),
            sha256_hex: sha256_hex(&big),
            released_at: Utc::now().to_rfc3339(),
            release_notes: String::new(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        sign_ota_manifest(&mut big_m, &signing_key);

        let small_cap_opts = OtaApplyOptions {
            allow_offline_file: true,
            max_download_bytes: 1024,
            ..Default::default()
        };
        assert!(
            apply_signed_ota_update_with_options(&tmp, &big_m, Some(&pub_hex), &small_cap_opts)
                .await
                .is_err(),
            "Oversized OTA artifact must be rejected"
        );

        // 2. file:// rejected when allow_offline_file is false (default)
        assert!(
            apply_signed_ota_update(&tmp, &big_m, Some(&pub_hex))
                .await
                .is_err(),
            "file:// must be rejected unless explicit offline flag is set"
        );

        // 3. Plaintext http:// rejected
        let mut http_m = big_m.clone();
        http_m.artifact_url = "http://releases.example.com/opensolarpi".into();
        sign_ota_manifest(&mut http_m, &signing_key);
        assert!(
            apply_signed_ota_update(&tmp, &http_m, Some(&pub_hex))
                .await
                .is_err(),
            "Plaintext http:// OTA URL must be rejected"
        );

        // 4. Invalid semver rejected
        let mut bad_ver = big_m.clone();
        bad_ver.version = "not-a-semver".into();
        sign_ota_manifest(&mut bad_ver, &signing_key);
        assert!(
            apply_signed_ota_update_with_options(&tmp, &bad_ver, Some(&pub_hex), &small_cap_opts)
                .await
                .is_err(),
            "Non-semver version string must be rejected"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn ota_rejects_corrupted_artifact_tampered_url_and_tampered_rollback_slot() {
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_ota_neg_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let signing_key = OtaSigningKey::generate();
        let pub_hex = mldsa87_public_key_hex(&signing_key);
        let opts = OtaApplyOptions {
            allow_offline_file: true,
            ..Default::default()
        };

        // 1. Corrupted artifact bytes -> SHA-256 verification must fail
        let good_payload = b"#!/bin/sh\necho v1\n";
        let corrupted_file = tmp.join("corrupted.bin");
        std::fs::write(&corrupted_file, b"#!/bin/sh\necho EVIL_TAMPERED\n").unwrap();
        let mut corrupt_m = OtaReleaseManifest {
            version: "3.0.0".into(),
            channel: "stable".into(),
            artifact_url: format!("file://{}", corrupted_file.display()),
            sha256_hex: sha256_hex(good_payload),
            released_at: Utc::now().to_rfc3339(),
            release_notes: String::new(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        sign_ota_manifest(&mut corrupt_m, &signing_key);
        let err_sha = apply_signed_ota_update_with_options(&tmp, &corrupt_m, Some(&pub_hex), &opts)
            .await
            .expect_err("Corrupted artifact must fail SHA-256 verification");
        assert!(
            err_sha.to_string().contains("SHA-256 mismatch"),
            "Unexpected error: {err_sha}"
        );

        // 2. Tampered artifact_url after signing -> ML-DSA-87 signature verification must fail
        let valid_file = tmp.join("valid-v1.bin");
        std::fs::write(&valid_file, good_payload).unwrap();
        let mut tampered_url_m = OtaReleaseManifest {
            version: "3.1.0".into(),
            channel: "stable".into(),
            artifact_url: format!("file://{}", valid_file.display()),
            sha256_hex: sha256_hex(good_payload),
            released_at: Utc::now().to_rfc3339(),
            release_notes: String::new(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        sign_ota_manifest(&mut tampered_url_m, &signing_key);
        tampered_url_m.artifact_url = format!("file://{}", corrupted_file.display());
        let err_sig =
            apply_signed_ota_update_with_options(&tmp, &tampered_url_m, Some(&pub_hex), &opts)
                .await
                .expect_err("Tampered artifact_url must fail ML-DSA-87 signature verification");
        assert!(
            err_sig.to_string().to_lowercase().contains("signature"),
            "Unexpected error: {err_sig}"
        );

        // 3. Install valid v3.1.0 (tar.gz) then v3.2.0 (binary), tamper with extracted file in v3.1.0 -> rollback must fail
        let gz_v1 = craft_raw_tar_gz("bin/opensolarpi", b'0', b"clean-v310");
        let gz_path = tmp.join("v310.tar.gz");
        std::fs::write(&gz_path, &gz_v1).unwrap();
        let mut m1 = OtaReleaseManifest {
            version: "3.1.0".into(),
            channel: "stable".into(),
            artifact_url: format!("file://{}", gz_path.display()),
            sha256_hex: sha256_hex(&gz_v1),
            released_at: Utc::now().to_rfc3339(),
            release_notes: String::new(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        sign_ota_manifest(&mut m1, &signing_key);
        apply_signed_ota_update_with_options(&tmp, &m1, Some(&pub_hex), &opts)
            .await
            .unwrap();
        confirm_ota_boot_health(&tmp).unwrap();

        let bin_v2 = b"#!/bin/sh\necho v320\n";
        let bin_v2_path = tmp.join("v320.bin");
        std::fs::write(&bin_v2_path, bin_v2).unwrap();
        let mut m2 = OtaReleaseManifest {
            version: "3.2.0".into(),
            channel: "stable".into(),
            artifact_url: format!("file://{}", bin_v2_path.display()),
            sha256_hex: sha256_hex(bin_v2),
            released_at: Utc::now().to_rfc3339(),
            release_notes: String::new(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        sign_ota_manifest(&mut m2, &signing_key);
        apply_signed_ota_update_with_options(&tmp, &m2, Some(&pub_hex), &opts)
            .await
            .unwrap();

        // Tamper with the extracted binary inside the previous slot (3.1.0)
        let prev_extracted = resolve_ota_root(&tmp).join("3.1.0/bin/opensolarpi");
        std::fs::write(&prev_extracted, b"backdoored-binary").unwrap();
        let rb_err = rollback_ota_version(&tmp, Some(&pub_hex))
            .expect_err("Rollback must fail when previous slot extracted binary is tampered");
        assert!(
            rb_err.to_string().contains("integrity check"),
            "Unexpected rollback error: {rb_err}"
        );

        // Restore extracted file -> rollback succeeds; then install v3.3.0 and tamper single-binary slot 3.2.0
        std::fs::write(&prev_extracted, b"clean-v310").unwrap();
        assert_eq!(
            rollback_ota_version(&tmp, Some(&pub_hex))
                .unwrap()
                .active_version,
            "3.1.0"
        );
        // Previous slot is now single-binary 3.2.0; tamper with its binary and verify rollback refuses
        let prev_bin = resolve_ota_root(&tmp).join("3.2.0/opensolarpi");
        std::fs::write(&prev_bin, b"corrupted-320").unwrap();
        let rb_bin_err = rollback_ota_version(&tmp, Some(&pub_hex))
            .expect_err("Rollback must fail when previous single-binary slot is tampered");
        assert!(
            rb_bin_err.to_string().contains("SHA-256 mismatch"),
            "Unexpected rollback binary error: {rb_bin_err}"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mldsa87_sizes_match_fips_204() {
        let (sk, pub_hex) = generate_mldsa87_keypair();
        assert_eq!(pub_hex.len(), MLDSA87_PUBLIC_KEY_HEX_CHARS);
        assert_eq!(
            sk.verifying_key().to_bytes().len(),
            MLDSA87_PUBLIC_KEY_BYTES
        );
        let sig = sk.sign(b"probe");
        assert_eq!(sig.to_bytes().len(), MLDSA87_SIGNATURE_BYTES);
    }

    #[test]
    fn mldsa87_verify_accepts_valid_and_rejects_tampered_unsigned_and_wrong_key() {
        let (sk, pub_hex) = generate_mldsa87_keypair();
        let mut m = OtaReleaseManifest {
            version: "9.9.9".into(),
            channel: "stable".into(),
            artifact_url: "https://releases.example.com/opensolarpi-9.9.9-arm64.tar.gz".into(),
            sha256_hex: "ab".repeat(32),
            released_at: Utc::now().to_rfc3339(),
            release_notes: String::new(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        // Unsigned manifest must be rejected
        assert!(verify_ota_manifest_signature(&m, &pub_hex).is_err());
        // Valid ML-DSA-87 signature accepted
        sign_ota_manifest(&mut m, &sk);
        assert!(verify_ota_manifest_signature(&m, &pub_hex).is_ok());
        // Tampered payload (version) must fail
        let mut tampered = m.clone();
        tampered.version = "9.9.8".into();
        assert!(verify_ota_manifest_signature(&tampered, &pub_hex).is_err());
        // Wrong key must fail
        let (_, other_hex) = generate_mldsa87_keypair();
        assert!(verify_ota_manifest_signature(&m, &other_hex).is_err());
        // Malformed keys must fail (old 64-char Ed25519 length is not a key anymore)
        assert!(verify_ota_manifest_signature(&m, "deadbeef").is_err());
        assert!(verify_ota_manifest_signature(&m, &"ab".repeat(32)).is_err());
    }

    #[test]
    fn mldsa87_detached_signature_round_trips_and_rejects_tampering() {
        let (sk, pub_hex) = generate_mldsa87_keypair();
        let bytes = b"fake-tarball-bytes";
        let sig = sign_bytes_detached(&sk, bytes);
        assert!(verify_bytes_detached(&pub_hex, bytes, &sig).is_ok());
        assert!(verify_bytes_detached(&pub_hex, b"tampered", &sig).is_err());
        let (_, other_hex) = generate_mldsa87_keypair();
        assert!(verify_bytes_detached(&other_hex, bytes, &sig).is_err());
    }

    #[tokio::test]
    async fn ota_apply_fails_closed_without_configured_mldsa87_key() {
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_ota_nokey_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let (sk, _) = generate_mldsa87_keypair();
        let payload = b"#!/bin/sh\necho v1\n";
        let f = tmp.join("v1.bin");
        std::fs::write(&f, payload).unwrap();
        let mut m = OtaReleaseManifest {
            version: "9.0.0".into(),
            channel: "stable".into(),
            artifact_url: format!("file://{}", f.display()),
            sha256_hex: sha256_hex(payload),
            released_at: Utc::now().to_rfc3339(),
            release_notes: String::new(),
            signature_b64: String::new(),
            arch: String::new(),
        };
        sign_ota_manifest(&mut m, &sk);
        let opts = OtaApplyOptions {
            allow_offline_file: true,
            ..Default::default()
        };
        // Unset key: fail closed even though the manifest is validly signed
        let err = apply_signed_ota_update_with_options(&tmp, &m, None, &opts)
            .await
            .expect_err("apply without a configured key must fail closed");
        assert!(err.to_string().contains("not configured"));
        // Empty key: same fail-closed path
        let err = apply_signed_ota_update_with_options(&tmp, &m, Some(""), &opts)
            .await
            .expect_err("apply with an empty key must fail closed");
        assert!(err.to_string().contains("not configured"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn ota_state_corrupt_or_truncated_refuses_and_atomic_save_leaves_no_temp() {
        // Phase 1.2: power-cut/torn ota-state.json must fail closed
        // (never silently reset), and atomic saves leave no temp.
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_ota_state_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let root = resolve_ota_root(&tmp);
        let meta = load_or_init_meta(&root).unwrap();
        save_meta(&root, &meta).unwrap();
        let leftovers: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "atomic save left temp files: {leftovers:?}"
        );

        // Truncated (torn write) state -> refuse.
        let state_path = root.join("ota-state.json");
        let raw = std::fs::read(&state_path).unwrap();
        std::fs::write(&state_path, &raw[..raw.len() / 2]).unwrap();
        let err = load_or_init_meta(&root).expect_err("truncated state must refuse");
        assert!(err.to_string().contains("Corrupt OTA state"), "{err}");

        // Garbage state -> refuse.
        std::fs::write(&state_path, b"not json at all").unwrap();
        assert!(load_or_init_meta(&root).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn ota_fetch_to_file_streams_hashes_and_caps() {
        // Phase 1.2: artifact fetch streams to disk with hash + cap;
        // oversized/truncated sources fail and remove the partial.
        let tmp = std::env::temp_dir().join(format!(
            "opensolar_ota_fetch_{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let payload = vec![0xABu8; 2 * 1024 * 1024];
        let src = tmp.join("artifact.bin");
        std::fs::write(&src, &payload).unwrap();
        let url = format!("file://{}", src.display());
        let dest = tmp.join("staged.part");
        let opts = OtaApplyOptions {
            allow_offline_file: true,
            ..Default::default()
        };
        let (len, sha) = fetch_artifact_to_file(&url, &opts, &dest).await.unwrap();
        assert_eq!(len, payload.len() as u64);
        assert_eq!(sha, sha256_hex(&payload));
        assert_eq!(std::fs::read(&dest).unwrap(), payload);

        // Cap below payload size -> error, partial removed.
        let capped = OtaApplyOptions {
            allow_offline_file: true,
            max_download_bytes: 1024,
            ..Default::default()
        };
        let dest2 = tmp.join("staged2.part");
        assert!(fetch_artifact_to_file(&url, &capped, &dest2).await.is_err());
        assert!(!dest2.exists(), "partial artifact must be removed");

        // Missing source (truncated/absent download) -> error.
        let missing = format!("file://{}", tmp.join("nope.bin").display());
        assert!(fetch_artifact_to_file(&missing, &opts, &dest2)
            .await
            .is_err());
        assert!(!dest2.exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

#[allow(unused_imports)]
use super::*;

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

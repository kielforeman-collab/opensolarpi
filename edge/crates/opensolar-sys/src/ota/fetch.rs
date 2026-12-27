#[allow(unused_imports)]
use super::*;

/// Fetches the OTA artifact strictly enforcing `https://` (or
/// `file://` ONLY when `opts.allow_offline_file` is explicitly
/// enabled), streaming it to `dest` while hashing — Phase 1.2
/// (audit 2.3): a 256 MiB artifact is never buffered in RAM.
/// Returns (bytes_written, sha256_hex). On any error the partial
/// file is removed.
pub(super) async fn fetch_artifact_to_file(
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

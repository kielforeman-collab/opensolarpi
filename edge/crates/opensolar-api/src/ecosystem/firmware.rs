#[allow(unused_imports)]
use super::*;

/// Largest panel firmware file served (P4 OTA slot is 8 MiB; margin
/// for the manifest and future slots, refuse anything absurd).
pub(super) const MAX_FIRMWARE_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Resolve a firmware file under `{data_dir}/firmware/{variant}/`.
/// `file` is a fixed literal from the route handler, never user input.
pub(super) fn firmware_file_path(
    data_dir: &std::path::Path,
    variant: &str,
    file: &str,
) -> Option<std::path::PathBuf> {
    if !FIRMWARE_VARIANTS.contains(&variant) {
        return None;
    }
    Some(data_dir.join("firmware").join(variant).join(file))
}
/// GET /api/v1/firmware/{variant}/manifest.json and .../firmware.bin
///
/// Serves the signed ESP32 panel firmware placed by the release
/// process under `{data_dir}/firmware/{variant}/` (see
/// firmware/esp32/OTA.md). Public on the LAN by design: panels hold
/// no credentials, the manifest carries no secrets, and the panel
/// verifies the RSA-3072 signature + SHA-256 before writing flash —
/// a tampered or substituted image is refused on-device. The daemon
/// itself never signs or modifies these files.
pub(super) async fn serve_firmware_file(
    state: &SharedState,
    variant: &str,
    file: &str,
    content_type: &str,
) -> Response {
    let Some(path) = firmware_file_path(&state.data_dir, variant, file) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "unknown firmware variant" })),
        )
            .into_response();
    };
    let meta = match tokio::fs::metadata(&path).await {
        Ok(m) if m.is_file() => m,
        _ => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({
                    "error": "no firmware published for variant",
                    "variant": variant,
                })),
            )
                .into_response();
        }
    };
    if meta.len() > MAX_FIRMWARE_FILE_BYTES {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "firmware file too large" })),
        )
            .into_response();
    }
    // Phase 1.2 (audit 2.3): stream the image (ReaderStream) —
    // never buffer a multi-MiB firmware file in RAM per panel poll.
    match tokio::fs::File::open(&path).await {
        Ok(file) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, content_type.to_string()),
                (header::CONTENT_LENGTH, meta.len().to_string()),
                (header::CACHE_CONTROL, "no-store".to_string()),
            ],
            axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(file)),
        )
            .into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "no firmware published for variant",
                "variant": variant,
            })),
        )
            .into_response(),
    }
}
pub async fn get_firmware_manifest(
    State(state): State<Arc<SharedState>>,
    Path(variant): Path<String>,
) -> Response {
    serve_firmware_file(&state, &variant, "manifest.json", "application/json").await
}
pub async fn get_firmware_image(
    State(state): State<Arc<SharedState>>,
    Path(variant): Path<String>,
) -> Response {
    serve_firmware_file(&state, &variant, "firmware.bin", "application/octet-stream").await
}
pub async fn post_sys_ota_rollback(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    // F3: same serialization as apply — see `post_sys_ota_apply`.
    let _ota_guard = state.ota_lock.lock().await;
    let cfg_key = state
        .config
        .load()
        .appliance
        .ota_mldsa87_public_key_hex
        .clone();
    let data_dir = state.data_dir.clone();
    let rolled =
        tokio::task::spawn_blocking(move || rollback_ota_version(&data_dir, cfg_key.as_deref()))
            .await;
    match rolled.unwrap_or_else(|e| Err(anyhow::anyhow!("OTA rollback task failed: {e}"))) {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

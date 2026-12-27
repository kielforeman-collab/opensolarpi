#[allow(unused_imports)]
use super::*;

#[derive(Debug, Deserialize)]
pub struct RunBackupBody {
    pub passphrase: String,
}
pub async fn post_offgrid_backup_run(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<RunBackupBody>,
) -> impl IntoResponse {
    let cfg = state.config.load();
    let storage = Arc::clone(&state.storage);
    let data_dir = state.data_dir.clone();
    let passphrase = body.passphrase;
    match tokio::task::spawn_blocking(move || {
        create_encrypted_backup(&storage, &data_dir, &cfg, &passphrase)
    })
    .await
    {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
/// GET /api/v1/offgrid/backup/download — creates a fresh encrypted
/// `.ospbak` and streams it straight to the browser as a file download.
///
/// No passphrase prompt: the backup is encrypted with the
/// device-derived download key (`device_download_passphrase` — the
/// same HMAC-wrapping pattern as the TOTP secret), so the admin's
/// session IS the authorization and the file restores later with a
/// blank passphrase. The route is admin-gated by the auth middleware
/// (GET /api/v1/offgrid/backup/download is NOT in `is_public_route`).
/// Deliberately a GET with a side effect — a browser file download
/// cannot POST a Bearer token — and documented as such.
pub async fn get_offgrid_backup_download(
    State(state): State<Arc<SharedState>>,
) -> impl IntoResponse {
    let cfg = state.config.load();
    let storage = Arc::clone(&state.storage);
    let data_dir = state.data_dir.clone();
    let created = tokio::task::spawn_blocking(move || {
        let passphrase = device_download_passphrase(&data_dir)?;
        create_encrypted_backup(&storage, &data_dir, &cfg, &passphrase)
    })
    .await;
    match created {
        Ok(Ok(res)) => {
            // Phase 1.2 (audit 2.3): stream the .ospbak with
            // ReaderStream — never buffer the whole backup in RAM.
            let file = match tokio::fs::File::open(&res.path).await {
                Ok(f) => f,
                Err(e) => {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(serde_json::json!({ "error": e.to_string() })),
                    )
                        .into_response()
                }
            };
            let len = file.metadata().await.map(|m| m.len()).unwrap_or(0);
            let filename = std::path::Path::new(&res.path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "opensolarpi-backup.ospbak".to_string());
            let mut headers = header::HeaderMap::new();
            headers.insert(
                header::CONTENT_TYPE,
                header::HeaderValue::from_static("application/octet-stream"),
            );
            headers.insert(
                header::CONTENT_DISPOSITION,
                header::HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
                    .unwrap_or_else(|_| header::HeaderValue::from_static("attachment")),
            );
            headers.insert(
                header::CONTENT_LENGTH,
                header::HeaderValue::from_str(&len.to_string())
                    .unwrap_or_else(|_| header::HeaderValue::from_static("0")),
            );
            headers.insert(
                "x-backup-sha256",
                header::HeaderValue::from_str(&res.sha256_hex)
                    .unwrap_or_else(|_| header::HeaderValue::from_static("")),
            );
            (
                headers,
                axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(file)),
            )
                .into_response()
        }
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
#[derive(Debug, Deserialize)]
pub struct VerifyBackupBody {
    pub filename: String,
    pub passphrase: String,
}
pub async fn post_offgrid_backup_verify(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<VerifyBackupBody>,
) -> impl IntoResponse {
    if body.filename.contains('/')
        || body.filename.contains('\\')
        || body.filename.contains("..")
        || std::path::Path::new(&body.filename).is_absolute()
        || body.filename.contains(':')
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Invalid backup filename" })),
        )
            .into_response();
    }
    let cfg = state.config.load();
    let dir = opensolar_offgrid::resolve_backup_dir(&state.data_dir, &cfg.offgrid.backup);
    let path: PathBuf = dir.join(&body.filename);
    let data_dir = state.data_dir.clone();
    let passphrase = body.passphrase;
    match tokio::task::spawn_blocking(move || {
        // Blank means "downloaded from this Pi" — the device-derived key.
        let resolved = resolve_backup_passphrase(&passphrase, &data_dir)?;
        verify_encrypted_backup(&path, &resolved)
    })
    .await
    {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
#[derive(Debug, Deserialize)]
pub struct RestoreBackupBody {
    pub filename: String,
    pub passphrase: String,
    #[serde(default)]
    pub dry_run: bool,
}
pub async fn post_offgrid_backup_restore(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<RestoreBackupBody>,
) -> impl IntoResponse {
    if body.filename.contains('/')
        || body.filename.contains('\\')
        || body.filename.contains("..")
        || std::path::Path::new(&body.filename).is_absolute()
        || body.filename.contains(':')
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Invalid backup filename" })),
        )
            .into_response();
    }
    let cfg = state.config.load();
    let dir = opensolar_offgrid::resolve_backup_dir(&state.data_dir, &cfg.offgrid.backup);
    let path: PathBuf = dir.join(&body.filename);
    let stage_dir = state.data_dir.join("restored");
    let data_dir = state.data_dir.clone();
    let passphrase = body.passphrase;
    let dry_run = body.dry_run;
    match tokio::task::spawn_blocking(move || {
        // Blank means "downloaded from this Pi" — the device-derived key.
        let resolved = resolve_backup_passphrase(&passphrase, &data_dir)?;
        restore_encrypted_backup(&path, &resolved, &stage_dir, dry_run)
    })
    .await
    {
        Ok(Ok(res)) => Json(res).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

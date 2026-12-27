#[allow(unused_imports)]
use super::*;

pub async fn get_sys_ota(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let wd = state.config.load().appliance.ota_watchdog_seconds;
    let data_dir = state.data_dir.clone();
    let ota = tokio::task::spawn_blocking(move || get_ota_state(&data_dir, wd)).await;
    match ota.unwrap_or_else(|e| Err(anyhow::anyhow!("OTA state task failed: {e}"))) {
        Ok(o) => Json(o).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
/// GET /api/v1/sys/ota/check — real "Check for updates": fetches the
/// signed manifest from the configured `appliance.ota_manifest_url`,
/// verifies its ML-DSA-87 signature when a key is configured (fail
/// closed on a bad signature), and compares versions. Read-only: it
/// never downloads the artifact and never installs anything — apply
/// stays a separate, explicit POST to `/api/v1/sys/ota/apply` with
/// the returned manifest.
pub async fn get_sys_ota_check(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load();
    let wd = cfg.appliance.ota_watchdog_seconds;
    let manifest_url = cfg.appliance.ota_manifest_url.clone();
    let key = cfg.appliance.ota_mldsa87_public_key_hex.clone();
    match opensolar_sys::check_ota_update(&state.data_dir, &manifest_url, key.as_deref(), wd).await
    {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyOtaBody {
    pub manifest: OtaReleaseManifest,
}
pub async fn post_sys_ota_apply(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<ApplyOtaBody>,
) -> impl IntoResponse {
    // F3: serialize OTA apply vs rollback — only one OTA operation at
    // a time, so a concurrent apply/rollback pair cannot clobber the
    // shared `current` symlink or `ota-state.json`. Held for the whole
    // apply (including the download): an OTA install is rare and
    // must never overlap another one.
    let _ota_guard = state.ota_lock.lock().await;
    // Strictly verify ONLY against the configured appliance OTA key; fail closed if unset.
    let cfg_key = state
        .config
        .load()
        .appliance
        .ota_mldsa87_public_key_hex
        .clone();
    let allow_offline_file = std::env::var("OPENSOLAR_OTA_ALLOW_OFFLINE_FILE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let opts = opensolar_sys::OtaApplyOptions {
        allow_offline_file,
        ..Default::default()
    };
    match opensolar_sys::apply_signed_ota_update_with_options(
        &state.data_dir,
        &body.manifest,
        cfg_key.as_deref(),
        &opts,
    )
    .await
    {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
/// Panel firmware variants the daemon will serve OTA images for.
/// Allowlist, not a path join of user input: anything else is a 404,
/// which makes traversal structurally impossible.
pub const FIRMWARE_VARIANTS: [&str; 4] =
    ["slint-p4", "agc-p4", "crowpanel-s3", "crowpanel-s3-small"];

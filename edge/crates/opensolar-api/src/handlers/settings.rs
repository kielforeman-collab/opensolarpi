//! Handlers moved verbatim from `main.rs` (settings).

use crate::control::execute_audited_write;
use crate::poller::refresh_settings_cache;
use crate::poller::SharedState;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::Json;
use opensolar_core::DeviceSettingState;
use opensolar_core::WriteRequest;
use opensolar_core::WriteSource;
use opensolar_core::WriteStatus;
use serde::Deserialize;
use std::sync::Arc;

pub(crate) async fn get_settings(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    let cached = state.settings_cache.read().await.clone();
    let all_settings: Vec<DeviceSettingState> = match cached {
        Some(list) => list,
        None => refresh_settings_cache(&state).await,
    };
    Json(serde_json::json!({
        "read_only_mode": cfg.read_only_mode,
        "control": cfg.control,
        "mqtt_allow_setting_writes": cfg.mqtt.allow_setting_writes,
        "settings": all_settings,
    }))
}

pub(crate) async fn post_write_setting(
    State(state): State<Arc<SharedState>>,
    Json(mut req): Json<WriteRequest>,
) -> Response {
    req.source = WriteSource::Rest;
    let res = execute_audited_write(&state, req).await;
    let status_code = match res.status {
        WriteStatus::Applied | WriteStatus::Unchanged | WriteStatus::DryRun => StatusCode::OK,
        WriteStatus::Rejected => StatusCode::FORBIDDEN,
        WriteStatus::CooldownBlocked | WriteStatus::DailyCapBlocked => {
            StatusCode::TOO_MANY_REQUESTS
        }
        WriteStatus::Mismatch | WriteStatus::TransportError => StatusCode::BAD_GATEWAY,
    };
    (status_code, Json(res)).into_response()
}

#[derive(Deserialize)]
pub(crate) struct PutSettingBody {
    value: f64,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    #[allow(dead_code)]
    source: Option<WriteSource>,
    #[serde(default)]
    reason: Option<String>,
}

pub(crate) async fn put_device_setting(
    State(state): State<Arc<SharedState>>,
    Path((device_id, key)): Path<(String, String)>,
    Json(body): Json<PutSettingBody>,
) -> Response {
    let req = WriteRequest {
        device_id,
        setting_key: key,
        value: body.value,
        source: WriteSource::Rest, // server-derived; client source ignored
        dry_run: body.dry_run,
        reason: body.reason,
    };
    post_write_setting(State(state), Json(req)).await
}

pub(crate) async fn get_settings_audit(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let storage = Arc::clone(&state.storage);
    let audits =
        tokio::task::spawn_blocking(move || storage.recent_write_audits(100).unwrap_or_default())
            .await
            .unwrap_or_default();
    Json(audits)
}

// --- Phase 2: Local Automation Rule Engine Endpoints ---

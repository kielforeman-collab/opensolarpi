use crate::poller::SharedState;
use crate::setup::{build_onboarding_payload, CLAIM_ROTATION_SECS};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use opensolar_core::{
    connect_tailscale, detect_tailscale_status, generate_claim_code, render_onboarding_qr_svg,
    render_qr_svg, RemoteMode, TailscaleLoginStatus,
};
use serde::Deserialize;
use std::sync::Arc;

/// The re-pair QR shown in Remote settings is the same versioned onboarding
/// QR the first-run screen shows (`http://<lan-ip>:<serving-port>/setup?...`):
/// scanning it opens the setup page in the phone browser (or
/// typing the claim code under it) re-pairs another phone through the same
/// `POST /api/v1/setup/claim` handshake. There is no relay anymore, so
/// there is no relay-flavoured pairing payload.
fn pairing_qr_svg(cfg: &opensolar_core::AppConfig, serving_port: u16) -> String {
    render_onboarding_qr_svg(&build_onboarding_payload(cfg, serving_port)).unwrap_or_default()
}

pub async fn get_remote_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    let pairing_qr_svg = pairing_qr_svg(&cfg, state.serving_port());
    let tailscale = detect_tailscale_status();

    Json(serde_json::json!({
        "mode": cfg.remote.mode,
        "device_public_key": cfg.remote.device_public_key,
        "claim_code": cfg.remote.claim_code,
        "lan_hint": cfg.remote.lan_hint,
        "pairing_qr_svg": pairing_qr_svg,
        "tailscale": tailscale,
    }))
}

pub async fn post_rotate_claim_code(State(state): State<Arc<SharedState>>) -> Response {
    let new_code = generate_claim_code();
    let mut cfg = state.config.write().await;
    cfg.remote.claim_code = new_code.clone();
    cfg.remote.claim_expires_at_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + CLAIM_ROTATION_SECS;
    if let Err(e) = state.storage.save_config(&cfg) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }
    let qr_svg = pairing_qr_svg(&cfg, state.serving_port());
    Json(serde_json::json!({
        "claim_code": new_code,
        "pairing_qr_svg": qr_svg,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub struct TailscaleConnectReq {
    pub auth_key: String,
    #[serde(default)]
    pub login_server: Option<String>,
}

pub async fn post_tailscale_connect(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<TailscaleConnectReq>,
) -> impl IntoResponse {
    let site_id = state.config.read().await.site_id.clone();
    let res = connect_tailscale(&req.auth_key, req.login_server.as_deref(), &site_id);
    {
        let mut cfg = state.config.write().await;
        cfg.remote.tailscale_login_server = req.login_server.filter(|s| !s.trim().is_empty());
        if res.ok {
            cfg.remote.tailscale_enabled = true;
            cfg.remote.mode = RemoteMode::Tailscale;
        }
        let _ = state.storage.save_config(&cfg);
    }
    Json(res)
}

// --- Phase 1b #2/#6: interactive Tailscale login (no auth key) -----------

#[derive(Deserialize)]
pub struct TailscaleLoginStartReq {
    #[serde(default)]
    pub login_server: Option<String>,
    /// Re-authenticate an existing node (`tailscale up --force-reauth`):
    /// the 180-day node-key expiry path.
    #[serde(default)]
    pub force_reauth: bool,
}

/// Renders the login URL as a QR (EcLevel H, same rendering as the
/// onboarding QR) and merges the live tailscale status into the payload.
fn login_status_json(status: &TailscaleLoginStatus) -> serde_json::Value {
    let mut v = serde_json::to_value(status).unwrap_or(serde_json::Value::Null);
    if let (Some(url), Some(obj)) = (&status.login_url, v.as_object_mut()) {
        obj.insert(
            "login_qr_svg".into(),
            serde_json::json!(render_qr_svg(url).unwrap_or_default()),
        );
    }
    v
}

/// When the node is live on the tailnet, make the persisted config agree
/// (so Remote settings show "Remote: on (Tailscale)" without the user
/// having to touch anything). Idempotent.
async fn sync_tailscale_config_if_connected(state: &Arc<SharedState>) {
    if !detect_tailscale_status().running {
        return;
    }
    let mut cfg = state.config.write().await;
    if !cfg.remote.tailscale_enabled || cfg.remote.mode != RemoteMode::Tailscale {
        cfg.remote.tailscale_enabled = true;
        cfg.remote.mode = RemoteMode::Tailscale;
        let _ = state.storage.save_config(&cfg);
    }
}

pub async fn post_tailscale_login_start(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<TailscaleLoginStartReq>,
) -> impl IntoResponse {
    let site_id = state.config.read().await.site_id.clone();
    let status = state
        .tailscale_login
        .start(&site_id, req.login_server.as_deref(), req.force_reauth)
        .await;
    sync_tailscale_config_if_connected(&state).await;
    Json(login_status_json(&status))
}

pub async fn get_tailscale_login_status(
    State(state): State<Arc<SharedState>>,
) -> impl IntoResponse {
    let status = state.tailscale_login.status();
    sync_tailscale_config_if_connected(&state).await;
    Json(login_status_json(&status))
}

pub async fn post_tailscale_login_cancel(
    State(state): State<Arc<SharedState>>,
) -> impl IntoResponse {
    state.tailscale_login.cancel().await;
    Json(login_status_json(&state.tailscale_login.status()))
}

/// Wrong-account unjoin / resale-reset path (Phase 1b #6, #8): `tailscale
/// logout` + clear the persisted Tailscale state. The status payload keeps
/// showing the joined `tailnet` name until this is run, so the owner can
/// see the Pi landed in someone else's tailnet before unjoining it.
pub async fn post_tailscale_logout(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let res = state.tailscale_login.logout().await;
    if res.ok {
        let mut cfg = state.config.write().await;
        cfg.remote.tailscale_enabled = false;
        if cfg.remote.mode == RemoteMode::Tailscale {
            cfg.remote.mode = RemoteMode::LocalOnly;
        }
        let _ = state.storage.save_config(&cfg);
    }
    Json(res)
}

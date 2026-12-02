use crate::poller::SharedState;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use opensolar_core::{PairingPayload, RemoteMode, SiteLivePill};
use opensolar_tunnel::{
    configure_cloudflare_tunnel, connect_tailscale, detect_cloudflare_status,
    detect_tailscale_status, generate_claim_code, render_pairing_qr_svg,
    spawn_reverse_tunnel_client, DeviceIdentity, TunnelConnectParams,
};
use serde::Deserialize;
use std::sync::Arc;

/// Spawn the outbound reverse-tunnel client using the Pi's persistent Ed25519 identity.
pub fn spawn_edge_tunnel(
    state: Arc<SharedState>,
    identity: DeviceIdentity,
    local_api_base: String,
) -> tokio::task::JoinHandle<()> {
    let st_params = Arc::clone(&state);
    let base_clone = local_api_base.clone();
    let get_params = Arc::new(move || {
        let st = Arc::clone(&st_params);
        let base = base_clone.clone();
        Box::pin(async move {
            let cfg = st.config.read().await;
            TunnelConnectParams {
                mode: cfg.remote.mode,
                relay_url: cfg.remote.relay_url.clone(),
                site_id: cfg.site_id.clone(),
                site_name: cfg.site_name.clone(),
                claim_code: cfg.remote.claim_code.clone(),
                lan_hint: cfg.remote.lan_hint.clone(),
                ssh_enabled: cfg.remote.ssh_enabled,
                ssh_port: cfg.remote.ssh_port,
                local_api_base: base,
                local_api_token: Some(st.auth.tunnel_internal_token().to_string()),
                version: env!("CARGO_PKG_VERSION").into(),
            }
        }) as futures_util::future::BoxFuture<'static, TunnelConnectParams>
    });

    let st_pill = Arc::clone(&state);
    let get_pill = Arc::new(move || {
        let st = Arc::clone(&st_pill);
        Box::pin(async move {
            let cfg = st.config.read().await;
            let read_only_mode = cfg.read_only_mode;
            drop(cfg);
            if let Some(snap) = st.latest.read().await.as_ref() {
                SiteLivePill {
                    soc_pct: Some((snap.totals.battery_soc_pct * 10.0).round() / 10.0),
                    pv_power_w: Some(snap.totals.pv_power_w.round()),
                    load_power_w: Some(snap.totals.load_power_w.round()),
                    grid_power_w: Some(snap.totals.grid_power_w.round()),
                    online_inverters: snap.inverters.iter().filter(|i| i.online).count() as u32,
                    read_only_mode,
                }
            } else {
                SiteLivePill {
                    read_only_mode,
                    ..Default::default()
                }
            }
        }) as futures_util::future::BoxFuture<'static, SiteLivePill>
    });

    spawn_reverse_tunnel_client(
        identity,
        Arc::clone(&state.tunnel_telemetry),
        get_params,
        get_pill,
    )
}

fn build_pairing_payload(cfg: &opensolar_core::AppConfig) -> PairingPayload {
    PairingPayload {
        relay_url: cfg.remote.relay_url.clone(),
        claim_code: cfg.remote.claim_code.clone(),
        site_id: cfg.site_id.clone(),
        site_name: cfg.site_name.clone(),
        device_public_key: cfg.remote.device_public_key.clone(),
        lan_hint: cfg.remote.lan_hint.clone(),
    }
}

pub async fn get_remote_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    let tunnel = state.tunnel_telemetry.snapshot().await;
    let payload = build_pairing_payload(&cfg);
    let pairing_qr_svg = render_pairing_qr_svg(&payload).unwrap_or_default();
    let tailscale = detect_tailscale_status();
    let cf_token_path = state.data_dir.join("keys").join("cloudflared.token");
    let cloudflare = detect_cloudflare_status(&cf_token_path);

    Json(serde_json::json!({
        "mode": cfg.remote.mode,
        "relay_url": cfg.remote.relay_url,
        "device_public_key": cfg.remote.device_public_key,
        "claim_code": cfg.remote.claim_code,
        "lan_hint": cfg.remote.lan_hint,
        "ssh_enabled": cfg.remote.ssh_enabled,
        "ssh_port": cfg.remote.ssh_port,
        "tunnel": tunnel,
        "pairing_payload": payload,
        "pairing_qr_svg": pairing_qr_svg,
        "tailscale": tailscale,
        "cloudflare": cloudflare,
    }))
}

pub async fn get_pairing_qr_svg(State(state): State<Arc<SharedState>>) -> Response {
    let cfg = state.config.read().await.clone();
    let payload = build_pairing_payload(&cfg);
    match render_pairing_qr_svg(&payload) {
        Ok(svg) => ([(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")], svg).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

pub async fn post_rotate_claim_code(State(state): State<Arc<SharedState>>) -> Response {
    let new_code = generate_claim_code();
    let mut cfg = state.config.write().await;
    cfg.remote.claim_code = new_code.clone();
    if let Err(e) = state.storage.save_config(&cfg) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }
    let payload = build_pairing_payload(&cfg);
    let qr_svg = render_pairing_qr_svg(&payload).unwrap_or_default();
    Json(serde_json::json!({
        "claim_code": new_code,
        "pairing_payload": payload,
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

#[derive(Deserialize)]
pub struct CloudflareConnectReq {
    pub tunnel_token: String,
}

pub async fn post_cloudflare_connect(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<CloudflareConnectReq>,
) -> impl IntoResponse {
    let token_path = state.data_dir.join("keys").join("cloudflared.token");
    let res = configure_cloudflare_tunnel(&req.tunnel_token, &token_path);
    if res.ok {
        let mut cfg = state.config.write().await;
        cfg.remote.cloudflare_tunnel_configured = true;
        cfg.remote.mode = RemoteMode::CloudflareTunnel;
        let _ = state.storage.save_config(&cfg);
    }
    Json(res)
}

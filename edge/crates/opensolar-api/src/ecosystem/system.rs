#[allow(unused_imports)]
use super::*;

#[derive(Debug, Serialize)]
pub struct ApplianceSystemStatus {
    pub hdmi: HdmiStatus,
    pub wifi: WifiProvisioningStatus,
    pub ota: OtaState,
    pub appliance: ApplianceConfig,
}
pub async fn get_sys_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load();
    // Phase 1.2 (audit 2.1): hdmi/wifi/ota probes fork subprocesses
    // (vcgencmd/nmcli/iwgetid) and touch the filesystem — one
    // blocking-pool trip for the whole status read.
    let data_dir = state.data_dir.clone();
    let appliance = cfg.appliance.clone();
    let probed = tokio::task::spawn_blocking(move || {
        let hdmi = read_hdmi_status(&data_dir, appliance.hdmi_mode);
        let mut wifi = detect_wifi_status(
            &appliance.softap_ssid_prefix,
            appliance.ble_onboarding_enabled,
        );
        // Whether the setup hotspot still uses the well-known default
        // PSK (`opensolarpi`) — the SoftAP probe cannot see data dir.
        wifi.hotspot_password_is_default = hotspot_password_is_default(&data_dir);
        let ota = get_ota_state(&data_dir, appliance.ota_watchdog_seconds);
        (hdmi, wifi, ota)
    })
    .await;
    let (hdmi, wifi, ota) = match probed {
        Ok(t) => t,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": format!("system status task failed: {e}") })),
            )
                .into_response()
        }
    };
    let ota = match ota {
        Ok(o) => o,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": e.to_string() })),
            )
                .into_response()
        }
    };

    Json(ApplianceSystemStatus {
        hdmi,
        wifi,
        ota,
        appliance: cfg.appliance.clone(),
    })
    .into_response()
}
#[derive(Debug, Deserialize)]
pub struct SwitchHdmiBody {
    pub mode: HdmiMode,
}
pub async fn post_sys_hdmi(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<SwitchHdmiBody>,
) -> impl IntoResponse {
    let data_dir = state.data_dir.clone();
    let mode = body.mode;
    let applied = tokio::task::spawn_blocking(move || apply_hdmi_mode(&data_dir, mode)).await;
    match applied.unwrap_or_else(|e| Err(anyhow::anyhow!("HDMI task failed: {e}"))) {
        Ok(res) => {
            let _w = state.config.lock_writes().await;
            let (_, candidate) = state
                .config
                .candidate(|c| c.appliance.hdmi_mode = body.mode);
            if state
                .storage
                .save_config_async(candidate.clone())
                .await
                .is_ok()
            {
                state.config.store(candidate);
            }
            Json(res).into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
pub async fn post_sys_wifi_provision(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<WifiProvisionRequest>,
) -> impl IntoResponse {
    let data_dir = state.data_dir.clone();
    let provisioned = tokio::task::spawn_blocking(move || provision_wifi(&data_dir, &body)).await;
    match provisioned.unwrap_or_else(|e| Err(anyhow::anyhow!("Wi-Fi provision task failed: {e}"))) {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
/// Shared gate for sensitive Settings actions (same pattern as OTA signing-key
/// rotation): per-IP rate limiting + current admin password + TOTP code when
/// 2FA is on. A paired phone's device token (the passwordless owner
/// credential from the QR claim, PR #88) also satisfies the gate — the
/// first-boot Secure step must work for an owner who never set an admin
/// password. A plain session token does not. Returns
/// `Some(error_response)` when the caller fails the gate, `None` when
/// the action may proceed.
pub(super) async fn reauth_gate(
    state: &Arc<SharedState>,
    peer: SocketAddr,
    headers: &HeaderMap,
    rate_key: &str,
    action_label: &str,
    password: &str,
    totp_code: Option<&str>,
) -> Option<Response> {
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, headers));
    let keys = [ip_key.as_str(), rate_key];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
        return Some(
            (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, retry_after.to_string())],
                Json(serde_json::json!({
                    "error": format!("Too many failed {action_label} attempts. Retry in {retry_after}s."),
                    "retry_after_seconds": retry_after,
                })),
            )
                .into_response(),
        );
    }
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
        })
        .map(|v| v.trim().to_string())
        .or_else(|| {
            headers
                .get("x-opensolar-token")
                .and_then(|v| v.to_str().ok())
                .map(|v| v.trim().to_string())
        });
    if let Some(token) = bearer.as_deref() {
        if state.auth.verify_device_token(token) {
            state.auth.rate_limiter.record_success(&keys);
            return None;
        }
    }
    if !state.auth.verify_admin_password(password).await {
        state.auth.rate_limiter.record_failure(&keys);
        return Some(
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error": format!("Current admin password is required to {action_label}")
                })),
            )
                .into_response(),
        );
    }
    if state.auth.totp_enabled().await {
        match totp_code.map(str::trim).filter(|s| !s.is_empty()) {
            Some(code) if state.auth.verify_totp_code(code).await => {}
            Some(_) => {
                state.auth.rate_limiter.record_failure(&keys);
                return Some(
                    (
                        StatusCode::UNAUTHORIZED,
                        Json(serde_json::json!({ "error": "Invalid 2FA TOTP code" })),
                    )
                        .into_response(),
                );
            }
            None => {
                return Some(
                    (
                        StatusCode::UNAUTHORIZED,
                        Json(serde_json::json!({
                            "error": format!("2FA TOTP code required to {action_label}"),
                            "totp_required": true,
                        })),
                    )
                        .into_response(),
                );
            }
        }
    }
    state.auth.rate_limiter.record_success(&keys);
    None
}

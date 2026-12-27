#[allow(unused_imports)]
use super::*;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeOsPasswordBody {
    /// Current Edge admin password (re-authentication — an authenticated
    /// session alone is not enough to change the OS login). Empty when
    /// the caller presents a paired device token instead.
    #[serde(default)]
    pub current_password: String,
    pub new_password: String,
    /// Required when TOTP 2FA is enabled for the Edge admin account.
    #[serde(default)]
    pub totp_code: Option<String>,
}
/// Changes the `opensolar` OS user's password from the UI (Phase 2 #15).
/// The daemon runs unprivileged, so this goes through the root-owned
/// helper (`/usr/local/sbin/opensolar-set-os-password`, single-command
/// NOPASSWD sudoers rule). On installs without the helper (dev machines,
/// older images) the answer is an honest 503, never a faked success.
pub async fn post_sys_os_password(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<ChangeOsPasswordBody>,
) -> impl IntoResponse {
    if let Some(err) = reauth_gate(
        &state,
        peer,
        &headers,
        "edge:os-password",
        "change the OS user password",
        &body.current_password,
        body.totp_code.as_deref(),
    )
    .await
    {
        return err;
    }
    if let Err(e) = opensolar_sys::validate_os_password(&body.new_password) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response();
    }
    let new_password = body.new_password.clone();
    let res =
        tokio::task::spawn_blocking(move || opensolar_sys::change_os_user_password(&new_password))
            .await;
    match res {
        Ok(Ok(ok)) => {
            Json(serde_json::json!({ "ok": true, "message": ok.message })).into_response()
        }
        Ok(Err(opensolar_sys::ChangeOsPasswordError::Unavailable(msg))) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "error": msg, "unavailable": true })),
        )
            .into_response(),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("OS password helper task failed: {e}") })),
        )
            .into_response(),
    }
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeHotspotPasswordBody {
    /// Current Edge admin password (re-authentication, same as the OS
    /// password change above). Empty with a paired device token.
    #[serde(default)]
    pub current_password: String,
    pub new_password: String,
    /// Required when TOTP 2FA is enabled for the Edge admin account.
    #[serde(default)]
    pub totp_code: Option<String>,
}
/// Changes the setup-hotspot PSK from the UI (Phase 2 #15). Persists to
/// `<data_dir>/sys/hotspot-password` (0600, read by `opensolar-softap.sh`
/// at boot) and applies it live to the `opensolar-setup` connection when
/// `nmcli` is available.
pub async fn post_sys_hotspot_password(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<ChangeHotspotPasswordBody>,
) -> impl IntoResponse {
    if let Some(err) = reauth_gate(
        &state,
        peer,
        &headers,
        "edge:hotspot-password",
        "change the hotspot password",
        &body.current_password,
        body.totp_code.as_deref(),
    )
    .await
    {
        return err;
    }
    if let Err(e) = opensolar_sys::validate_hotspot_password(&body.new_password) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response();
    }
    let data_dir = state.data_dir.clone();
    let new_password = body.new_password.clone();
    let res = tokio::task::spawn_blocking(move || {
        opensolar_sys::set_hotspot_password(&data_dir, &new_password)
    })
    .await;
    match res {
        Ok(Ok(ok)) => Json(serde_json::json!({
            "ok": true,
            "applied_live": ok.applied_live,
            "message": ok.message,
        }))
        .into_response(),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("Hotspot password task failed: {e}") })),
        )
            .into_response(),
    }
}

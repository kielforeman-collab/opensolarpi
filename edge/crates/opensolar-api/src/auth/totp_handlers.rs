#[allow(unused_imports)]
use super::*;

/// TOTP enrolment, step 1: generate a secret + otpauth URI + QR code SVG.
/// Requires an authenticated admin session (these routes are NOT in the
/// public allowlist, so `require_edge_auth` guards them). Nothing is
/// activated here — the secret only goes live after `post_auth_totp_enable`
/// verifies a code from the authenticator app.
pub async fn post_auth_totp_setup(State(state): State<Arc<SharedState>>) -> Response {
    if state.auth.totp_enabled().await {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "TOTP 2FA is already enabled — disable it with your admin password before re-enrolling"
            })),
        )
            .into_response();
    }
    match state.auth.start_totp_enrolment().await {
        Ok((secret, otpauth_uri, qr_svg)) => Json(serde_json::json!({
            "secret": secret,
            "otpauth_uri": otpauth_uri,
            "qr_svg": qr_svg,
            "totp_enabled": false,
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}
#[derive(Deserialize)]
pub struct TotpEnableRequest {
    pub code: String,
}
pub(crate) fn session_cookie_header(token: &str) -> String {
    format!(
        "{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={SESSION_TTL_SECS}"
    )
}
pub async fn post_auth_totp_enable(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<TotpEnableRequest>,
) -> Response {
    if state.auth.totp_enabled().await {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "TOTP 2FA is already enabled — disable it with your admin password before re-enrolling"
            })),
        )
            .into_response();
    }
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:totp"];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many failed TOTP attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }
    match state
        .auth
        .confirm_totp_enrolment(&state.storage, &req.code)
        .await
    {
        Ok(Some(recovery_codes)) => {
            state.auth.rate_limiter.record_success(&keys);
            // Enabling TOTP rotates the session epoch, which invalidates the
            // session used for this call — issue a fresh session token AND
            // update the __Host-osp_session cookie so both Bearer and cookie
            // clients stay authenticated seamlessly.
            // The recovery codes are returned here exactly once: the UI must
            // show them and make the admin save them before moving on —
            // there is no other way to see them again.
            match state.auth.issue_session_token() {
                Ok((token, expires_at)) => (
                    StatusCode::OK,
                    [(header::SET_COOKIE, session_cookie_header(&token))],
                    Json(serde_json::json!({
                        "ok": true,
                        "totp_enabled": true,
                        "token": token,
                        "expires_at": expires_at,
                        "recovery_codes": recovery_codes,
                    })),
                )
                    .into_response(),
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({"error": e.to_string()})),
                )
                    .into_response(),
            }
        }
        Ok(None) => {
            state.auth.rate_limiter.record_failure(&keys);
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": "Invalid 6-digit TOTP code"})),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}
#[derive(Deserialize)]
pub struct TotpDisableRequest {
    pub password: String,
}
pub async fn post_auth_totp_disable(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<TotpDisableRequest>,
) -> Response {
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:totp-disable"];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many failed 2FA disable attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }
    match state.auth.disable_totp(&state.storage, &req.password).await {
        Ok(()) => {
            state.auth.rate_limiter.record_success(&keys);
            // Same session-rotation deal as enable: hand back a fresh token + Set-Cookie.
            match state.auth.issue_session_token() {
                Ok((token, expires_at)) => (
                    StatusCode::OK,
                    [(header::SET_COOKIE, session_cookie_header(&token))],
                    Json(serde_json::json!({
                        "ok": true,
                        "totp_enabled": false,
                        "token": token,
                        "expires_at": expires_at,
                    })),
                )
                    .into_response(),
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({"error": e.to_string()})),
                )
                    .into_response(),
            }
        }
        Err(e) => {
            state.auth.rate_limiter.record_failure(&keys);
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response()
        }
    }
}
/// Recovery codes, list: which codes exist and which have been used (by
/// suffix only — never a hash or a raw code). Authenticated-only; 404-style
/// empty when TOTP is off rather than an error, so Settings can render one
/// panel for both states.
pub async fn get_totp_recovery_codes(State(state): State<Arc<SharedState>>) -> Response {
    let totp_enabled = state.auth.totp_enabled().await;
    let codes = if totp_enabled {
        state.auth.list_recovery_codes().await
    } else {
        Vec::new()
    };
    let remaining = codes.iter().filter(|c| c.used_at.is_none()).count();
    Json(serde_json::json!({
        "totp_enabled": totp_enabled,
        "total": codes.len(),
        "remaining": remaining,
        "codes": codes,
    }))
    .into_response()
}
#[derive(Deserialize)]
pub struct TotpRecoveryRegenerateRequest {
    pub password: String,
}
/// Recovery codes, regenerate: replaces the whole set with a fresh one and
/// returns the raw codes exactly once. Requires the current admin password
/// — a stolen session alone must not be able to burn the owner's only
/// recovery path — and TOTP to be enabled.
pub async fn post_totp_recovery_codes_regenerate(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<TotpRecoveryRegenerateRequest>,
) -> Response {
    if !state.auth.totp_enabled().await {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({"error": "TOTP 2FA is not enabled"})),
        )
            .into_response();
    }
    if !state.auth.verify_admin_password(&req.password).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Invalid admin password"})),
        )
            .into_response();
    }
    match state.auth.generate_recovery_codes(&state.storage).await {
        Ok(codes) => Json(serde_json::json!({
            "ok": true,
            "codes": codes,
            "remaining": codes.len(),
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}
#[derive(Deserialize)]
pub struct TotpRecoveryRevokeRequest {
    pub password: String,
    /// Revoke one code by id; omit to revoke the whole set.
    #[serde(default)]
    pub code_id: Option<String>,
}
/// Recovery codes, revoke: one code by id, or the whole set when `code_id`
/// is omitted. Requires the current admin password, same reasoning as
/// regenerate.
pub async fn post_totp_recovery_codes_revoke(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<TotpRecoveryRevokeRequest>,
) -> Response {
    if !state.auth.totp_enabled().await {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({"error": "TOTP 2FA is not enabled"})),
        )
            .into_response();
    }
    if !state.auth.verify_admin_password(&req.password).await {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Invalid admin password"})),
        )
            .into_response();
    }
    let result = match req.code_id.as_deref() {
        Some(id) => state
            .auth
            .revoke_recovery_code(&state.storage, id)
            .await
            .map(|removed| (removed, "code")),
        None => state
            .auth
            .revoke_all_recovery_codes(&state.storage)
            .await
            .map(|()| (true, "all")),
    };
    match result {
        Ok((true, _)) => {
            let remaining = state.auth.recovery_codes_remaining().await;
            Json(serde_json::json!({"ok": true, "remaining": remaining})).into_response()
        }
        Ok((false, _)) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error": "Recovery code not found"})),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}
pub(super) fn build_session_response(auth: &EdgeAuthManager) -> Response {
    build_session_response_extra(auth, serde_json::json!({}))
}
/// `build_session_response` with extra top-level JSON fields merged in
/// (e.g. `used_recovery_code` on a recovery-code login).
pub(super) fn build_session_response_extra(
    auth: &EdgeAuthManager,
    extra: serde_json::Value,
) -> Response {
    match auth.issue_session_token() {
        Ok((token, expires_at)) => {
            let cookie = format!(
                "{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={SESSION_TTL_SECS}"
            );
            let mut body = serde_json::json!({
                "ok": true,
                "authenticated": true,
                "username": "admin",
                "token": token,
                "expires_at": expires_at,
                "ttl_seconds": SESSION_TTL_SECS,
            });
            if let (Some(obj), serde_json::Value::Object(extra_obj)) = (body.as_object_mut(), extra)
            {
                obj.extend(extra_obj);
            }
            (StatusCode::OK, [(header::SET_COOKIE, cookie)], Json(body)).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

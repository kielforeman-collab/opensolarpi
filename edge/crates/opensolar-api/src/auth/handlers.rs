#[allow(unused_imports)]
use super::*;

pub async fn get_auth_status(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let auth_disabled = state.auth.auth_disabled();
    let authenticated = auth_disabled || state.auth.is_request_authenticated(&headers);
    let setup_required = !auth_disabled && state.auth.setup_required().await;
    // Lets the UI say whether GUI-only first-boot setup works from this
    // device (local network, while unclaimed) or the user must be
    // on the LAN. `token_file` is kept for API clients; the UI no longer
    // shows it.
    let local_setup_available = state.auth.local_setup_available(peer, &headers).await;
    let mut body = serde_json::json!({
        "auth_enforced": !auth_disabled,
        "setup_required": setup_required,
        "owner_exists": state.auth.owner_exists().await,
        "password_configured": state.auth.password_configured().await,
        "authenticated": authenticated,
        "username": if authenticated {
            Some(state.auth.owner_account().await.map(|o| o.email).unwrap_or_else(|| "admin".to_string()))
        } else { None },
        "google_sign_in_available": state.auth.google_configured().await,
        "local_login_available": state.auth.owner_account().await.is_some() && state.auth.password_configured().await,
        "token_file": state.auth.token_file_path().display().to_string(),
        "local_setup_available": local_setup_available,
        "session_ttl_seconds": SESSION_TTL_SECS,
        // CNSA 2.0 highest-category suite: symmetric/hash applied now,
        // KEM/signature identifiers staged for PQ TLS / passkeys.
        "crypto_suite": {
            "symmetric": CNSA_SYMMETRIC_ALG,
            "hash": CNSA_HASH_ALG,
            "kem_staged": CNSA_KEM_ALG,
            "signature_staged": CNSA_SIGNATURE_ALG,
            "device_credential_version": DEVICE_CREDENTIAL_VERSION,
        },
    });
    // Whether the admin has a second factor is only disclosed to an
    // authenticated caller; the login panel shows its code field on demand.
    if authenticated {
        if let Some(owner) = state.auth.owner_account().await {
            body["owner_email"] = serde_json::json!(owner.email);
            // First Google sign-in done but no offline fallback yet:
            // the UI prompts once to set the local password.
            body["local_password_required"] =
                serde_json::json!(!state.auth.password_configured().await);
        }
        body["paired_device_count"] =
            serde_json::json!(state.auth.list_paired_devices().await.len());
        body["totp_enabled"] = serde_json::json!(state.auth.totp_enabled().await);
        if state.auth.totp_enabled().await {
            body["recovery_codes_remaining"] =
                serde_json::json!(state.auth.recovery_codes_remaining().await);
        }
    }
    Json(body)
}
#[derive(Deserialize)]
pub struct AuthSetupRequest {
    pub password: String,
    #[serde(default)]
    pub bootstrap_token: Option<String>,
}
pub async fn post_auth_setup(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<AuthSetupRequest>,
) -> Response {
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:setup"];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many setup attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }

    let setup_required = state.auth.setup_required().await;
    let header_authed = state.auth.is_request_authenticated(&headers);
    let body_token_ok = req
        .bootstrap_token
        .as_deref()
        .map(|t| state.auth.matches_bootstrap_token(t))
        .unwrap_or(false);
    // GUI-only first-boot path: no token needed when the caller is on the
    // local network while the device is unclaimed (see
    // `local_setup_available`). This is the "open the UI, set a password,
    // done" flow — no terminal, no copied keys.
    let local_setup_ok = state.auth.local_setup_available(peer, &headers).await;

    if setup_required {
        if !header_authed && !body_token_ok && !local_setup_ok {
            state.auth.rate_limiter.record_failure(&keys);
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error": format!(
                        "Setting the optional admin password before any owner exists requires the bootstrap admin token from {} (pass bootstrap_token or Authorization: Bearer <token>), or the local network while the device is unclaimed. The normal path needs no password at all: scan the first-run QR to pair your phone.",
                        state.auth.token_file_path().display()
                    )
                })),
            )
                .into_response();
        }
        tracing::info!(
            "First-boot admin setup from {} via {}",
            state.auth.client_ip(peer, &headers),
            if body_token_ok {
                "bootstrap token"
            } else if header_authed {
                "authenticated session"
            } else {
                "local-network GUI setup (no token)"
            }
        );
    } else if !header_authed {
        state.auth.rate_limiter.record_failure(&keys);
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": "An owner already exists. Authenticate first (paired device, session, or current password) to set or rotate the optional admin password."
            })),
        )
            .into_response();
    }

    if let Err(e) = state
        .auth
        .set_password(&state.storage, req.password.trim())
        .await
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }

    state.auth.rate_limiter.record_success(&keys);
    build_session_response(&state.auth)
}
#[derive(Deserialize)]
pub struct AuthLoginRequest {
    /// Gmail address for offline local sign-in (owner email + local
    /// fallback password). Omit for the legacy admin-password path.
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub token: Option<String>,
    /// 6-digit authenticator code; required when TOTP is enabled.
    #[serde(default)]
    pub totp_code: Option<String>,
}
pub async fn post_auth_login(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<AuthLoginRequest>,
) -> Response {
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:admin"];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many failed login attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }

    let candidate = req
        .token
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(&req.password);

    // Offline local sign-in (Gmail + local fallback password) when an
    // email is supplied; otherwise the legacy admin password/bootstrap.
    let credentials_ok = match req
        .email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        Some(email) => state.auth.verify_local_login(email, &req.password).await,
        None => state.auth.verify_password_or_bootstrap(candidate).await,
    };
    if !credentials_ok {
        state.auth.rate_limiter.record_failure(&keys);
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Invalid credentials"})),
        )
            .into_response();
    }

    // Second factor: when TOTP is enabled, a password (or bootstrap token)
    // alone is not enough — the 6-digit authenticator code is required too.
    // A single-use recovery code satisfies 2FA the same way (Phase 4 #22):
    // it is consumed on use, and the response says so plus how many codes
    // remain, so the UI can prompt the admin to generate a fresh set.
    let mut used_recovery_code = false;
    if state.auth.totp_enabled().await {
        match req.totp_code.as_deref() {
            Some(code) if state.auth.verify_totp_code(code).await => {}
            Some(code) if state.auth.try_recovery_code(&state.storage, code).await => {
                used_recovery_code = true;
            }
            Some(_) => {
                state.auth.rate_limiter.record_failure(&keys);
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({"error": "Invalid 2FA code"})),
                )
                    .into_response();
            }
            None => {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({
                        "error": "2FA TOTP code required",
                        "totp_required": true
                    })),
                )
                    .into_response();
            }
        }
    }

    state.auth.rate_limiter.record_success(&keys);
    if used_recovery_code {
        let remaining = state.auth.recovery_codes_remaining().await;
        build_session_response_extra(
            &state.auth,
            serde_json::json!({
                "used_recovery_code": true,
                "recovery_codes_remaining": remaining,
            }),
        )
    } else {
        build_session_response(&state.auth)
    }
}
/// Rotates an active session token (persists revocation of the previous `jti` and issues a fresh 1h session).
pub async fn post_auth_refresh(
    State(state): State<Arc<SharedState>>,
    headers: HeaderMap,
) -> Response {
    let Some(tok) = extract_token_from_headers(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if !state.auth.verify_session_token(&tok) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let auth = Arc::clone(&state.auth);
    let storage = Arc::clone(&state.storage);
    let _ = tokio::task::spawn_blocking(move || auth.revoke_token(&storage, &tok)).await;
    build_session_response(&state.auth)
}
pub async fn post_auth_logout(
    State(state): State<Arc<SharedState>>,
    headers: HeaderMap,
) -> Response {
    if let Some(tok) = extract_token_from_headers(&headers) {
        let auth = Arc::clone(&state.auth);
        let storage = Arc::clone(&state.storage);
        let _ = tokio::task::spawn_blocking(move || auth.revoke_token(&storage, &tok)).await;
    }
    let clear_cookie =
        format!("{SESSION_COOKIE_NAME}=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0");
    (
        StatusCode::OK,
        [(header::SET_COOKIE, clear_cookie)],
        Json(serde_json::json!({"ok": true, "authenticated": false})),
    )
        .into_response()
}
// --- Google sign-in (OIDC) + offline local password (Dec 14 2026) ---
//
// Online: "Sign in with Google". Authorization-code flow with PKCE
// (S256), state + nonce, scopes `openid email`. The ID token is
// validated through Google's tokeninfo endpoint (signature, audience,
// issuer, expiry checked by Google) plus our own aud/iss/exp/nonce/
// email_verified checks — no classically-signed JWT is ever stored or
// used as our credential; success mints the usual osp2 session.
// First sign-in creates the owner account (username = Gmail address)
// and the UI then prompts once for a local fallback password.
// Offline: POST /api/v1/auth/login {email, password} against the
// Argon2id hash. Config is entered in Settings → Security (secret
// encrypted on device) with OPENSOLAR_GOOGLE_* env vars as fallback,
// and supports several redirect URIs — the one matching the address
// the UI was opened at is used per flow (docs/auth.md). Unconfigured =
// Google button hidden, everything else unchanged.

pub(super) fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

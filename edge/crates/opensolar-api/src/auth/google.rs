#[allow(unused_imports)]
use super::*;

pub(super) fn random_url_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    B64URL.encode(bytes)
}
pub(super) fn pkce_challenge(verifier: &str) -> String {
    use sha2::Digest;
    B64URL.encode(Sha256::digest(verifier.as_bytes()))
}
/// Builds the Google authorization URL for one flow (pure; unit-tested).
pub(super) fn google_authorize_url(
    cfg: &GoogleConfig,
    redirect_uri: &str,
    state: &str,
    nonce: &str,
    challenge: &str,
) -> String {
    format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&state={}&nonce={}&code_challenge={}&code_challenge_method=S256&prompt=select_account",
        url_encode(&cfg.client_id),
        url_encode(redirect_uri),
        url_encode("openid email"),
        url_encode(state),
        url_encode(nonce),
        url_encode(challenge),
    )
}
/// Validates tokeninfo claims for our client (pure; unit-tested).
/// Returns (email, sub) on success.
pub(super) fn validate_google_claims(
    claims: &serde_json::Value,
    client_id: &str,
    expected_nonce: &str,
    now_ts: i64,
) -> Result<(String, String)> {
    let get = |k: &str| claims.get(k).and_then(|v| v.as_str()).unwrap_or("");
    if get("aud") != client_id {
        return Err(anyhow!("Google ID token audience mismatch"));
    }
    if !matches!(
        get("iss"),
        "accounts.google.com" | "https://accounts.google.com"
    ) {
        return Err(anyhow!("Google ID token issuer mismatch"));
    }
    let exp: i64 = get("exp").parse().unwrap_or(0);
    if exp <= now_ts {
        return Err(anyhow!("Google ID token expired"));
    }
    if get("nonce") != expected_nonce {
        return Err(anyhow!("Google ID token nonce mismatch"));
    }
    let email_verified = claims
        .get("email_verified")
        .map(|v| v.as_bool().unwrap_or_else(|| v.as_str() == Some("true")))
        .unwrap_or(false);
    if !email_verified {
        return Err(anyhow!("Google account email is not verified"));
    }
    let email = get("email").trim().to_ascii_lowercase();
    let sub = get("sub").trim().to_string();
    if email.is_empty() || !email.contains('@') || sub.is_empty() {
        return Err(anyhow!("Google ID token missing email/sub"));
    }
    Ok((email, sub))
}
pub(super) fn google_error_redirect(message: &str) -> Response {
    (
        StatusCode::FOUND,
        [(
            header::LOCATION,
            format!("/?auth_error={}", url_encode(message)),
        )],
    )
        .into_response()
}
pub async fn get_google_start(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    // Public endpoint: bound sign-in starts per IP and globally so a
    // flood cannot fill the pending-flow map (Phase 0.1, audit 1.9).
    let ip_key = format!("ip-google:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:google-start"];
    if let Err(retry_after) = state.auth.rate_limiter.check_attempt(
        &keys,
        GOOGLE_START_MAX_PER_MIN,
        StdDuration::from_secs(60),
    ) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many Google sign-in attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }
    let Some(cfg) = state.auth.google_config().await else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "error": "Google sign-in is not configured on this daemon (Settings → Security, or see docs/auth.md)"
            })),
        )
            .into_response();
    };
    // Several redirect URIs may be configured (tailnet / localhost /
    // LAN): use the one matching the address this request came in on.
    let Some(redirect_uri) = cfg.select_redirect_uri(&headers) else {
        return google_error_redirect(
            "Google sign-in is not set up for this address — open the UI at a configured address, or add this address's redirect URI in Settings → Security (and in Google Cloud Console)",
        );
    };
    let flow_state = random_url_token();
    let nonce = random_url_token();
    let verifier = random_url_token();
    let challenge = pkce_challenge(&verifier);
    {
        let mut pending = state.auth.google_pending.lock().unwrap();
        let now = Utc::now().timestamp();
        if !google_pending_insert(
            &mut pending,
            flow_state.clone(),
            (
                nonce.clone(),
                verifier,
                redirect_uri.clone(),
                now + GOOGLE_PENDING_TTL_SECS,
            ),
            now,
        ) {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, "60")],
                Json(serde_json::json!({
                    "error": "Too many Google sign-in flows in progress. Retry in 60s.",
                    "retry_after_seconds": 60,
                })),
            )
                .into_response();
        }
    }
    (
        StatusCode::FOUND,
        [(
            header::LOCATION,
            google_authorize_url(&cfg, &redirect_uri, &flow_state, &nonce, &challenge),
        )],
    )
        .into_response()
}
#[derive(Deserialize)]
pub struct GoogleConfigRequest {
    pub client_id: String,
    /// Omit/blank to keep the previously saved secret.
    #[serde(default)]
    pub client_secret: Option<String>,
    /// One URI per entry (the UI sends its textarea lines split).
    #[serde(default)]
    pub redirect_uris: Vec<String>,
    #[serde(default)]
    pub allowed_email: Option<String>,
}
/// Settings → Security: read the Google config (never the secret).
/// Admin-gated like the TOTP routes: not in the public allowlist, so
/// `require_edge_auth` demands an owner credential (session, paired
/// device, or tailnet owner) — the single-admin RBAC used throughout.
pub async fn get_google_config(
    State(auth): State<crate::state::AuthState>,
) -> Response {
    Json(serde_json::json!(auth.0.google_config_info().await)).into_response()
}
/// Save the Google config from Settings; effective immediately.
pub async fn put_google_config(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<GoogleConfigRequest>,
) -> Response {
    // Accept comma/newline-joined entries too, not just one per element.
    let redirect_uris: Vec<String> = req
        .redirect_uris
        .iter()
        .flat_map(|entry| parse_redirect_uri_list(entry))
        .collect();
    match state
        .auth
        .save_google_config(
            &state.storage,
            &req.client_id,
            req.client_secret.as_deref(),
            &redirect_uris,
            req.allowed_email.as_deref(),
        )
        .await
    {
        Ok(info) => Json(serde_json::json!({"ok": true, "config": info})).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}
/// Clear the saved Google config (env fallback, if any, takes over).
pub async fn delete_google_config(State(state): State<Arc<SharedState>>) -> Response {
    match state.auth.clear_google_config(&state.storage).await {
        Ok(info) => Json(serde_json::json!({"ok": true, "config": info})).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}
#[derive(Deserialize)]
pub struct GoogleCallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}
pub async fn get_google_callback(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(q): Query<GoogleCallbackQuery>,
) -> Response {
    if let Some(err) = q.error.as_deref().filter(|e| !e.is_empty()) {
        return google_error_redirect(&format!("Google sign-in cancelled or failed ({err})"));
    }
    let (Some(code), Some(flow_state)) = (q.code, q.state) else {
        return google_error_redirect("Google sign-in callback missing code/state");
    };
    let Some(cfg) = state.auth.google_config().await else {
        return google_error_redirect("Google sign-in is not configured on this daemon");
    };
    let pending = state
        .auth
        .google_pending
        .lock()
        .unwrap()
        .remove(&flow_state);
    let Some((nonce, verifier, redirect_uri, exp)) = pending else {
        return google_error_redirect("Google sign-in session expired — try again");
    };
    if exp <= Utc::now().timestamp() {
        return google_error_redirect("Google sign-in session expired — try again");
    }
    // The redirect URI pinned at flow start must still be configured
    // (config may have been edited mid-flow), and when the callback
    // arrives on a *different configured* address than the flow started
    // on, refuse — a code minted for one origin must not be redeemed
    // through another. An unconfigured callback host (proxy rewriting
    // Host) is tolerated: state + PKCE still bind the flow.
    if !cfg.redirect_uris.contains(&redirect_uri) {
        return google_error_redirect(
            "Google sign-in redirect URI is no longer configured — try again",
        );
    }
    if let Some(callback_uri) = cfg.select_redirect_uri(&headers) {
        if callback_uri != redirect_uri {
            return google_error_redirect(
                "Google sign-in returned on a different address than it started — try again",
            );
        }
    }

    // Exchange the code (PKCE verifier proves this daemon started it).
    // Phase 1.2: shared client, per-request timeout.
    let http = opensolar_core::shared_http_client();
    let token_res = http
        .post("https://oauth2.googleapis.com/token")
        .timeout(StdDuration::from_secs(15))
        .form(&[
            ("code", code.as_str()),
            ("client_id", cfg.client_id.as_str()),
            ("client_secret", cfg.client_secret.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await;
    let token_body: serde_json::Value = match token_res {
        Ok(res) if res.status().is_success() => match res.json().await {
            Ok(v) => v,
            Err(e) => {
                return google_error_redirect(&format!("Google token response unreadable: {e}"))
            }
        },
        Ok(res) => {
            return google_error_redirect(&format!(
                "Google token exchange failed (HTTP {}) — check client secret and redirect URI",
                res.status()
            ))
        }
        Err(e) => {
            return google_error_redirect(&format!(
                "Could not reach Google (offline?): {e}. Use local sign-in instead."
            ))
        }
    };
    let Some(id_token) = token_body.get("id_token").and_then(|v| v.as_str()) else {
        return google_error_redirect("Google did not return an ID token");
    };
    // Validate signature/audience/expiry with Google, then our checks.
    let claims: serde_json::Value = match http
        .get("https://oauth2.googleapis.com/tokeninfo")
        .timeout(StdDuration::from_secs(15))
        .query(&[("id_token", id_token)])
        .send()
        .await
    {
        Ok(res) if res.status().is_success() => match res.json().await {
            Ok(v) => v,
            Err(e) => return google_error_redirect(&format!("Google validation unreadable: {e}")),
        },
        Ok(res) => {
            return google_error_redirect(&format!(
                "Google rejected the ID token (HTTP {})",
                res.status()
            ))
        }
        Err(e) => return google_error_redirect(&format!("Could not reach Google: {e}")),
    };
    let (email, sub) =
        match validate_google_claims(&claims, &cfg.client_id, &nonce, Utc::now().timestamp()) {
            Ok(v) => v,
            Err(e) => return google_error_redirect(&e.to_string()),
        };

    // First claim: only from LAN/tailnet, or when an allowlist email is
    // configured (then only that account can ever claim).
    let first_claim_allowed = cfg.allowed_email.is_some()
        || state.auth.is_local_request(peer, &headers)
        || EdgeAuthManager::is_tailnet_ip(peer.ip());
    let created = match state
        .auth
        .claim_or_verify_google_owner(&state.storage, &email, &sub, first_claim_allowed)
        .await
    {
        Ok(created) => created,
        Err(e) => return google_error_redirect(&e.to_string()),
    };
    if created {
        tracing::info!("Owner account created from first Google sign-in ({email})");
    }
    let needs_local_password = !state.auth.password_configured().await;
    match state.auth.issue_session_token() {
        Ok((token, _)) => {
            let cookie = format!(
                "{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age={SESSION_TTL_SECS}"
            );
            // Fragment carries the bearer token to the SPA (never sent to
            // a server or logged); the app stores it and strips the hash.
            let location = format!(
                "/?auth=google{}#osp_token={}",
                if needs_local_password {
                    "&set_local_password=1"
                } else {
                    ""
                },
                url_encode(&token)
            );
            (
                StatusCode::FOUND,
                [(header::LOCATION, location), (header::SET_COOKIE, cookie)],
            )
                .into_response()
        }
        Err(e) => google_error_redirect(&format!("Session issue failed: {e}")),
    }
}
#[derive(Deserialize)]
pub struct LocalPasswordRequest {
    pub password: String,
}
/// Sets the offline local fallback password. Authenticated only (the
/// session minted by Google sign-in, a paired device, or the current
/// password session) — this is the one-time prompt after first Google
/// sign-in, and the rotation path later. Rotates the session epoch like
/// any password set, so the response carries a fresh session.
pub async fn post_local_password(
    State(state): State<Arc<SharedState>>,
    headers: HeaderMap,
    Json(req): Json<LocalPasswordRequest>,
) -> Response {
    if !state.auth.is_request_authenticated(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "Sign in first (Google or local) to set the local password"})),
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
    build_session_response(&state.auth)
}

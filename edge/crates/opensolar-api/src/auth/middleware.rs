#[allow(unused_imports)]
use super::*;

pub(super) fn extract_token_from_headers(headers: &HeaderMap) -> Option<String> {
    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(bearer) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        {
            let trimmed = bearer.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    if let Some(tok) = headers
        .get("x-opensolar-token")
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(cookie_hdr) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        let prefix = format!("{SESSION_COOKIE_NAME}=");
        for part in cookie_hdr.split(';') {
            let trimmed = part.trim();
            if let Some(val) = trimmed.strip_prefix(&prefix) {
                let tok = val.trim();
                if !tok.is_empty() {
                    return Some(tok.to_string());
                }
            }
        }
    }
    // Browser WebSocket API cannot set custom Authorization headers and drops Secure cookies
    // on plain HTTP LANs; accept the Bearer token via the `Sec-WebSocket-Protocol` request header
    // (`opensolar.v1, opensolar-auth.<token>`) without ever exposing it in a URL query string.
    if let Some(ws_proto) = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
    {
        for proto in ws_proto.split(',') {
            if let Some(tok) = proto.trim().strip_prefix("opensolar-auth.") {
                let trimmed = tok.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}
/// Default-deny allowlist for `/api/` routes.
pub fn is_public_route(method: &Method, path: &str) -> bool {
    if *method == Method::OPTIONS {
        return true;
    }
    if !path.starts_with("/api/") {
        return true;
    }
    if *method == Method::POST {
        return matches!(
            path,
            "/api/v1/auth/setup"
                | "/api/v1/auth/login"
                | "/api/v1/auth/local-password"
                | "/api/v1/auth/logout"
                | "/api/v1/setup/claim"
        );
    }
    if *method == Method::GET || *method == Method::HEAD {
        // Panel firmware OTA files are public on the LAN: panels hold
        // no credentials, the manifest has no secrets, and the panel
        // verifies the RSA-3072 signature before flashing (OTA.md).
        if let Some(rest) = path.strip_prefix("/api/v1/firmware/") {
            if let Some((variant, file)) = rest.split_once('/') {
                return matches!(
                    variant,
                    "slint-p4" | "agc-p4" | "crowpanel-s3" | "crowpanel-s3-small"
                ) && matches!(file, "manifest.json" | "firmware.bin");
            }
            return false;
        }
        return matches!(
            path,
            "/api/v1/health"
                | "/api/v1/auth/status"
                | "/api/v1/auth/google/start"
                | "/api/v1/auth/google/callback"
                | "/api/v1/setup/state"
                | "/api/v1/setup/onboarding-qr.svg"
        );
    }
    false
}
/// Axum middleware enforcing Edge API authentication on all protected routes.
pub async fn require_edge_auth(
    State(state): State<Arc<SharedState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request<Body>,
    next: Next,
) -> Response {
    if state.auth.auth_disabled() || is_public_route(req.method(), req.uri().path()) {
        return next.run(req).await;
    }
    // Loopback read-only telemetry: the voice service / MCP server /
    // panel on this box read metrics without a provisioned token
    // (panel root-of-trust: a local process is already inside the
    // trust boundary). GET only, exact telemetry routes only —
    // settings and every write stay token-gated. Direct TCP peer
    // only; forwarded headers never count.
    if peer.ip().is_loopback()
        && *req.method() == Method::GET
        && matches!(
            req.uri().path(),
            "/api/v1/metrics"
                | "/api/v1/totals"
                | "/api/v1/history"
                | "/api/v1/forecast"
                | "/api/v1/alerts/events"
                | "/api/v1/sys/status"
        )
    {
        return next.run(req).await;
    }
    let presented = extract_token_from_headers(req.headers());
    // Device tokens are long-lived owner credentials: failed guesses get
    // the same exponential-backoff lockout as password login, per IP.
    if let Some(tok) = presented.as_deref().filter(|t| is_device_token(t)) {
        let ip_key = format!("ip:{}", state.auth.client_ip(peer, req.headers()));
        let keys = [ip_key.as_str(), "edge:device-token"];
        if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, retry_after.to_string())],
                Json(serde_json::json!({
                    "error": format!("Too many failed device-token attempts. Retry in {retry_after}s."),
                    "retry_after_seconds": retry_after,
                })),
            )
                .into_response();
        }
        if state.auth.verify_device_token(tok) {
            state.auth.rate_limiter.record_success(&keys);
            let _ = state
                .auth
                .note_device_token_use(Arc::clone(&state.storage), tok);
            return next.run(req).await;
        }
        state.auth.rate_limiter.record_failure(&keys);
        // Fall through to the generic 401 below (no oracle about which
        // credential type was wrong).
    } else if state.auth.is_request_authenticated(req.headers()) {
        return next.run(req).await;
    }
    // Tailnet identity (opt-in): no credential presented, peer on the
    // tailnet, and `tailscale whois` resolves it to the configured
    // owner login. Checked last so explicit credentials always win.
    if presented.is_none() && state.auth.tailnet_identity_configured() {
        let auth = Arc::clone(&state.auth);
        let peer_ip = peer.ip();
        let is_owner = tokio::task::spawn_blocking(move || auth.verify_tailnet_owner(peer_ip))
            .await
            .unwrap_or(false);
        if is_owner {
            return next.run(req).await;
        }
    }
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer realm=\"OpenSolarPi\"")],
        Json(serde_json::json!({
            "error": "Authentication required. Sign in via POST /api/v1/auth/login or provide Authorization: Bearer <token>.",
            "auth_required": true,
            "setup_required": state.auth.setup_required().await,
        })),
    )
        .into_response()
}

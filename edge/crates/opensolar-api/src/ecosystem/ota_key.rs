#[allow(unused_imports)]
use super::*;

/// An ML-DSA-87 OTA release-signing public key is 2,592 bytes = 5,184 hex
/// chars. Anything else is rejected so a typo can never brick OTA verification.
pub fn validate_ota_mldsa87_public_key_hex(key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.len() != MLDSA87_PUBLIC_KEY_HEX_CHARS || !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(
            "OTA public key must be 5184 hex characters (2592-byte ML-DSA-87 public key)"
                .to_string(),
        );
    }
    Ok(())
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotateOtaKeyBody {
    pub public_key_hex: String,
    /// Current admin password is required to re-authenticate OTA signing-key rotation.
    pub password: String,
    /// Required when TOTP 2FA is enabled for the Edge admin account.
    #[serde(default)]
    pub totp_code: Option<String>,
}
/// Dedicated OTA signing-key rotation. PUT /api/v1/config deliberately
/// forbids changing `appliance.ota_mldsa87_public_key_hex` (see
/// `validate_and_clamp_config`), so rotation goes through this endpoint
/// only — admin-authenticated, re-authenticated with the current admin
/// password (+ TOTP code when 2FA is enabled), rate-limited, validated, and
/// persisted to the same config store.
pub async fn post_sys_ota_rotate_key(
    State(state): State<Arc<SharedState>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Json(body): Json<RotateOtaKeyBody>,
) -> impl IntoResponse {
    let ip_key = format!("ip:{}", state.auth.client_ip(peer, &headers));
    let keys = [ip_key.as_str(), "edge:ota-key"];
    if let Err(retry_after) = state.auth.rate_limiter.check(&keys) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(axum::http::header::RETRY_AFTER, retry_after.to_string())],
            Json(serde_json::json!({
                "error": format!("Too many failed OTA key rotation attempts. Retry in {retry_after}s."),
                "retry_after_seconds": retry_after,
            })),
        )
            .into_response();
    }

    if !state.auth.verify_admin_password(&body.password).await {
        state.auth.rate_limiter.record_failure(&keys);
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "error": "Current admin password is required to rotate the OTA signing key"
            })),
        )
            .into_response();
    }

    if state.auth.totp_enabled().await {
        match body
            .totp_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(code) if state.auth.verify_totp_code(code).await => {}
            Some(_) => {
                state.auth.rate_limiter.record_failure(&keys);
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({ "error": "Invalid 2FA TOTP code" })),
                )
                    .into_response();
            }
            None => {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({
                        "error": "2FA TOTP code required to rotate OTA signing key",
                        "totp_required": true,
                    })),
                )
                    .into_response();
            }
        }
    }

    if let Err(e) = validate_ota_mldsa87_public_key_hex(&body.public_key_hex) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response();
    }
    state.auth.rate_limiter.record_success(&keys);
    let key = body.public_key_hex.trim().to_lowercase();
    let fingerprint = key.chars().take(8).collect::<String>();
    {
        let _w = state.config.lock_writes().await;
        let (_, candidate) = state
            .config
            .candidate(|c| c.appliance.ota_mldsa87_public_key_hex = Some(key));
        if let Err(e) = state.storage.save_config_async(candidate.clone()).await {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": e.to_string() })),
            )
                .into_response();
        }
        state.config.store(candidate);
    }
    Json(serde_json::json!({
        "ok": true,
        "fingerprint": fingerprint,
        "message": format!(
            "OTA signing key rotated (fingerprint {fingerprint}…). Future OTA releases must be signed with the new key."
        ),
    }))
    .into_response()
}

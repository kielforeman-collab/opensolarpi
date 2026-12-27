#[allow(unused_imports)]
use super::*;

/// Strict CORS policy replacing `CorsLayer::permissive()`.
pub fn build_cors_layer() -> CorsLayer {
    let extra_origins: Arc<Vec<String>> = Arc::new(
        std::env::var("OPENSOLAR_CORS_ORIGINS")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().trim_end_matches('/').to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect(),
    );

    let origin_predicate = AllowOrigin::predicate(move |origin: &HeaderValue, _req_parts| {
        let Ok(raw) = origin.to_str() else {
            return false;
        };
        let norm = raw.trim().trim_end_matches('/').to_ascii_lowercase();
        if extra_origins.iter().any(|allowed| allowed == &norm) {
            return true;
        }
        is_allowed_default_origin(&norm)
    });

    CorsLayer::new()
        .allow_origin(origin_predicate)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::ACCEPT,
            HeaderName::from_static("x-opensolar-token"),
        ])
        .allow_credentials(true)
}
pub(super) fn is_allowed_default_origin(norm: &str) -> bool {
    if matches!(
        norm,
        "http://localhost"
            | "https://localhost"
            | "capacitor://localhost"
            | "http://127.0.0.1"
            | "http://opensolar.local"
    ) || norm.starts_with("http://localhost:")
        || norm.starts_with("http://127.0.0.1:")
        || norm.starts_with("http://opensolar.local:")
    {
        return true;
    }
    // Phase 1: the onboarding QR carries the Pi's LAN IP as well as
    // opensolar.local, and the typed-code fallback is used from a browser
    // opened at that LAN IP — so a plain-http origin on a loopback or
    // RFC1918-private address is allowed too. This does not weaken the
    // auth model: any host on the LAN can already call the API directly
    // (CORS only constrains browsers), and the claim/setup endpoints still
    // require the claim code / bootstrap token / LAN-only checks.
    if let Some(hostport) = norm.strip_prefix("http://") {
        let host = hostport.split(':').next().unwrap_or("");
        if let Ok(ip) = host.parse::<IpAddr>() {
            return is_loopback_or_private_ip(ip);
        }
    }
    false
}

#[allow(unused_imports)]
use super::*;

/// The single owner account created by the first Google sign-in.
#[derive(Debug, Clone)]
pub struct OwnerAccount {
    pub email: String,
    pub google_sub: String,
}
/// Where the effective Google config came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GoogleConfigSource {
    /// Saved in Settings → Security, stored on device (secret encrypted).
    Stored,
    /// `OPENSOLAR_GOOGLE_*` environment variables (fallback).
    Env,
}
/// Google OIDC client configuration. Entered in Settings → Security
/// (stored on device, secret encrypted at rest) or via the
/// `OPENSOLAR_GOOGLE_*` env vars as a fallback — the secret is never
/// committed, invented, returned to a client, or logged; the owner
/// creates the client in Google Cloud Console (see docs/auth.md).
/// Multiple redirect URIs are supported (tailnet hostname, localhost,
/// LAN): the flow picks the one matching the address the user opened
/// the UI at, and every URI must also be registered in Google Cloud.
#[derive(Debug, Clone)]
pub struct GoogleConfig {
    pub client_id: String,
    pub client_secret: String,
    pub redirect_uris: Vec<String>,
    /// Optional allowlist: when set, only this Gmail may claim/sign in.
    pub allowed_email: Option<String>,
    pub source: GoogleConfigSource,
}
/// On-disk form of the GUI-saved config. The secret rides inside as an
/// AES-256-GCM envelope so config + secret persist in one KV write.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct StoredGoogleConfig {
    pub(super) client_id: String,
    pub(super) client_secret_enc: String,
    pub(super) redirect_uris: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) allowed_email: Option<String>,
}
/// Public view of the Google config for Settings. Never carries the
/// client secret — only whether one is set.
#[derive(Debug, Clone, Serialize)]
pub struct GoogleConfigInfo {
    pub configured: bool,
    /// "stored" (Settings) or "env" (fallback); null when unconfigured.
    pub source: Option<GoogleConfigSource>,
    pub client_id: Option<String>,
    pub redirect_uris: Vec<String>,
    pub allowed_email: Option<String>,
    pub client_secret_configured: bool,
    /// True when `OPENSOLAR_GOOGLE_*` env vars also provide a config
    /// (the fallback a deleted saved config reverts to).
    pub env_configured: bool,
}
/// Split a redirect-URI list from env or the Settings textarea: entries
/// separated by commas, semicolons, or newlines; trimmed, de-duplicated,
/// order preserved.
pub(super) fn parse_redirect_uri_list(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split([',', ';', '\n', '\r']) {
        let uri = part.trim().to_string();
        if !uri.is_empty() && !out.contains(&uri) {
            out.push(uri);
        }
    }
    out
}
/// Parsed pieces of a redirect URI / origin we care about.
pub(super) struct UriParts {
    pub(super) scheme: String,
    /// Lowercased host, brackets kept for IPv6.
    pub(super) host: String,
    /// Explicit port, if any.
    pub(super) port: Option<u16>,
    pub(super) path: String,
}
impl UriParts {
    /// `scheme://host[:port]` with default ports dropped, for matching.
    pub(super) fn origin(&self) -> String {
        match self.port {
            Some(port)
                if !(self.scheme == "https" && port == 443)
                    && !(self.scheme == "http" && port == 80) =>
            {
                format!("{}://{}:{}", self.scheme, self.host, port)
            }
            _ => format!("{}://{}", self.scheme, self.host),
        }
    }

    /// `host[:port]` with default ports dropped, for matching when the
    /// scheme differs (TLS-terminating proxy in front of the daemon).
    pub(super) fn hostport(&self) -> String {
        match self.port {
            Some(port)
                if !(self.scheme == "https" && port == 443)
                    && !(self.scheme == "http" && port == 80) =>
            {
                format!("{}:{}", self.host, port)
            }
            _ => self.host.clone(),
        }
    }
}
/// Minimal absolute-URI parse (no new dependency): scheme, host, port,
/// path. Rejects userinfo, fragments, and whitespace — none belong in a
/// redirect URI.
pub(super) fn parse_uri_parts(uri: &str) -> Option<UriParts> {
    let uri = uri.trim();
    if uri.is_empty() || uri.chars().any(|c| c.is_whitespace() || c == '#') {
        return None;
    }
    let (scheme, rest) = uri.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let (authority, path) = match rest.split_once('/') {
        Some((a, p)) => (a, format!("/{p}")),
        None => (rest, String::new()),
    };
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let (host, port) = if let Some(rest6) = authority.strip_prefix('[') {
        let (h, tail) = rest6.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => Some(p.parse::<u16>().ok()?),
            None if tail.is_empty() => None,
            None => return None,
        };
        (format!("[{}]", h.to_ascii_lowercase()), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h.to_ascii_lowercase(), Some(p.parse::<u16>().ok()?))
    } else {
        (authority.to_ascii_lowercase(), None)
    };
    if host.is_empty() {
        return None;
    }
    // Path may carry a query in an Origin/Referer; a redirect URI's may not.
    let path = path.split('?').next().unwrap_or("").to_string();
    Some(UriParts {
        scheme,
        host,
        port,
        path,
    })
}
/// True when plain HTTP is acceptable for this host: loopback, private /
/// link-local LAN addresses, mDNS `.local`, tailnet `.ts.net`, or a bare
/// LAN hostname. Google itself only accepts http for localhost, but the
/// daemon does not second-guess an explicitly configured LAN/tailnet
/// entry — Google's console is the authority there.
pub(super) fn http_host_allowed(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare == "localhost" || bare.ends_with(".local") || bare.ends_with(".ts.net") {
        return true;
    }
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return is_loopback_or_private_ip(ip);
    }
    !bare.contains('.')
}
/// Validate one GUI-entered redirect URI. Env values are not run through
/// this (backward compatibility); only Settings input is.
pub(super) fn validate_redirect_uri(uri: &str) -> Result<String> {
    let uri = uri.trim().to_string();
    let parts = parse_uri_parts(&uri)
        .ok_or_else(|| anyhow!("Redirect URI {uri:?} is not a valid http(s) URL"))?;
    if parts.path != GOOGLE_CALLBACK_PATH {
        return Err(anyhow!(
            "Redirect URI must end with {GOOGLE_CALLBACK_PATH} (got {uri:?})"
        ));
    }
    if parts.scheme == "http" && !http_host_allowed(&parts.host) {
        return Err(anyhow!(
            "Plain-http redirect URIs are only accepted for localhost, LAN, .local or tailnet hosts (got {uri:?}) — use https"
        ));
    }
    Ok(uri)
}
/// Validate Settings input into the fields to persist (secret handled by
/// the caller, which knows whether an existing one is being kept).
pub(super) fn validate_google_config_input(
    client_id: &str,
    redirect_uris: &[String],
    allowed_email: Option<&str>,
) -> Result<(String, Vec<String>, Option<String>)> {
    let client_id = client_id.trim().to_string();
    if client_id.is_empty() || client_id.len() > 512 || client_id.chars().any(char::is_whitespace) {
        return Err(anyhow!("Google client ID is required (no spaces)"));
    }
    if redirect_uris.is_empty() || redirect_uris.len() > 10 {
        return Err(anyhow!(
            "Enter between 1 and 10 redirect URIs (one per line)"
        ));
    }
    let mut uris: Vec<String> = Vec::new();
    for uri in redirect_uris {
        let uri = validate_redirect_uri(uri)?;
        if !uris.contains(&uri) {
            uris.push(uri);
        }
    }
    let allowed_email = match allowed_email.map(str::trim).filter(|e| !e.is_empty()) {
        Some(email) => {
            let email = email.to_ascii_lowercase();
            if !email.contains('@') || email.chars().any(char::is_whitespace) {
                return Err(anyhow!("Allowed email {email:?} is not an email address"));
            }
            Some(email)
        }
        None => None,
    };
    Ok((client_id, uris, allowed_email))
}
impl GoogleConfig {
    pub(super) fn from_env() -> Option<Self> {
        let get = |k: &str| {
            std::env::var(k)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        Self::from_env_values(
            get("OPENSOLAR_GOOGLE_CLIENT_ID"),
            get("OPENSOLAR_GOOGLE_CLIENT_SECRET"),
            get("OPENSOLAR_GOOGLE_REDIRECT_URI"),
            get("OPENSOLAR_GOOGLE_REDIRECT_URIS"),
            get("OPENSOLAR_GOOGLE_ALLOWED_EMAIL"),
        )
    }

    /// Env parsing, split out for tests. `OPENSOLAR_GOOGLE_REDIRECT_URIS`
    /// (comma/semicolon/newline separated) is the multi-URI form; the
    /// original single `OPENSOLAR_GOOGLE_REDIRECT_URI` still works and is
    /// merged in when both are set.
    pub(super) fn from_env_values(
        client_id: Option<String>,
        client_secret: Option<String>,
        redirect_uri: Option<String>,
        redirect_uris: Option<String>,
        allowed_email: Option<String>,
    ) -> Option<Self> {
        let mut uris = redirect_uris
            .as_deref()
            .map(parse_redirect_uri_list)
            .unwrap_or_default();
        if let Some(single) = redirect_uri.as_deref() {
            for uri in parse_redirect_uri_list(single) {
                if !uris.contains(&uri) {
                    uris.push(uri);
                }
            }
        }
        match (client_id, client_secret) {
            (Some(client_id), Some(client_secret)) if !uris.is_empty() => Some(Self {
                client_id,
                client_secret,
                redirect_uris: uris,
                allowed_email: allowed_email.map(|e| e.to_ascii_lowercase()),
                source: GoogleConfigSource::Env,
            }),
            (None, None) if uris.is_empty() => None,
            _ => {
                tracing::warn!(
                    "Google sign-in partially configured in env: set OPENSOLAR_GOOGLE_CLIENT_ID, OPENSOLAR_GOOGLE_CLIENT_SECRET and OPENSOLAR_GOOGLE_REDIRECT_URI (or OPENSOLAR_GOOGLE_REDIRECT_URIS) together — env Google sign-in stays off"
                );
                None
            }
        }
    }

    /// Load the GUI-saved config, decrypting the secret. A malformed or
    /// undecryptable entry is logged (never the secret) and ignored, so
    /// the env fallback still applies.
    pub(super) fn load_stored(storage: &Storage, wrap_key: &[u8; 32]) -> Option<Self> {
        let raw = storage.load_kv(GOOGLE_CONFIG_KV_KEY).ok()??;
        if raw.trim().is_empty() {
            return None;
        }
        let stored: StoredGoogleConfig = match serde_json::from_str(&raw) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("Stored Google sign-in config is unreadable, ignoring it: {e}");
                return None;
            }
        };
        let client_secret = match decrypt_secret_at_rest(wrap_key, &stored.client_secret_enc) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(
                    "Stored Google client secret failed to decrypt, ignoring saved config: {e}"
                );
                return None;
            }
        };
        if stored.client_id.trim().is_empty() || stored.redirect_uris.is_empty() {
            tracing::warn!("Stored Google sign-in config is incomplete, ignoring it");
            return None;
        }
        Some(Self {
            client_id: stored.client_id,
            client_secret,
            redirect_uris: stored.redirect_uris,
            allowed_email: stored.allowed_email,
            source: GoogleConfigSource::Stored,
        })
    }

    pub(super) fn info(&self, env_configured: bool) -> GoogleConfigInfo {
        GoogleConfigInfo {
            configured: true,
            source: Some(self.source),
            client_id: Some(self.client_id.clone()),
            redirect_uris: self.redirect_uris.clone(),
            allowed_email: self.allowed_email.clone(),
            client_secret_configured: !self.client_secret.is_empty(),
            env_configured,
        }
    }

    /// Pick the redirect URI for a flow starting from this request: the
    /// configured URI whose origin matches the request's Origin/Referer,
    /// else one whose host:port matches the Host (or X-Forwarded-Host)
    /// header — the TLS-terminating-proxy case, where the scheme the
    /// daemon sees differs from the browser's. Header values only ever
    /// *select among* the configured list, never introduce a new URI, so
    /// spoofing them cannot redirect a code anywhere unconfigured. With
    /// a single configured URI it is used unconditionally (the original
    /// behaviour); with several and no match, `None` — the caller errors
    /// clearly instead of sending the user to a Google mismatch page.
    pub(super) fn select_redirect_uri(&self, headers: &HeaderMap) -> Option<String> {
        let header = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
        };
        // Candidate origins from Origin, then Referer.
        let mut origins: Vec<String> = Vec::new();
        for raw in [header("origin"), header("referer")].into_iter().flatten() {
            if let Some(parts) = parse_uri_parts(&raw) {
                origins.push(parts.origin());
            }
        }
        // Candidate host:ports from Host / X-Forwarded-Host, combined
        // with X-Forwarded-Proto when present for an origin candidate.
        let mut hostports: Vec<String> = Vec::new();
        for raw in [header("host"), header("x-forwarded-host")]
            .into_iter()
            .flatten()
        {
            // X-Forwarded-Host may be a comma list; the first is the client-facing one.
            let host = raw.split(',').next().unwrap_or("").trim();
            if let Some(parts) = parse_uri_parts(&format!("https://{host}")) {
                hostports.push(parts.hostport());
                if let Some(proto) = header("x-forwarded-proto") {
                    let proto = proto
                        .split(',')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    if proto == "http" || proto == "https" {
                        if let Some(p) = parse_uri_parts(&format!("{proto}://{host}")) {
                            origins.push(p.origin());
                        }
                    }
                }
            }
        }
        let parsed: Vec<(&String, UriParts)> = self
            .redirect_uris
            .iter()
            .filter_map(|uri| parse_uri_parts(uri).map(|p| (uri, p)))
            .collect();
        for origin in &origins {
            if let Some((uri, _)) = parsed.iter().find(|(_, p)| &p.origin() == origin) {
                return Some((*uri).clone());
            }
        }
        for hostport in &hostports {
            if let Some((uri, _)) = parsed.iter().find(|(_, p)| &p.hostport() == hostport) {
                return Some((*uri).clone());
            }
        }
        if self.redirect_uris.len() == 1 {
            return self.redirect_uris.first().cloned();
        }
        None
    }
}

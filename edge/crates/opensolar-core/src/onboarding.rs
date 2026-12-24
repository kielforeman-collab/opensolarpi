//! Versioned first-boot onboarding QR payload — the single source of truth
//! for the setup link shared by the Pi (egui/Slint/web first-run
//! screens), the phone app, and the PWA.
//!
//! Canonical shape (Phase 1 #3; plain-link form since the Dec 7 phone
//! test showed a custom `osp://` scheme scans as "app not found" on a
//! phone with no app installed):
//! ```text
//! http://<lan-ip>:<serving-port>/setup?v=1&host=opensolar.local&ip=<lan-ip>
//!     &site=<site-id>&pub=<ed25519 device key>&claim=OSP-XXXX-XXXX
//!     &exp=<unix-expiry>
//! ```
//! A phone camera opens that as a plain web link: the daemon serves the
//! PWA setup screen at `/setup`, which reads the same parameters and
//! drives the claim. The URL authority is the LAN IP when known (mDNS
//! does not resolve everywhere, notably Android Chrome), else the mDNS
//! host. [`OnboardingPayload::parse`] still accepts the legacy
//! `osp://onboard?...` form so older printed/screenshotted codes and
//! the phone app's in-app scanner keep working.
//!
//! LAN-first: the phone reaches the Pi at `host` (mDNS, `opensolar.local`)
//! with `ip` as the fallback when mDNS does not resolve (notably Android
//! Chrome). `pub` is the Pi's persistent Ed25519 device key so the phone
//! can pin the Pi it scanned; `claim` is the single-use 8-char claim code
//! (see [`normalize_claim_code`]); `exp` bounds the payload's lifetime —
//! the QR is re-rendered with a fresh expiry while the site is unclaimed,
//! so a photographed QR stops working shortly after it leaves the screen.
//!
//! This module is deliberately dependency-light (std + chrono + serde) so
//! every crate can use it. QR rendering lives in `opensolar-core`
//! (`identity::render_qr_svg`), which encodes the URI from [`OnboardingPayload::to_uri`].

use chrono::Utc;
use serde::{Deserialize, Serialize};

/// Current onboarding payload version. Parsers must reject anything else.
pub const ONBOARDING_PAYLOAD_VERSION: u32 = 1;

/// How long a rendered onboarding QR payload stays valid (seconds).
/// The first-run screen re-renders with a fresh expiry; a stale QR is
/// rejected by [`OnboardingPayload::parse`] even if the claim code inside
/// is still current.
pub const ONBOARDING_PAYLOAD_TTL_SECS: i64 = 900;

/// Legacy custom-scheme prefix for the onboarding payload. No longer
/// emitted (a phone without the app scans it as "app not found");
/// [`OnboardingPayload::parse`] still accepts it.
pub const ONBOARDING_LEGACY_URI_SCHEME: &str = "osp://onboard";

/// Default port the daemon serves the PWA on. The QR link must carry
/// the daemon's *actual* serving port (see
/// [`OnboardingPayload::with_port`]) — this is only the fallback for
/// payloads that do not name one (legacy `osp://` codes, defaults).
pub const ONBOARDING_SETUP_PORT: u16 = 8080;

/// Path of the daemon-served setup screen the QR link opens.
pub const ONBOARDING_SETUP_PATH: &str = "/setup";

/// The Crockford-style alphabet used by claim codes (no 0/O/1/I; L is allowed).
pub const CLAIM_CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

/// Normalizes a claim code as typed or scanned: strips spaces/dashes,
/// uppercases, and accepts either the bare 8 characters (`XXXXYYYY`) or
/// the full `OSP-XXXX-YYYY` form. Returns the canonical `OSP-XXXX-YYYY`
/// form, or an error when the shape is wrong.
pub fn normalize_claim_code(input: &str) -> Result<String, String> {
    let compact: String = input
        .trim()
        .chars()
        .filter(|c| *c != '-' && *c != ' ' && *c != '_')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let bare = compact.strip_prefix("OSP").unwrap_or(&compact);
    if bare.len() != 8 {
        return Err(format!(
            "claim code must be 8 characters (got {})",
            bare.len()
        ));
    }
    if !bare.bytes().all(|b| CLAIM_CODE_ALPHABET.contains(&b)) {
        return Err("claim code uses only 2-9 and A-Z except I and O".into());
    }
    Ok(format!("OSP-{}-{}", &bare[..4], &bare[4..]))
}

/// True when `input` is a well-formed claim code in either accepted form.
pub fn is_valid_claim_code(input: &str) -> bool {
    normalize_claim_code(input).is_ok()
}

/// Percent-encode a query value (RFC 3986 unreserved set left as-is).
fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Percent-decode a query value (`+` is a literal plus here, not a space —
/// our encoder never emits `+` for spaces).
fn percent_decode(value: &str) -> Result<String, String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err("truncated % escape in onboarding payload".into());
                }
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                    .map_err(|_| "invalid % escape in onboarding payload".to_string())?;
                let byte = u8::from_str_radix(hex, 16)
                    .map_err(|_| "invalid % escape in onboarding payload".to_string())?;
                out.push(byte);
                i += 3;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| "onboarding payload is not valid UTF-8".into())
}

/// The versioned onboarding payload carried by the first-boot QR code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardingPayload {
    /// Payload version (`v=`); must be [`ONBOARDING_PAYLOAD_VERSION`].
    pub version: u32,
    /// mDNS hostname of the Pi, e.g. `opensolar.local`.
    pub host: String,
    /// LAN IPv4 address of the Pi (fallback when mDNS does not resolve).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip: Option<String>,
    /// Site id (`config.site_id`).
    pub site_id: String,
    /// Human-readable site name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_name: Option<String>,
    /// Pi device public key (`ed25519:<base64>`).
    pub device_public_key: String,
    /// Single-use claim code (`OSP-XXXX-XXXX`).
    pub claim_code: String,
    /// Unix expiry of this rendered payload.
    pub exp: i64,
    /// Port the daemon is actually serving on; the QR link authority
    /// uses it. Defaults to [`ONBOARDING_SETUP_PORT`] for payloads
    /// that predate the field.
    #[serde(default = "default_setup_port")]
    pub port: u16,
}

fn default_setup_port() -> u16 {
    ONBOARDING_SETUP_PORT
}

impl OnboardingPayload {
    /// Builds a payload that expires `ttl_secs` from now (defaults to
    /// [`ONBOARDING_PAYLOAD_TTL_SECS`] when `ttl_secs` is `None`).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        host: impl Into<String>,
        ip: Option<String>,
        site_id: impl Into<String>,
        site_name: Option<String>,
        device_public_key: impl Into<String>,
        claim_code: impl Into<String>,
        ttl_secs: Option<i64>,
    ) -> Self {
        Self {
            version: ONBOARDING_PAYLOAD_VERSION,
            host: host.into(),
            ip,
            site_id: site_id.into(),
            site_name,
            device_public_key: device_public_key.into(),
            claim_code: claim_code.into(),
            exp: Utc::now().timestamp() + ttl_secs.unwrap_or(ONBOARDING_PAYLOAD_TTL_SECS),
            port: ONBOARDING_SETUP_PORT,
        }
    }

    /// Sets the daemon's actual serving port for the QR link. Port 0
    /// (unknown / not yet bound) keeps the default. Callers that know
    /// the bind address MUST pass it: a daemon on e.g. 18081 that
    /// renders an :8080 QR sends the phone to a dead port.
    pub fn with_port(mut self, port: u16) -> Self {
        if port != 0 {
            self.port = port;
        }
        self
    }

    /// Effective serving port (0 in a hand-built payload = default).
    pub fn serving_port(&self) -> u16 {
        if self.port == 0 {
            ONBOARDING_SETUP_PORT
        } else {
            self.port
        }
    }

    /// Serializes to the canonical plain web link
    /// `http://<ip-or-host>:<serving-port>/setup?...` a phone camera can open
    /// with no app installed. The pairing parameters are unchanged
    /// from the legacy `osp://onboard` form.
    pub fn to_uri(&self) -> String {
        let mut q = format!(
            "v={}&host={}&site={}&pub={}&claim={}&exp={}",
            self.version,
            percent_encode(&self.host),
            percent_encode(&self.site_id),
            percent_encode(&self.device_public_key),
            percent_encode(&self.claim_code),
            self.exp
        );
        if let Some(ip) = &self.ip {
            q.push_str(&format!("&ip={}", percent_encode(ip)));
        }
        if let Some(name) = &self.site_name {
            q.push_str(&format!("&name={}", percent_encode(name)));
        }
        // Non-default port also rides in the query so parsers that
        // only see the parameters (legacy form, typed fallback) still
        // reach the right port.
        if self.serving_port() != ONBOARDING_SETUP_PORT {
            q.push_str(&format!("&port={}", self.serving_port()));
        }
        // Authority: LAN IP when known (reachable even where mDNS is
        // not), else the mDNS host. Both stay in the query as well so
        // parsers keep the full reach-order information.
        let authority = self.ip.as_deref().unwrap_or(&self.host);
        format!(
            "http://{authority}:{}{ONBOARDING_SETUP_PATH}?{q}",
            self.serving_port()
        )
    }

    /// Parses and validates an onboarding payload: the canonical plain
    /// link `http://<ip-or-host>:<port>/setup?...` (any serving port), or the legacy
    /// `osp://onboard?...` form. Rejects unknown versions, malformed
    /// claim codes, missing required fields, and expired payloads.
    pub fn parse(uri: &str) -> Result<Self, String> {
        let (query, authority_port) = extract_query(uri)?;

        let mut get = |key: &str| -> Option<String> {
            query.split('&').find_map(|pair| {
                let (k, v) = pair.split_once('=')?;
                if k == key {
                    percent_decode(v).ok()
                } else {
                    None
                }
            })
        };
        let required = |key: &str, get: &mut dyn FnMut(&str) -> Option<String>| {
            get(key).ok_or_else(|| format!("onboarding payload is missing '{key}'"))
        };

        let version: u32 = required("v", &mut get)?
            .parse()
            .map_err(|_| "onboarding payload 'v' is not a number".to_string())?;
        if version != ONBOARDING_PAYLOAD_VERSION {
            return Err(format!(
                "unsupported onboarding payload version {version} (expected {ONBOARDING_PAYLOAD_VERSION})"
            ));
        }
        let host = required("host", &mut get)?;
        if host.trim().is_empty() {
            return Err("onboarding payload 'host' is empty".into());
        }
        let ip = get("ip");
        let site_id = required("site", &mut get)?;
        let site_name = get("name");
        let device_public_key = required("pub", &mut get)?;
        if !device_public_key.starts_with("ed25519:") {
            return Err("onboarding payload 'pub' must be an ed25519: public key".into());
        }
        let claim_code = normalize_claim_code(&required("claim", &mut get)?)
            .map_err(|e| format!("onboarding payload 'claim': {e}"))?;
        let exp: i64 = required("exp", &mut get)?
            .parse()
            .map_err(|_| "onboarding payload 'exp' is not a number".to_string())?;
        if exp <= Utc::now().timestamp() {
            return Err("onboarding payload has expired — rescan the QR code".into());
        }

        // Port: the link authority wins; `port=` (emitted for
        // non-default ports) covers the legacy form. A mismatch is a
        // tampered/confused payload — reject rather than guess.
        let query_port = match get("port") {
            Some(raw) => Some(
                raw.parse::<u16>()
                    .ok()
                    .filter(|p| *p != 0)
                    .ok_or_else(|| "onboarding payload 'port' is not a valid port".to_string())?,
            ),
            None => None,
        };
        let port = match (authority_port, query_port) {
            (Some(a), Some(q)) if a != q => {
                return Err("onboarding payload port mismatch".into());
            }
            (Some(a), _) => a,
            (None, Some(q)) => q,
            (None, None) => ONBOARDING_SETUP_PORT,
        };

        Ok(Self {
            version,
            host,
            ip,
            site_id,
            site_name,
            device_public_key,
            claim_code,
            exp,
            port,
        })
    }
}

/// Extracts the query string and the link-authority port (when the
/// plain-link form carries one), validating the envelope: legacy
/// `osp://onboard?...` (no authority port), or
/// `http://<authority>:<port>/setup?...` with a non-empty authority
/// and any valid serving port — the daemon is not always on 8080.
fn extract_query(uri: &str) -> Result<(&str, Option<u16>), String> {
    if let Some(rest) = uri.strip_prefix(ONBOARDING_LEGACY_URI_SCHEME) {
        return rest
            .strip_prefix('?')
            .map(|q| (q, None))
            .ok_or_else(|| "onboarding payload has no query string".to_string());
    }
    let (base, query) = uri
        .split_once('?')
        .ok_or_else(|| "onboarding payload has no query string".to_string())?;
    let authority = base
        .strip_prefix("http://")
        .and_then(|rest| rest.strip_suffix(ONBOARDING_SETUP_PATH));
    let parsed = authority.and_then(|rest| {
        let (host, port) = rest.rsplit_once(':')?;
        let port: u16 = port.parse().ok().filter(|p| *p != 0)?;
        // Host is a hostname / IPv4, or a bracketed IPv6 literal.
        let host_ok = !host.is_empty()
            && !host.contains(['/', '@'])
            && (!host.contains(':') || (host.starts_with('[') && host.ends_with(']')));
        host_ok.then_some(port)
    });
    match parsed {
        Some(port) => Ok((query, Some(port))),
        None => Err(format!(
            "onboarding payload must be http://<host>:<port>{ONBOARDING_SETUP_PATH}?... (or legacy {ONBOARDING_LEGACY_URI_SCHEME}?...)"
        )),
    }
}

/// Best-effort LAN IPv4 of this host: opens a UDP socket to a public
/// address (no packets are sent — `connect` only selects the source
/// address the kernel would use) and reads the local address back.
/// Returns `None` when offline / unroutable.
pub fn detect_lan_ip() -> Option<String> {
    use std::net::UdpSocket;
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let addr = sock.local_addr().ok()?;
    if addr.ip().is_loopback() || addr.ip().is_unspecified() {
        return None;
    }
    Some(addr.ip().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> OnboardingPayload {
        OnboardingPayload::new(
            "opensolar.local",
            Some("192.168.1.42".into()),
            "home-solar",
            Some("Home".into()),
            "ed25519:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            "OSP-2345-6789",
            Some(900),
        )
    }

    #[test]
    fn round_trip_uri_parse() {
        let p = sample();
        let uri = p.to_uri();
        // Plain web link a phone camera can open; authority is the LAN
        // IP when known, parameters unchanged.
        assert!(
            uri.starts_with("http://192.168.1.42:8080/setup?v=1&"),
            "unexpected payload link: {uri}"
        );
        let back = OnboardingPayload::parse(&uri).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn round_trip_without_optional_fields() {
        let p = OnboardingPayload::new(
            "opensolar.local",
            None,
            "site-1",
            None,
            "ed25519:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            "OSP-ABCD-EFGH",
            None,
        );
        // No LAN IP known: the mDNS host becomes the authority.
        assert!(p
            .to_uri()
            .starts_with("http://opensolar.local:8080/setup?v=1&"));
        let back = OnboardingPayload::parse(&p.to_uri()).unwrap();
        assert_eq!(back.ip, None);
        assert_eq!(back.site_name, None);
        assert_eq!(back.claim_code, "OSP-ABCD-EFGH");
    }

    #[test]
    fn non_default_serving_port_round_trips() {
        // Daemon serving on e.g. 18081: the QR must point there, not
        // at the 8080 default, and parsers must recover the port.
        let p = sample().with_port(18081);
        let uri = p.to_uri();
        assert!(
            uri.starts_with("http://192.168.1.42:18081/setup?v=1&"),
            "unexpected payload link: {uri}"
        );
        assert!(uri.contains("&port=18081"), "port param missing: {uri}");
        assert_eq!(OnboardingPayload::parse(&uri).unwrap(), p);
        // Legacy form keeps the port via the query parameter.
        let legacy = uri.replacen("http://192.168.1.42:18081/setup", "osp://onboard", 1);
        assert_eq!(OnboardingPayload::parse(&legacy).unwrap().port, 18081);
        // Port 0 = unknown: default stands, no port parameter emitted.
        let d = sample().with_port(0);
        assert_eq!(d.serving_port(), ONBOARDING_SETUP_PORT);
        assert!(!d.to_uri().contains("&port="));
        // Authority/query port mismatch and junk ports are rejected.
        assert!(OnboardingPayload::parse(&uri.replacen(":18081/", ":8080/", 1)).is_err());
        assert!(OnboardingPayload::parse(&uri.replacen(":18081/", ":0/", 1)).is_err());
        assert!(OnboardingPayload::parse(&uri.replacen(":18081/", ":99999/", 1)).is_err());
    }

    #[test]
    fn parse_still_accepts_legacy_osp_scheme() {
        let p = sample();
        let legacy = p
            .to_uri()
            .replacen("http://192.168.1.42:8080/setup", "osp://onboard", 1);
        assert_eq!(OnboardingPayload::parse(&legacy).unwrap(), p);
    }

    #[test]
    fn parse_rejects_bad_version_and_expired() {
        let p = sample();
        let uri_v2 = p.to_uri().replacen("v=1", "v=2", 1);
        assert!(OnboardingPayload::parse(&uri_v2)
            .unwrap_err()
            .contains("unsupported onboarding payload version 2"));

        let expired = OnboardingPayload {
            exp: Utc::now().timestamp() - 1,
            ..p.clone()
        };
        assert!(OnboardingPayload::parse(&expired.to_uri())
            .unwrap_err()
            .contains("expired"));
    }

    #[test]
    fn parse_rejects_wrong_scheme_missing_fields_and_bad_claim() {
        assert!(OnboardingPayload::parse("https://example.com/?v=1").is_err());
        assert!(OnboardingPayload::parse("http://192.168.1.42:8080/other?v=1").is_err());
        assert!(OnboardingPayload::parse("http://192.168.1.42/setup?v=1").is_err());
        assert!(OnboardingPayload::parse("osp://onboard?v=1&host=x").is_err());
        let mut p = sample();
        p.claim_code = "OSP-0000-0000".into();
        assert!(OnboardingPayload::parse(&p.to_uri()).is_err());
        p.claim_code = "OSP-1111-1111".into();
        assert!(OnboardingPayload::parse(&p.to_uri()).is_err());
        let mut p = sample();
        p.device_public_key = "rsa:AAAA".into();
        assert!(OnboardingPayload::parse(&p.to_uri())
            .unwrap_err()
            .contains("ed25519"));
    }

    #[test]
    fn claim_code_normalization_accepts_typed_forms() {
        assert_eq!(
            normalize_claim_code("osp-2345-6789").unwrap(),
            "OSP-2345-6789"
        );
        assert_eq!(normalize_claim_code("23456789").unwrap(), "OSP-2345-6789");
        assert_eq!(
            normalize_claim_code(" 2345 6789 ").unwrap(),
            "OSP-2345-6789"
        );
        assert!(normalize_claim_code("OSP-2345-678").is_err());
        assert!(normalize_claim_code("OSP-2345-678O").is_err());
        assert!(normalize_claim_code("OSP-2345-678I").is_err());
        assert!(is_valid_claim_code("ABCD-EFGH"));
        assert!(!is_valid_claim_code("nope"));
    }

    #[test]
    fn percent_round_trip_for_site_name_with_spaces() {
        let p = OnboardingPayload::new(
            "opensolar.local",
            None,
            "site-1",
            Some("Kiel's Cabin & Solar".into()),
            "ed25519:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            "OSP-2345-6789",
            Some(60),
        );
        let back = OnboardingPayload::parse(&p.to_uri()).unwrap();
        assert_eq!(back.site_name.as_deref(), Some("Kiel's Cabin & Solar"));
    }
}

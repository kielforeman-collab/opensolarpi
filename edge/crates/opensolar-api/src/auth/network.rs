#[allow(unused_imports)]
use super::*;

/// The one truthiness rule for `OPENSOLAR_DISABLE_AUTH` (Phase 0.1,
/// audit 1.4). Auth gating and the non-loopback bind guard MUST agree:
/// previously auth accepted `true`/`yes`/`on` while the bind guard only
/// recognised `1`, so `OPENSOLAR_DISABLE_AUTH=true` on `0.0.0.0` served
/// the whole API unauthenticated.
pub(crate) fn auth_disabled_value(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}
/// Shared `OPENSOLAR_DISABLE_AUTH` check — the only place the env var
/// is read, so every caller sees the same verdict.
pub(crate) fn auth_disabled_from_env() -> bool {
    std::env::var("OPENSOLAR_DISABLE_AUTH")
        .map(|v| auth_disabled_value(&v))
        .unwrap_or(false)
}
/// True when `bind` (`host:port`, as passed to `TcpListener::bind`) is
/// loopback-only: a loopback IP (127.0.0.0/8, ::1, IPv4-mapped forms)
/// or `localhost`. Anything unparseable is NOT loopback (fail closed).
pub(crate) fn bind_is_loopback(bind: &str) -> bool {
    let bind = bind.trim();
    if let Ok(addr) = bind.parse::<SocketAddr>() {
        return ip_is_loopback(addr.ip());
    }
    // host:port with a hostname (SocketAddr parse rejects those).
    let host = match bind.rsplit_once(':') {
        Some((host, _port)) => host.trim().trim_start_matches('[').trim_end_matches(']'),
        None => bind,
    };
    if host.eq_ignore_ascii_case("localhost") || host.eq_ignore_ascii_case("localhost.") {
        return true;
    }
    host.parse::<IpAddr>().map(ip_is_loopback).unwrap_or(false)
}
pub(super) fn ip_is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6
                    .to_ipv4_mapped()
                    .map(|v4| v4.is_loopback())
                    .unwrap_or(false)
        }
    }
}
/// The bind guard: auth disabled + non-loopback bind is refused, for
/// every truthy spelling of the env var.
pub(crate) fn auth_disabled_bind_refused(bind: &str, auth_disabled: bool) -> bool {
    auth_disabled && !bind_is_loopback(bind)
}

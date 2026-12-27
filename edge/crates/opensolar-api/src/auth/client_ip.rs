#[allow(unused_imports)]
use super::*;

pub(super) fn parse_trusted_proxies(env_name: &str) -> Vec<IpAddr> {
    std::env::var(env_name)
        .unwrap_or_default()
        .split(',')
        .filter_map(|s| s.trim().parse::<IpAddr>().ok())
        .collect()
}
/// Resolves the rate-limiting client IP.
/// `X-Forwarded-For` and `X-Real-IP` are ONLY trusted when the direct TCP peer IP is in
/// `trusted_proxies` (configured via `OPENSOLAR_TRUSTED_PROXIES`). Otherwise the direct peer
/// address is used so attackers cannot spoof forwarded headers to bypass rate limits or lock out victims.
pub(crate) fn resolve_client_ip(
    peer: SocketAddr,
    headers: &HeaderMap,
    trusted_proxies: &[IpAddr],
) -> String {
    let peer_ip = peer.ip();
    if trusted_proxies.contains(&peer_ip) {
        if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            // Walk right-to-left skipping trusted proxy hops to pick the client IP appended by our proxy
            let hops: Vec<&str> = xff
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            for hop in hops.iter().rev() {
                if let Ok(ip) = hop.parse::<IpAddr>() {
                    if !trusted_proxies.contains(&ip) {
                        return ip.to_string();
                    }
                }
            }
            if let Some(first) = hops.first() {
                return (*first).to_string();
            }
        }
        if let Some(xri) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
            let trimmed = xri.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    peer_ip.to_string()
}
/// True for loopback (127.0.0.0/8, ::1), RFC1918 private (10/8,
/// 172.16/12, 192.168/16) and link-local (169.254/16, fe80::/10)
/// addresses — i.e. "this machine or the local network", never the
/// public internet. Used to gate token-free first-boot setup.
pub(crate) fn is_loopback_or_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

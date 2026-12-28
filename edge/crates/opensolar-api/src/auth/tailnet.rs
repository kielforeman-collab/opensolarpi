#[allow(unused_imports)]
use super::*;

/// Runs `tailscale whois --json <ip>` and extracts the peer's login
/// name. `None` on any failure (CLI missing, peer unknown, parse error)
/// — callers fail closed.
pub(super) fn tailscale_whois_login(ip: IpAddr) -> Option<String> {
    // Hard deadline (audit-verification §3.7#3): a wedged tailscaled
    // must not hang the blocking-pool thread (and the auth request
    // behind it) forever. Callers already run this via spawn_blocking.
    let ip = ip.to_string();
    let output = opensolar_core::runtime::run_command_timeout(
        "tailscale",
        &["whois", "--json", &ip],
        std::time::Duration::from_secs(5),
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_tailscale_whois_login(&output.stdout)
}
/// Pure parse of `tailscale whois --json` output (separate for tests):
/// `{"Node": {...}, "UserProfile": {"LoginName": "owner@example.com"}}`.
pub(super) fn parse_tailscale_whois_login(stdout: &[u8]) -> Option<String> {
    let val: serde_json::Value = serde_json::from_slice(stdout).ok()?;
    val.get("UserProfile")?
        .get("LoginName")?
        .as_str()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

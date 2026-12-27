#[allow(unused_imports)]
use super::*;

/// Runs `tailscale whois --json <ip>` and extracts the peer's login
/// name. `None` on any failure (CLI missing, peer unknown, parse error)
/// — callers fail closed.
pub(super) fn tailscale_whois_login(ip: IpAddr) -> Option<String> {
    let output = std::process::Command::new("tailscale")
        .args(["whois", "--json", &ip.to_string()])
        .output()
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

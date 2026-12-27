#[allow(unused_imports)]
use super::*;

/// 1-click Tailscale / Headscale join helper using an ephemeral or reusable auth key.
pub fn connect_tailscale(
    auth_key: &str,
    login_server: Option<&str>,
    hostname: &str,
) -> ProviderActionResult {
    let mut args = vec![
        "up".to_string(),
        format!("--authkey={}", auth_key.trim()),
        format!("--hostname={hostname}"),
    ];
    if let Some(srv) = login_server.filter(|s| !s.trim().is_empty()) {
        args.push(format!("--login-server={}", srv.trim()));
    }
    let hint = format!(
        "sudo tailscale up --authkey=<YOUR_AUTH_KEY> --hostname={hostname}{}",
        login_server
            .filter(|s| !s.trim().is_empty())
            .map(|s| format!(" --login-server={s}"))
            .unwrap_or_default()
    );

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match opensolar_core::runtime::run_command_timeout(
        "tailscale",
        &arg_refs,
        std::time::Duration::from_secs(120),
    ) {
        Ok(out) if out.status.success() => ProviderActionResult {
            ok: true,
            message: "Joined Tailscale / Headscale Tailnet successfully.".into(),
            command_hint: Some(hint),
        },
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let kind = classify_tailscale_error(&err);
            let message = if kind == "permission" {
                format!("tailscale up returned non-zero status: {err}. {TAILSCALE_OPERATOR_HINT}")
            } else if kind == "tailnet_lock" {
                format!("tailscale up returned non-zero status: {err}. This tailnet has Tailnet Lock enabled — the node must be signed from a trusted signing node in the Admin Console; it cannot self-approve.")
            } else {
                format!("tailscale up returned non-zero status: {err}")
            };
            ProviderActionResult {
                ok: false,
                message,
                command_hint: Some(hint),
            }
        }
        Err(_) => ProviderActionResult {
            ok: false,
            message: "tailscale binary not found on this host. Install Tailscale on the Pi and run the command hint below.".into(),
            command_hint: Some(format!(
                "curl -fsSL https://tailscale.com/install.sh | sh && {hint}"
            )),
        },
    }
}

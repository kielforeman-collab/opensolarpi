use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TailscaleStatus {
    pub installed: bool,
    pub running: bool,
    pub ip_addresses: Vec<String>,
    pub dns_name: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudflareStatus {
    pub installed: bool,
    pub token_configured: bool,
    pub running: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderActionResult {
    pub ok: bool,
    pub message: String,
    pub command_hint: Option<String>,
}

/// Inspect Tailscale / Headscale mesh VPN state on the Raspberry Pi.
pub fn detect_tailscale_status() -> TailscaleStatus {
    let Ok(output) = Command::new("tailscale").args(["status", "--json"]).output() else {
        return TailscaleStatus {
            installed: false,
            running: false,
            ip_addresses: Vec::new(),
            dns_name: None,
            detail: "tailscale CLI not installed (install via curl -fsSL https://tailscale.com/install.sh | sh)".into(),
        };
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return TailscaleStatus {
            installed: true,
            running: false,
            ip_addresses: Vec::new(),
            dns_name: None,
            detail: if stderr.is_empty() {
                "Tailscale installed but not logged in".into()
            } else {
                stderr
            },
        };
    }

    let val: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    let backend_state = val
        .get("BackendState")
        .and_then(|v| v.as_str())
        .unwrap_or("Unknown");
    let ips: Vec<String> = val
        .get("TailscaleIPs")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let dns_name = val
        .get("Self")
        .and_then(|s| s.get("DNSName"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim_end_matches('.').to_string());

    TailscaleStatus {
        installed: true,
        running: backend_state == "Running",
        ip_addresses: ips,
        dns_name,
        detail: format!("BackendState: {backend_state}"),
    }
}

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

    match Command::new("tailscale").args(&args).output() {
        Ok(out) if out.status.success() => ProviderActionResult {
            ok: true,
            message: "Joined Tailscale / Headscale Tailnet successfully.".into(),
            command_hint: Some(hint),
        },
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            ProviderActionResult {
                ok: false,
                message: format!("tailscale up returned non-zero status: {err}"),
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

/// Inspect Cloudflare Tunnel (`cloudflared`) availability & saved token status.
pub fn detect_cloudflare_status(token_path: &Path) -> CloudflareStatus {
    let installed = Command::new("cloudflared")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let token_configured = token_path.exists();
    let running = Command::new("pgrep")
        .args(["-x", "cloudflared"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let detail = if running {
        "cloudflared tunnel daemon running".into()
    } else if installed && token_configured {
        "cloudflared installed & token saved (ready to start service)".into()
    } else if installed {
        "cloudflared installed; paste tunnel token to connect".into()
    } else {
        "cloudflared not installed on this host (install via Cloudflare APT repo or Docker sidecar)".into()
    };
    CloudflareStatus {
        installed,
        token_configured,
        running,
        detail,
    }
}

/// 1-click Cloudflare Tunnel setup: persists tunnel token (0600) and attempts to spawn or return systemd install hint.
pub fn configure_cloudflare_tunnel(token: &str, token_path: &Path) -> ProviderActionResult {
    let trimmed = token.trim();
    if trimmed.len() < 16 {
        return ProviderActionResult {
            ok: false,
            message: "Cloudflare Tunnel token looks too short.".into(),
            command_hint: None,
        };
    }

    if let Some(parent) = token_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::fs::write(token_path, trimmed) {
        return ProviderActionResult {
            ok: false,
            message: format!("Failed saving Cloudflare tunnel token: {e}"),
            command_hint: None,
        };
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(token_path, std::fs::Permissions::from_mode(0o600));
    }

    let hint = "sudo cloudflared service install <YOUR_TUNNEL_TOKEN>".to_string();

    // Try launching cloudflared if installed locally
    match Command::new("cloudflared")
        .args(["tunnel", "--no-autoupdate", "run", "--token", trimmed])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(_child) => ProviderActionResult {
            ok: true,
            message: "Cloudflare Tunnel token saved and cloudflared started.".into(),
            command_hint: Some(hint),
        },
        Err(_) => ProviderActionResult {
            ok: true,
            message: "Cloudflare Tunnel token saved locally. Install cloudflared on the Pi or enable the cloudflared Docker service to activate.".into(),
            command_hint: Some(hint),
        },
    }
}

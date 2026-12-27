//! Minimal daemon API client for the native app.
//!
//! Same endpoints and auth as the web app (`web/src/lib/api.ts` +
//! `web/src/lib/connection.ts`): the Edge admin Bearer token is sent as
//! `Authorization: Bearer <token>` on every call, exactly like the web
//! `apiFetch` wrapper. The token is persisted in
//! `~/.config/opensolarpi-egui/token` with 0600 permissions (the web app
//! keeps it in localStorage under `opensolarpi_edge_token_v1`).
//!
//! Read-only endpoints (metrics/history/totals/forecast) work without a
//! token; every write/settings endpoint requires admin auth and returns
//! 401 without one. This module never bypasses that.

use serde_json::Value;
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn config_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(|h| {
        std::path::PathBuf::from(h)
            .join(".config")
            .join("opensolarpi-egui")
    })
}

pub fn load_token() -> Option<String> {
    let path = config_dir()?.join("token");
    let raw = std::fs::read_to_string(path).ok()?;
    let t = raw.trim().to_string();
    if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

pub fn save_token(token: &str) {
    if let Some(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("token");
        let _ = std::fs::write(&path, token);
        #[cfg(unix)]
        {
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
    }
}

pub fn clear_token() {
    if let Some(dir) = config_dir() {
        let _ = std::fs::remove_file(dir.join("token"));
    }
}

pub fn load_theme() -> Option<String> {
    let path = config_dir()?.join("theme");
    let raw = std::fs::read_to_string(path).ok()?;
    let t = raw.trim().to_string();
    if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

pub fn save_theme(id: &str) {
    if let Some(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("theme"), id);
    }
}

/// Sounds master switch, persisted on this device (default off).
pub fn load_sounds_enabled() -> Option<bool> {
    let path = config_dir()?.join("sounds");
    let raw = std::fs::read_to_string(path).ok()?;
    match raw.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// Which GUI the native app shows on its home (power-flow) screen.
/// Persisted on this device in `gui-mode`; default LCARS — the
/// reworked mockup GUI is opt-in, switched in Settings → Appearance.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GuiMode {
    Lcars,
    Mockup,
}

impl GuiMode {
    pub fn id(self) -> &'static str {
        match self {
            GuiMode::Lcars => "lcars",
            GuiMode::Mockup => "mockup",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id.trim() {
            "mockup" => GuiMode::Mockup,
            _ => GuiMode::Lcars,
        }
    }
}

pub fn load_gui_mode() -> Option<GuiMode> {
    let path = config_dir()?.join("gui-mode");
    let raw = std::fs::read_to_string(path).ok()?;
    Some(GuiMode::from_id(raw.trim()))
}

pub fn save_gui_mode(mode: GuiMode) {
    if let Some(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("gui-mode"), mode.id());
    }
}

pub fn save_sounds_enabled(on: bool) {
    if let Some(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("sounds"), if on { "1" } else { "0" });
    }
}

/// First-run marker: written once the site is claimed, so the
/// first-run screen never reappears — even if the daemon is
/// unreachable on a later boot (the daemon's claimed state is still
/// authoritative while it answers; this only covers the unreachable
/// case). Removed only by an explicit factory reset / re-pair flow.
pub fn load_setup_done() -> bool {
    config_dir()
        .map(|d| d.join("setup-done"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| t.trim() == "1")
        .unwrap_or(false)
}

pub fn save_setup_done() {
    if let Some(dir) = config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("setup-done"), "1");
    }
}

#[derive(Clone)]
pub struct Api {
    pub base: String,
    pub token: Option<String>,
    /// Persistent agent (Phase 1.4): keep-alive connection pooling
    /// instead of top-level ureq::get/post building a fresh agent —
    /// and a fresh TCP/TLS handshake — for every call. Cloning Api
    /// shares the pool (ureq::Agent is an Arc inside).
    agent: ureq::Agent,
}

// Not every endpoint is wired to a button yet (HDMI live-switch,
// Wi-Fi provisioning, smart meter, spot tariffs, resample); the
// methods stay as the parity surface for the next pass.
#[allow(dead_code)]
impl Api {
    pub fn new(base: String, token: Option<String>) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(3))
            .build();
        Api { base, token, agent }
    }

    fn request(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let url = format!("{}{}", self.base, path);
        let mut req = match method {
            "GET" => self.agent.get(&url),
            "POST" => self.agent.post(&url),
            "PUT" => self.agent.put(&url),
            "DELETE" => self.agent.delete(&url),
            _ => return Err(format!("bad method {method}")),
        };
        if let Some(t) = &self.token {
            req = req.set("Authorization", &format!("Bearer {t}"));
        }
        let resp = if let Some(b) = body {
            req.set("Content-Type", "application/json")
                .timeout(Duration::from_secs(8))
                .send_json(b)
        } else {
            req.timeout(Duration::from_secs(8)).call()
        };
        match resp {
            Ok(r) => {
                let text = r.into_string().map_err(|e| e.to_string())?;
                if text.trim().is_empty() {
                    return Ok(Value::Null);
                }
                serde_json::from_str(&text).map_err(|e| e.to_string())
            }
            Err(ureq::Error::Status(code, r)) => {
                let msg = r
                    .into_string()
                    .ok()
                    .and_then(|t| {
                        serde_json::from_str::<Value>(&t)
                            .ok()
                            .and_then(|v| {
                                v.get("error")
                                    .and_then(|e| e.as_str())
                                    .map(|s| s.to_string())
                            })
                            .or(Some(t))
                    })
                    .unwrap_or_default();
                if code == 401 {
                    Err(format!("HTTP 401 — sign in as Edge Admin first: {msg}"))
                } else {
                    Err(format!("HTTP {code}: {msg}"))
                }
            }
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn get(&self, path: &str) -> Result<Value, String> {
        self.request("GET", path, None)
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Value, String> {
        self.request("POST", path, Some(body))
    }

    pub fn post_empty(&self, path: &str) -> Result<Value, String> {
        self.request("POST", path, Some(&Value::Object(Default::default())))
    }

    pub fn put(&self, path: &str, body: &Value) -> Result<Value, String> {
        self.request("PUT", path, Some(body))
    }

    pub fn delete(&self, path: &str) -> Result<Value, String> {
        self.request("DELETE", path, None)
    }

    // --- read-only telemetry (no token needed) ---
    pub fn metrics(&self) -> Option<Value> {
        self.get("/api/v1/metrics").ok()
    }

    pub fn history(&self, hours: i64, step: i64) -> Result<Value, String> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.get(&format!(
            "/api/v1/history?from={}&to={}&step={}",
            now - hours * 3600,
            now,
            step
        ))
    }

    pub fn totals(&self) -> Result<Value, String> {
        self.get("/api/v1/totals")
    }

    pub fn forecast(&self) -> Result<Value, String> {
        self.get("/api/v1/forecast")
    }

    pub fn health(&self) -> Result<Value, String> {
        self.get("/api/v1/health")
    }

    // --- config / settings (admin) ---
    pub fn config(&self) -> Result<Value, String> {
        self.get("/api/v1/config")
    }

    pub fn save_config(&self, cfg: &Value) -> Result<Value, String> {
        self.put("/api/v1/config", cfg)
    }

    pub fn offgrid_config(&self) -> Result<Value, String> {
        self.get("/api/v1/offgrid/config")
    }

    pub fn save_offgrid_config(&self, cfg: &Value) -> Result<Value, String> {
        self.put("/api/v1/offgrid/config", cfg)
    }

    pub fn offgrid_status(&self) -> Result<Value, String> {
        self.get("/api/v1/offgrid/status")
    }

    pub fn settings_list(&self) -> Result<Value, String> {
        self.get("/api/v1/settings")
    }

    pub fn settings_audit(&self) -> Result<Value, String> {
        self.get("/api/v1/settings/audit")
    }

    pub fn write_setting(
        &self,
        device_id: &str,
        setting_key: &str,
        value: f64,
        dry_run: bool,
    ) -> Result<Value, String> {
        self.post(
            "/api/v1/settings/write",
            &serde_json::json!({
                "device_id": device_id,
                "setting_key": setting_key,
                "value": value,
                "source": "pi-native",
                "dry_run": dry_run,
                "reason": "Pi native kiosk"
            }),
        )
    }

    pub fn profiles(&self) -> Result<Value, String> {
        self.get("/api/v1/profiles")
    }

    pub fn custom_profiles(&self) -> Result<Value, String> {
        self.get("/api/v1/profiles/custom")
    }

    pub fn delete_custom_profile(&self, id: &str) -> Result<Value, String> {
        let path = format!("/api/v1/profiles/custom/{}", url_encode(id));
        self.delete(&path)
    }

    pub fn validate_profile_yaml(&self, yaml: &str) -> Result<Value, String> {
        self.post(
            "/api/v1/profiles/validate-yaml",
            &serde_json::json!({ "yaml": yaml }),
        )
    }

    pub fn save_custom_profile_yaml(&self, yaml: &str) -> Result<Value, String> {
        self.post(
            "/api/v1/profiles/custom",
            &serde_json::json!({ "yaml": yaml }),
        )
    }

    pub fn sys_status(&self) -> Result<Value, String> {
        self.get("/api/v1/sys/status")
    }

    pub fn mqtt_bridge(&self) -> Result<String, String> {
        Ok(self
            .get("/api/v1/integrations/mqtt-bridge")?
            .get("mosquitto_bridge_conf")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string())
    }

    pub fn save_plugins(&self, plugins: &Value) -> Result<Value, String> {
        self.put("/api/v1/plugins/config", plugins)
    }

    pub fn rotate_ota_key(&self, public_key_hex: &str) -> Result<Value, String> {
        self.post(
            "/api/v1/sys/ota/key",
            &serde_json::json!({ "public_key_hex": public_key_hex }),
        )
    }

    pub fn rollback_ota(&self) -> Result<Value, String> {
        self.post_empty("/api/v1/sys/ota/rollback")
    }

    pub fn switch_hdmi(&self, mode: &str) -> Result<Value, String> {
        self.post("/api/v1/sys/hdmi", &serde_json::json!({ "mode": mode }))
    }

    pub fn provision_wifi(
        &self,
        ssid: &str,
        password: &str,
        country: &str,
    ) -> Result<Value, String> {
        self.post(
            "/api/v1/sys/wifi/provision",
            &serde_json::json!({ "ssid": ssid, "password": password, "country": country }),
        )
    }

    pub fn automations(&self) -> Result<Value, String> {
        self.get("/api/v1/automations")
    }

    pub fn update_automation(&self, id: &str, rule: &Value) -> Result<Value, String> {
        let mut r = rule.clone();
        if let Some(o) = r.as_object_mut() {
            o.insert("id".into(), Value::String(id.to_string()));
        }
        self.put(&format!("/api/v1/automations/{}", url_encode(id)), &r)
    }

    pub fn evaluate_automations(&self) -> Result<Value, String> {
        self.post_empty("/api/v1/automations/evaluate")
    }

    pub fn ags_command(&self, command: &str, fuel_units: Option<f64>) -> Result<Value, String> {
        self.post(
            "/api/v1/offgrid/ags/command",
            &serde_json::json!({ "command": command, "fuel_units": fuel_units }),
        )
    }

    pub fn load_override(&self, kind: &str, id: &str, mode: &str) -> Result<Value, String> {
        self.post(
            "/api/v1/offgrid/loads/override",
            &serde_json::json!({ "kind": kind, "id": id, "mode": mode }),
        )
    }

    pub fn ev_control(&self, mode: &str, amps: Option<f64>) -> Result<Value, String> {
        self.post(
            "/api/v1/plugins/ev-charger/control",
            &serde_json::json!({ "mode": mode, "amps": amps }),
        )
    }

    pub fn ev_status(&self) -> Result<Value, String> {
        self.get("/api/v1/plugins/ev-charger")
    }

    pub fn smart_meter(&self) -> Result<Value, String> {
        self.get("/api/v1/plugins/smart-meter")
    }

    pub fn spot_tariffs(&self) -> Result<Value, String> {
        self.get("/api/v1/plugins/spot-tariffs")
    }

    pub fn refresh_forecast(&self) -> Result<Value, String> {
        self.post_empty("/api/v1/forecast/refresh")
    }

    pub fn resample_totals(&self) -> Result<Value, String> {
        self.post_empty("/api/v1/totals/resample")
    }

    pub fn run_backup(&self, passphrase: &str) -> Result<Value, String> {
        self.post(
            "/api/v1/offgrid/backup/run",
            &serde_json::json!({ "passphrase": passphrase }),
        )
    }

    pub fn alert_events(&self) -> Result<Value, String> {
        self.get("/api/v1/alerts/events")
    }

    pub fn test_alert_channel(&self, channel: &Value) -> Result<Value, String> {
        self.post(
            "/api/v1/alerts/test",
            &serde_json::json!({ "channel": channel }),
        )
    }

    pub fn dispatch_local_alert(
        &self,
        channel: &str,
        severity: &str,
        message: &str,
    ) -> Result<Value, String> {
        self.post(
            "/api/v1/offgrid/alerts/dispatch",
            &serde_json::json!({ "channel": channel, "severity": severity, "message": message }),
        )
    }

    pub fn silence_beacon(&self) -> Result<Value, String> {
        self.post_empty("/api/v1/offgrid/alerts/silence")
    }

    pub fn remote_status(&self) -> Result<Value, String> {
        self.get("/api/v1/remote/status")
    }

    pub fn rotate_claim_code(&self) -> Result<Value, String> {
        self.post_empty("/api/v1/remote/pairing/rotate")
    }

    pub fn tailscale_connect(
        &self,
        auth_key: &str,
        login_server: Option<&str>,
    ) -> Result<Value, String> {
        self.post(
            "/api/v1/remote/tailscale/connect",
            &serde_json::json!({ "auth_key": auth_key, "login_server": login_server }),
        )
    }

    // --- First-run onboarding (Phase 1 #2 + 1b #3) ---
    // Daemon endpoints (landed in edge/ on this branch):
    // - GET /api/v1/setup/state -> {claimed, owner_exists,
    //   setup_required, site_id, site_name, claim_code?,
    //   onboarding_uri?} (`edge/.../setup.rs`)
    // - POST /api/v1/remote/tailscale/login/start {} and
    //   GET /api/v1/remote/tailscale/login/status ->
    //   {phase, login_url?, tailnet?, dns_name?, ip_addresses?,
    //   detail, error_kind?} (`edge/.../remote.rs`,
    //   `TailscaleLoginPhase`, snake_case)
    // Callers must still treat a 404 as "older daemon" and fall back
    // (see first_run::poll_setup / poll_tailscale).
    /// GET /api/v1/setup/state — claimed state + onboarding payload.
    pub fn setup_state(&self) -> Result<Value, String> {
        self.get("/api/v1/setup/state")
    }

    /// POST /api/v1/remote/tailscale/login/start — start one
    /// interactive Tailscale login (the process behind it must stay
    /// alive until approval; call once per login, never per poll).
    /// Body `{}` is fine: `login_server` / `force_reauth` default.
    pub fn tailscale_login_start(&self) -> Result<Value, String> {
        self.post_empty("/api/v1/remote/tailscale/login/start")
    }

    /// GET /api/v1/remote/tailscale/login/status — pollable login state.
    pub fn tailscale_login_status(&self) -> Result<Value, String> {
        self.get("/api/v1/remote/tailscale/login/status")
    }

    // --- Edge admin auth (same as web api.ts loginEdgeAdmin etc.) ---
    pub fn auth_status(&self) -> Result<Value, String> {
        self.get("/api/v1/auth/status")
    }

    pub fn login(&self, password: &str, totp_code: Option<&str>) -> Result<Value, String> {
        self.post(
            "/api/v1/auth/login",
            &serde_json::json!({ "password": password, "totp_code": totp_code }),
        )
    }

    pub fn logout(&self) -> Result<Value, String> {
        self.post_empty("/api/v1/auth/logout")
    }

    pub fn setup_totp(&self) -> Result<Value, String> {
        self.post_empty("/api/v1/auth/totp/setup")
    }

    pub fn enable_totp(&self, code: &str) -> Result<Value, String> {
        self.post(
            "/api/v1/auth/totp/enable",
            &serde_json::json!({ "code": code }),
        )
    }

    pub fn disable_totp(&self, password: &str) -> Result<Value, String> {
        self.post(
            "/api/v1/auth/disable",
            &serde_json::json!({ "password": password }),
        )
    }
}

pub(crate) fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

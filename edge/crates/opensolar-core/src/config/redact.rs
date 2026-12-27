#[allow(unused_imports)]
use super::*;

/// Sentinel returned by `GET /api/v1/config` for any configured secret field.
pub const REDACTED_SECRET: &str = "***";
pub(super) fn redact_opt(opt: &mut Option<String>) {
    if let Some(s) = opt.as_ref() {
        if !s.is_empty() {
            *opt = Some(REDACTED_SECRET.to_string());
        }
    }
}
pub(super) fn preserve_opt(incoming: &mut Option<String>, existing: &Option<String>) {
    if incoming.as_deref() == Some(REDACTED_SECRET) {
        *incoming = existing.clone();
    }
}
impl AppConfig {
    /// Returns a cloned copy of `AppConfig` with every password, API key, token, secret,
    /// and claim code replaced by `"***"` (never returning plaintext secret values).
    pub fn redacted(&self) -> Self {
        let mut out = self.clone();
        redact_opt(&mut out.mqtt.password);
        redact_opt(&mut out.forecast.solcast_api_key);
        if !out.remote.claim_code.is_empty() {
            out.remote.claim_code = REDACTED_SECRET.to_string();
        }
        for ch in &mut out.alert_channels {
            redact_opt(&mut ch.token_or_secret);
        }
        redact_opt(&mut out.plugins.spot_tariff.api_token);
        redact_opt(&mut out.plugins.smart_meter.api_token);
        out
    }

    /// Serializes `self.redacted()` to JSON and applies a recursive key-name safeguard
    /// ensuring no field matching `password|api_key|token|secret|claim_code` ever leaks plaintext.
    pub fn to_redacted_json(&self) -> serde_json::Value {
        let mut val = serde_json::to_value(self.redacted()).unwrap_or(serde_json::Value::Null);
        redact_secret_keys_in_json(&mut val);
        val
    }

    /// Restores existing secret values when a client submits `"***"` back on `PUT /api/v1/config`.
    pub fn preserve_redacted_secrets_from(&mut self, existing: &AppConfig) {
        preserve_opt(&mut self.mqtt.password, &existing.mqtt.password);
        preserve_opt(
            &mut self.forecast.solcast_api_key,
            &existing.forecast.solcast_api_key,
        );
        if self.remote.claim_code == REDACTED_SECRET {
            self.remote.claim_code = existing.remote.claim_code.clone();
            self.remote.claim_expires_at_unix = existing.remote.claim_expires_at_unix;
        }
        for ch in &mut self.alert_channels {
            if ch.token_or_secret.as_deref() == Some(REDACTED_SECRET) {
                if let Some(prev) = existing.alert_channels.iter().find(|p| p.id == ch.id) {
                    ch.token_or_secret = prev.token_or_secret.clone();
                } else {
                    ch.token_or_secret = None;
                }
            }
        }
        preserve_opt(
            &mut self.plugins.spot_tariff.api_token,
            &existing.plugins.spot_tariff.api_token,
        );
        preserve_opt(
            &mut self.plugins.smart_meter.api_token,
            &existing.plugins.smart_meter.api_token,
        );
    }
}
pub(super) fn redact_secret_keys_in_json(val: &mut serde_json::Value) {
    match val {
        serde_json::Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                let lower = k.to_ascii_lowercase();
                let is_secret_key = lower.contains("password")
                    || lower.contains("api_key")
                    || lower.contains("token")
                    || lower.contains("secret")
                    || lower == "claim_code";
                if is_secret_key {
                    if let serde_json::Value::String(s) = v {
                        if !s.is_empty() {
                            *s = REDACTED_SECRET.to_string();
                        }
                    }
                } else {
                    redact_secret_keys_in_json(v);
                }
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr.iter_mut() {
                redact_secret_keys_in_json(item);
            }
        }
        _ => {}
    }
}

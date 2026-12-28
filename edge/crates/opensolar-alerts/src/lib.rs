use anyhow::{bail, Result};
use opensolar_core::{AlertChannelConfig, AlertChannelKind};
use serde_json::json;
use std::sync::Arc;

/// Phase 1.2: process-wide shared client (core); the old 10 s
/// client timeout is applied per request at each send site below.
fn shared_alert_client() -> Arc<reqwest::Client> {
    opensolar_core::shared_http_client()
}

const ALERT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// ntfy Priority header: 5 = max (critical), 3 = default.
fn ntfy_priority(severity: &str) -> &'static str {
    if severity == "critical" {
        "5"
    } else {
        "3"
    }
}

/// Gotify priority: 8 = high (critical), 5 = normal.
fn gotify_priority(severity: &str) -> u8 {
    if severity == "critical" {
        8
    } else {
        5
    }
}

/// Gotify message URL; the app token rides as a query parameter when set.
fn gotify_url(channel: &AlertChannelConfig) -> String {
    match &channel.token_or_secret {
        Some(tok) if !tok.is_empty() => {
            // §3.7#7: an endpoint that already carries a query
            // string needs `&`, not a second `?`.
            let sep = if channel.endpoint.contains('?') {
                '&'
            } else {
                '?'
            };
            format!("{}{sep}token={tok}", channel.endpoint)
        }
        _ => channel.endpoint.clone(),
    }
}

/// ntfy `Title` header value (§3.7#7): HTTP headers must be
/// visible ASCII — a non-ASCII or CR/LF title made reqwest reject
/// the whole send. Replace anything outside printable ASCII
/// (and collapse runs of spaces) so the alert still goes out.
fn ntfy_title(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| if (' '..='~').contains(&c) { c } else { ' ' })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        "OpenSolarPi alert".to_string()
    } else {
        collapsed
    }
}

fn gotify_payload(title: &str, message: &str, severity: &str) -> serde_json::Value {
    json!({
        "title": title,
        "message": message,
        "priority": gotify_priority(severity)
    })
}

fn telegram_payload(chat_id: &str, title: &str, message: &str) -> serde_json::Value {
    json!({
        "chat_id": chat_id,
        "text": format!("[OpenSolarPi] {title}\n{message}")
    })
}

fn discord_payload(title: &str, message: &str, severity: &str) -> serde_json::Value {
    json!({ "content": format!("**[{severity}] {title}**\n{message}") })
}

fn webhook_payload(
    title: &str,
    message: &str,
    severity: &str,
    timestamp: &str,
) -> serde_json::Value {
    json!({
        "source": "opensolarpi",
        "severity": severity,
        "title": title,
        "message": message,
        "timestamp": timestamp,
    })
}

/// Dispatch a notification directly from the Raspberry Pi to self-hosted alert channels
/// (ntfy, Gotify, Telegram, Discord, or generic Webhook) — zero cloud required.
pub async fn send_alert(
    channel: &AlertChannelConfig,
    title: &str,
    message: &str,
    severity: &str,
) -> Result<()> {
    if !channel.enabled {
        return Ok(());
    }
    let client = shared_alert_client();

    match channel.kind {
        AlertChannelKind::Ntfy => {
            let mut req = client
                .post(&channel.endpoint)
                .timeout(ALERT_TIMEOUT)
                .header("Title", ntfy_title(title))
                .header("Priority", ntfy_priority(severity))
                .body(message.to_string());
            if let Some(tok) = &channel.token_or_secret {
                if !tok.is_empty() {
                    req = req.bearer_auth(tok);
                }
            }
            let resp = req.send().await?;
            if !resp.status().is_success() {
                bail!("ntfy returned HTTP {}", resp.status());
            }
        }
        AlertChannelKind::Gotify => {
            let resp = client
                .post(gotify_url(channel))
                .timeout(ALERT_TIMEOUT)
                .json(&gotify_payload(title, message, severity))
                .send()
                .await?;
            if !resp.status().is_success() {
                bail!("Gotify returned HTTP {}", resp.status());
            }
        }
        AlertChannelKind::Telegram => {
            // Expects endpoint = https://api.telegram.org/bot<TOKEN>/sendMessage and token_or_secret = chat_id
            let chat_id = channel.token_or_secret.as_deref().unwrap_or_default();
            let resp = client
                .post(&channel.endpoint)
                .timeout(ALERT_TIMEOUT)
                .json(&telegram_payload(chat_id, title, message))
                .send()
                .await?;
            if !resp.status().is_success() {
                bail!("Telegram returned HTTP {}", resp.status());
            }
        }
        AlertChannelKind::Discord => {
            let resp = client
                .post(&channel.endpoint)
                .timeout(ALERT_TIMEOUT)
                .json(&discord_payload(title, message, severity))
                .send()
                .await?;
            if !resp.status().is_success() {
                bail!("Discord webhook returned HTTP {}", resp.status());
            }
        }
        AlertChannelKind::Webhook => {
            let mut req =
                client
                    .post(&channel.endpoint)
                    .timeout(ALERT_TIMEOUT)
                    .json(&webhook_payload(
                        title,
                        message,
                        severity,
                        &chrono::Utc::now().to_rfc3339(),
                    ));
            if let Some(tok) = &channel.token_or_secret {
                if !tok.is_empty() {
                    req = req.bearer_auth(tok);
                }
            }
            let resp = req.send().await?;
            if !resp.status().is_success() {
                bail!("Webhook returned HTTP {}", resp.status());
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(kind: AlertChannelKind, enabled: bool) -> AlertChannelConfig {
        AlertChannelConfig {
            id: "test".into(),
            name: "test".into(),
            kind,
            endpoint: "http://127.0.0.1:9/alert".into(),
            token_or_secret: None,
            enabled,
        }
    }

    #[test]
    fn priorities_escalate_only_on_critical() {
        assert_eq!(ntfy_priority("critical"), "5");
        assert_eq!(ntfy_priority("warning"), "3");
        assert_eq!(ntfy_priority(""), "3");
        assert_eq!(gotify_priority("critical"), 8);
        assert_eq!(gotify_priority("info"), 5);
    }

    #[test]
    fn gotify_url_appends_token_only_when_set() {
        let mut ch = channel(AlertChannelKind::Gotify, true);
        assert_eq!(gotify_url(&ch), "http://127.0.0.1:9/alert");
        ch.token_or_secret = Some(String::new());
        assert_eq!(gotify_url(&ch), "http://127.0.0.1:9/alert");
        ch.token_or_secret = Some("tok".into());
        assert_eq!(gotify_url(&ch), "http://127.0.0.1:9/alert?token=tok");
        // Endpoint already carrying a query string gets `&` (§3.7#7).
        ch.endpoint = "http://127.0.0.1:9/alert?x=1".into();
        assert_eq!(gotify_url(&ch), "http://127.0.0.1:9/alert?x=1&token=tok");
    }

    #[test]
    fn ntfy_title_is_header_safe() {
        assert_eq!(ntfy_title("Low SOC"), "Low SOC");
        assert_eq!(ntfy_title("Batterie \u{26a1} leer"), "Batterie leer");
        assert_eq!(ntfy_title("a\r\nInjected: x"), "a Injected: x");
        assert_eq!(ntfy_title("\u{26a1}\u{26a1}"), "OpenSolarPi alert");
        assert_eq!(ntfy_title(""), "OpenSolarPi alert");
    }

    #[test]
    fn payloads_carry_title_message_and_severity() {
        let g = gotify_payload("Low SOC", "Battery at 12%", "critical");
        assert_eq!(g["title"], "Low SOC");
        assert_eq!(g["message"], "Battery at 12%");
        assert_eq!(g["priority"], 8);

        let tg = telegram_payload("42", "Low SOC", "Battery at 12%");
        assert_eq!(tg["chat_id"], "42");
        assert_eq!(tg["text"], "[OpenSolarPi] Low SOC\nBattery at 12%");

        let dc = discord_payload("Low SOC", "Battery at 12%", "warning");
        assert_eq!(dc["content"], "**[warning] Low SOC**\nBattery at 12%");

        let wh = webhook_payload(
            "Low SOC",
            "Battery at 12%",
            "critical",
            "2026-12-27T00:00:00Z",
        );
        assert_eq!(wh["source"], "opensolarpi");
        assert_eq!(wh["severity"], "critical");
        assert_eq!(wh["title"], "Low SOC");
        assert_eq!(wh["message"], "Battery at 12%");
        assert_eq!(wh["timestamp"], "2026-12-27T00:00:00Z");
    }

    #[tokio::test]
    async fn disabled_channel_is_a_noop_without_network() {
        // Endpoint is unroutable; a disabled channel must not touch it.
        for kind in [
            AlertChannelKind::Ntfy,
            AlertChannelKind::Gotify,
            AlertChannelKind::Telegram,
            AlertChannelKind::Discord,
            AlertChannelKind::Webhook,
        ] {
            send_alert(&channel(kind, false), "t", "m", "critical")
                .await
                .expect("disabled channel must succeed silently");
        }
    }
}

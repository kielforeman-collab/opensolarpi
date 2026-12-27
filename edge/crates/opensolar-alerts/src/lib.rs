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
                .header("Title", title)
                .header("Priority", if severity == "critical" { "5" } else { "3" })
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
            let url = match &channel.token_or_secret {
                Some(tok) if !tok.is_empty() => format!("{}?token={tok}", channel.endpoint),
                _ => channel.endpoint.clone(),
            };
            let resp = client
                .post(url)
                .timeout(ALERT_TIMEOUT)
                .json(&json!({
                    "title": title,
                    "message": message,
                    "priority": if severity == "critical" { 8 } else { 5 }
                }))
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
                .json(&json!({
                    "chat_id": chat_id,
                    "text": format!("[OpenSolarPi] {title}\n{message}")
                }))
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
                .json(&json!({
                    "content": format!("**[{severity}] {title}**\n{message}")
                }))
                .send()
                .await?;
            if !resp.status().is_success() {
                bail!("Discord webhook returned HTTP {}", resp.status());
            }
        }
        AlertChannelKind::Webhook => {
            let mut req = client
                .post(&channel.endpoint)
                .timeout(ALERT_TIMEOUT)
                .json(&json!({
                    "source": "opensolarpi",
                    "severity": severity,
                    "title": title,
                    "message": message,
                    "timestamp": chrono::Utc::now().to_rfc3339(),
                }));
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

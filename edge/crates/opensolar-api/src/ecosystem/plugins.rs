#[allow(unused_imports)]
use super::*;

/// Restores a stored plugin API token when the client sends the redacted
/// sentinel (`"***"`) back, exactly like `AppConfig::preserve_redacted_secrets_from`
/// does for PUT /api/v1/config. Without this, the Ecosystem UI — which only
/// ever receives the redacted value from GET /api/v1/config — would store the
/// literal string `"***"` as the token (or `null`, wiping a stored Amber /
/// Shelly token entirely) on every plugin save.
pub fn preserve_redacted_plugin_tokens(incoming: &mut PluginsConfig, existing: &PluginsConfig) {
    if incoming.spot_tariff.api_token.as_deref() == Some(REDACTED_SECRET) {
        incoming.spot_tariff.api_token = existing.spot_tariff.api_token.clone();
    }
    if incoming.smart_meter.api_token.as_deref() == Some(REDACTED_SECRET) {
        incoming.smart_meter.api_token = existing.smart_meter.api_token.clone();
    }
}
/// Returns a cloned copy of `PluginsConfig` with non-empty API tokens replaced
/// by `REDACTED_SECRET` (`"***"`) so `PUT /api/v1/plugins/config` never echoes
/// plaintext stored secrets back to the caller.
pub fn redact_plugins_config(plugins: &PluginsConfig) -> PluginsConfig {
    let mut out = plugins.clone();
    if out
        .spot_tariff
        .api_token
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        out.spot_tariff.api_token = Some(REDACTED_SECRET.to_string());
    }
    if out
        .smart_meter
        .api_token
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        out.smart_meter.api_token = Some(REDACTED_SECRET.to_string());
    }
    out
}
pub async fn put_plugins_config(
    State(state): State<Arc<SharedState>>,
    Json(mut plugins): Json<PluginsConfig>,
) -> impl IntoResponse {
    {
        let _w = state.config.lock_writes().await;
        // Never let a redacted sentinel or a draft `null` overwrite a stored
        // token: "***" means "unchanged", and the web UI only ever sends
        // `null` when the user explicitly clicks "Clear token".
        preserve_redacted_plugin_tokens(&mut plugins, &state.config.load().plugins);
        let (_, candidate) = state.config.candidate(|c| c.plugins = plugins.clone());
        if let Err(e) = state.storage.save_config_async(candidate.clone()).await {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": e.to_string() })),
            )
                .into_response();
        }
        state.config.store(candidate);
    }
    let fresh = fetch_spot_tariff_schedule(&plugins.spot_tariff).await;
    *state.spot_schedule.write().await = Some(fresh);
    Json(redact_plugins_config(&plugins)).into_response()
}

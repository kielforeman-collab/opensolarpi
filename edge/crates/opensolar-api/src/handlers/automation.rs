//! Handlers moved verbatim from `main.rs` (automation).

use crate::poller::SharedState;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::Json;
use chrono::Utc;
use opensolar_core::AutomationRule;
use std::sync::Arc;
use uuid::Uuid;

pub(crate) async fn get_automations(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let rules = state.automation_rules.read().await.clone();
    let states = state.automation_engine.read().await.runtime_states();
    Json(serde_json::json!({
        "rules": rules,
        "states": states,
    }))
}

pub(crate) async fn post_automation(
    State(state): State<Arc<SharedState>>,
    Json(mut rule): Json<AutomationRule>,
) -> Response {
    if rule.id.trim().is_empty() {
        rule.id = format!("rule-{}", &Uuid::new_v4().to_string()[..8]);
    }
    if let Err(e) = state
        .storage
        .upsert_automation_rule_async(rule.clone())
        .await
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }
    if let Ok(reloaded) = state.storage.load_automation_rules_async().await {
        *state.automation_rules.write().await = reloaded;
    }
    Json(rule).into_response()
}

pub(crate) async fn put_automation(
    State(state): State<Arc<SharedState>>,
    Path(id): Path<String>,
    Json(mut rule): Json<AutomationRule>,
) -> Response {
    rule.id = id;
    post_automation(State(state), Json(rule)).await
}

pub(crate) async fn delete_automation(
    State(state): State<Arc<SharedState>>,
    Path(id): Path<String>,
) -> Response {
    match state.storage.delete_automation_rule_async(&id).await {
        Ok(deleted) => {
            if let Ok(reloaded) = state.storage.load_automation_rules_async().await {
                *state.automation_rules.write().await = reloaded;
            }
            Json(serde_json::json!({ "deleted": deleted, "id": id })).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

pub(crate) async fn post_evaluate_automations(State(state): State<Arc<SharedState>>) -> Response {
    let Some(snap) = state.latest.read().await.clone() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error": "Waiting for first hardware poll"})),
        )
            .into_response();
    };
    let cfg = state.config.load();
    let rules = state.automation_rules.read().await.clone();
    let forecast = state.forecast.read().await.clone();
    let previews = state.automation_engine.read().await.preview(
        Utc::now(),
        &rules,
        &snap,
        forecast.as_ref(),
        &cfg.tariff,
        cfg.tz_offset_hours,
    );
    Json(serde_json::json!({
        "evaluated_at": Utc::now().to_rfc3339(),
        "previews": previews,
    }))
    .into_response()
}

pub(crate) async fn get_automations_audit(
    State(state): State<Arc<SharedState>>,
) -> impl IntoResponse {
    let audits = state
        .storage
        .recent_automation_audits_async(100)
        .await
        .unwrap_or_default();
    Json(audits)
}

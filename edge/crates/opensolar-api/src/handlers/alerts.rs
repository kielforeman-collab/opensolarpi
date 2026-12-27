//! Handlers moved verbatim from `main.rs` (alerts).

use crate::poller::SharedState;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::Json;
use opensolar_alerts::send_alert;
use opensolar_core::AlertChannelConfig;
use serde::Deserialize;
use std::sync::Arc;

pub(crate) async fn get_alert_events(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let events = state
        .storage
        .recent_alerts_async(50)
        .await
        .unwrap_or_default();
    Json(events)
}

/// Phase 3 #21 — resolve one alert event server-side. The alert log was
/// read-only (`GET /api/v1/alerts/events` only); resolving is one-way
/// and idempotent — resolving an already-resolved event still answers
/// 200, an unknown id answers 404.
pub(crate) async fn post_resolve_alert_event(
    State(state): State<Arc<SharedState>>,
    Path(id): Path<i64>,
) -> Response {
    match state.storage.resolve_alert_async(id).await {
        Ok(newly_resolved) => Json(serde_json::json!({
            "ok": true,
            "id": id,
            "resolved": true,
            "newly_resolved": newly_resolved,
        }))
        .into_response(),
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct TestAlertRequest {
    channel: AlertChannelConfig,
}

pub(crate) async fn post_test_alert(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<TestAlertRequest>,
) -> Response {
    match send_alert(
        &req.channel,
        "OpenSolarPi Test Alert",
        "Self-hosted notification channel verified successfully.",
        "info",
    )
    .await
    {
        Ok(_) => {
            let _ = state
                .storage
                .record_alert_async(
                    "info",
                    "Test Alert Sent",
                    &format!("Verified channel {}", req.channel.name),
                )
                .await;
            Json(serde_json::json!({"ok": true})).into_response()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

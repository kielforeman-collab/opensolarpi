//! Handlers moved verbatim from `main.rs` (metrics).

use crate::state::SharedState;
use axum::extract::Query;
use axum::extract::State;
use axum::http::header;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::Json;
use chrono::Utc;
use opensolar_automation::fetch_pv_forecast;
use opensolar_core::compute_totals_analytics;
use opensolar_core::resample_daily_totals;
use opensolar_core::topic_matches;
use opensolar_core::us_tariff_presets;
use opensolar_core::TariffConfig;
use opensolar_storage::HistoryPoint;
use serde::Deserialize;
use std::sync::Arc;

pub(crate) async fn get_health(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load();
    let latest = state.latest.read().await.clone();
    let has_snap = latest.is_some();
    // Phase 4 #24: health must not report "telemetry ready" for a frozen
    // snapshot — a dead poller still has a `latest`, it just never updates.
    let (telemetry_stale, telemetry_age_seconds) = match &latest {
        Some(snap) => (snap.is_stale(), Some(snap.age_at(Utc::now()).as_secs_f64())),
        None => (true, None),
    };
    Json(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "site_id": cfg.site_id,
        "site_name": cfg.site_name,
        "read_only_mode": cfg.read_only_mode,
        "global_dry_run": cfg.control.global_dry_run,
        "auth_enforced": !state.auth.auth_disabled(),
        "telemetry_ready": has_snap,
        "telemetry_stale": telemetry_stale,
        "telemetry_age_seconds": telemetry_age_seconds,
        "timestamp": Utc::now().to_rfc3339(),
    }))
}

pub(crate) async fn get_metrics(State(state): State<Arc<SharedState>>) -> Response {
    match state.latest.read().await.clone() {
        // Phase 4 #24: never serve the last good value as if it were
        // live — a stale snapshot is served marked stale with every
        // reading replaced by unknown (see SiteSnapshot::serve_view).
        Some(snap) => Json((*snap).clone().serve_view(Utc::now())).into_response(),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error": "Waiting for first hardware poll"})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct TopicFilterQuery {
    filter: Option<String>,
}

pub(crate) async fn get_metric_topics(
    State(state): State<Arc<SharedState>>,
    Query(q): Query<TopicFilterQuery>,
) -> Response {
    let pattern = q.filter.unwrap_or_else(|| "*".into());
    match state.latest.read().await.clone() {
        Some(snap) => {
            // Phase 4 #24: topic values come from the stale-marked serving
            // projection, never the raw last-good snapshot.
            let snap = (*snap).clone().serve_view(Utc::now());
            let mut filtered: serde_json::Map<String, serde_json::Value> = snap
                .to_topic_map()
                .into_iter()
                .filter(|(k, _)| topic_matches(&pattern, k))
                .collect();
            // Staleness itself is a topic so MQTT-style consumers can
            // gate on it without parsing the snapshot envelope.
            if topic_matches(&pattern, "telemetry/stale") {
                filtered.insert(
                    "telemetry/stale".into(),
                    serde_json::Value::Bool(snap.stale),
                );
            }
            if topic_matches(&pattern, "telemetry/age_seconds") {
                filtered.insert(
                    "telemetry/age_seconds".into(),
                    serde_json::json!(snap.age_seconds),
                );
            }
            Json(serde_json::Value::Object(filtered)).into_response()
        }
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error": "Waiting for first hardware poll"})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct HistoryQuery {
    from: Option<i64>,
    to: Option<i64>,
    step: Option<i64>,
}

pub(crate) const MAX_HISTORY_SPAN_S: i64 = 7 * 86_400;
pub(crate) const MAX_HISTORY_POINTS: usize = 5_000;

pub(crate) fn clamp_history_window(
    q_from: Option<i64>,
    q_to: Option<i64>,
    q_step: Option<i64>,
    default_span_s: i64,
) -> (i64, i64, i64) {
    let now = Utc::now().timestamp();
    let to = q_to.unwrap_or(now);
    let mut from = q_from.unwrap_or(to - default_span_s);
    if from > to {
        from = to - default_span_s.min(MAX_HISTORY_SPAN_S);
    }
    if to.saturating_sub(from) > MAX_HISTORY_SPAN_S {
        from = to.saturating_sub(MAX_HISTORY_SPAN_S);
    }
    let span = (to - from).max(1);
    let default_step = if span <= 3600 {
        10
    } else if span <= 86400 {
        120
    } else {
        900
    };
    let min_step_for_cap = (span + MAX_HISTORY_POINTS as i64 - 1) / MAX_HISTORY_POINTS as i64;
    let step = q_step.unwrap_or(default_step).max(min_step_for_cap).max(1);
    (from, to, step)
}

pub(crate) async fn get_history(
    State(state): State<Arc<SharedState>>,
    Query(q): Query<HistoryQuery>,
) -> Response {
    let (from, to, step) = clamp_history_window(q.from, q.to, q.step, 6 * 3600);

    let mut points: Vec<HistoryPoint> = state
        .storage
        .query_history_async(from, to, step)
        .await
        .unwrap_or_default();

    // Append recent in-memory ring points not yet flushed to SQLite for seamless live charts
    let last_db_ts = points.last().map(|p| p.ts).unwrap_or(0);
    // Phase 1.2: the ring already stores compact HistoryPoints.
    let ring = state.live_ring.read().await;
    for point in ring.iter() {
        if point.ts > last_db_ts && point.ts >= from && point.ts <= to {
            points.push(point.clone());
        }
    }

    // Hard server-side point count cap (<= 5,000 points)
    if points.len() > MAX_HISTORY_POINTS {
        let start = points.len() - MAX_HISTORY_POINTS;
        points.drain(0..start);
    }

    Json(serde_json::json!({
        "from": from,
        "to": to,
        "step": step,
        "points": points
    }))
    .into_response()
}

pub(crate) async fn export_history_csv(
    State(state): State<Arc<SharedState>>,
    Query(q): Query<HistoryQuery>,
) -> Response {
    let (from, to, step) = clamp_history_window(q.from, q.to, q.step.or(Some(60)), 24 * 3600);
    match state.storage.export_history_csv_async(from, to, step).await {
        Ok(csv) => (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"opensolarpi-history.csv\"",
                ),
            ],
            csv,
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

pub(crate) async fn get_totals(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load();
    let all_days = state
        .storage
        .query_daily_totals_async(400)
        .await
        .unwrap_or_default();
    let analytics =
        compute_totals_analytics(&all_days, Utc::now(), cfg.tz_offset_hours, &cfg.tariff);
    Json(analytics)
}

#[derive(Deserialize, Default)]
pub(crate) struct ResampleRequest {
    from: Option<i64>,
    to: Option<i64>,
}

pub(crate) async fn post_resample_totals(
    State(state): State<Arc<SharedState>>,
    body: Option<Json<ResampleRequest>>,
) -> Response {
    let req = body.map(|b| b.0).unwrap_or_default();
    let cfg = state.config.load();
    let samples = match state
        .storage
        .query_telemetry_for_resample_async(req.from, req.to)
        .await
    {
        Ok(s) => s,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response();
        }
    };
    let recomputed = resample_daily_totals(&samples, cfg.tz_offset_hours, &cfg.tariff);
    let updated_days = match state
        .storage
        .upsert_daily_totals_batch_async(recomputed.clone())
        .await
    {
        Ok(n) => n,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response();
        }
    };
    Json(serde_json::json!({
        "ok": true,
        "samples_processed": samples.len(),
        "days_updated": updated_days,
        "days": recomputed,
    }))
    .into_response()
}

pub(crate) async fn export_totals_csv(State(state): State<Arc<SharedState>>) -> Response {
    match state.storage.export_daily_totals_csv_async(365).await {
        Ok(csv) => (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"opensolarpi-totals.csv\"",
                ),
            ],
            csv,
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

pub(crate) async fn get_tariffs(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load();
    Json(cfg.tariff.clone())
}

pub(crate) async fn put_tariffs(
    State(state): State<Arc<SharedState>>,
    Json(new_tariff): Json<TariffConfig>,
) -> Response {
    let _w = state.config.lock_writes().await;
    let (_, candidate) = state.config.candidate(|c| c.tariff = new_tariff.clone());
    if let Err(e) = state.storage.save_config_async(candidate.clone()).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }
    state.config.store(candidate);
    Json(new_tariff).into_response()
}

pub(crate) async fn get_tariff_presets() -> impl IntoResponse {
    Json(us_tariff_presets())
}

pub(crate) async fn get_forecast(State(state): State<Arc<SharedState>>) -> Response {
    if let Some(fc) = state.forecast.read().await.clone() {
        return Json(fc).into_response();
    }
    let (fc_cfg, tz) = {
        let cfg = state.config.load();
        (cfg.forecast.clone(), cfg.tz_offset_hours)
    };
    let report = fetch_pv_forecast(&fc_cfg, tz).await;
    *state.forecast.write().await = Some(report.clone());
    Json(report).into_response()
}

pub(crate) async fn post_refresh_forecast(
    State(state): State<Arc<SharedState>>,
) -> impl IntoResponse {
    let (fc_cfg, tz) = {
        let cfg = state.config.load();
        (cfg.forecast.clone(), cfg.tz_offset_hours)
    };
    let report = fetch_pv_forecast(&fc_cfg, tz).await;
    *state.forecast.write().await = Some(report.clone());
    Json(report)
}

// --- Phase 2: Verified Settings Control Endpoints ---

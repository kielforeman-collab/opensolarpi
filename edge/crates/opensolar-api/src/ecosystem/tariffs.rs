#[allow(unused_imports)]
use super::*;

pub async fn get_spot_tariffs(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    if let Some(cached) = state.spot_schedule.read().await.clone() {
        return Json(cached).into_response();
    }
    let cfg = state.config.load().plugins.spot_tariff.clone();
    let sched = fetch_spot_tariff_schedule(&cfg).await;
    *state.spot_schedule.write().await = Some(sched.clone());
    Json(sched).into_response()
}
pub async fn post_refresh_spot_tariffs(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load().plugins.spot_tariff.clone();
    let sched = fetch_spot_tariff_schedule(&cfg).await;
    *state.spot_schedule.write().await = Some(sched.clone());
    Json(sched).into_response()
}
pub async fn get_smart_meter_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load().plugins.smart_meter.clone();
    let reading = poll_smart_meter(&cfg).await;
    Json(reading).into_response()
}
pub async fn get_ev_charger_status(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load().plugins.ev_charger.clone();
    let latest = state.latest.read().await.clone();
    let status = poll_ev_charger(&cfg, latest.as_deref()).await;
    Json(status).into_response()
}
pub async fn post_ev_charger_control(
    State(state): State<Arc<SharedState>>,
    Json(cmd): Json<EvControlCommand>,
) -> impl IntoResponse {
    let cfg = state.config.load().plugins.ev_charger.clone();
    let latest = state.latest.read().await.clone();
    let status = poll_ev_charger(&cfg, latest.as_deref()).await;
    match dispatch_ev_control(&cfg, &cmd, &status.recommendation).await {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

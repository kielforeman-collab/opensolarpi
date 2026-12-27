#[allow(unused_imports)]
use super::*;

#[derive(Debug, Deserialize)]
pub struct LocalAlertDispatchBody {
    /// `meshtastic_lora` | `usb_gsm_sms` | `cabin_beacon`
    pub channel: String,
    pub severity: String,
    pub message: String,
}
pub async fn post_local_alert_dispatch(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<LocalAlertDispatchBody>,
) -> impl IntoResponse {
    let cfg = state.config.load().offgrid.local_alerts.clone();
    // Phase 1.2 (audit 2.1): transport (Meshtastic HTTP / GPIO drive)
    // runs WITHOUT the manager lock; the lock is taken only to plan
    // and to record the honest outcome.
    let entry = match body.channel.as_str() {
        "meshtastic_lora" => {
            let (delivered, detail) =
                dispatch_meshtastic(&cfg, &body.severity, &body.message).await;
            let mut mgr = state.offgrid_local_alerts.write().await;
            Ok(mgr.record_dispatch(
                "meshtastic_lora",
                &body.severity,
                &body.message,
                delivered,
                detail,
            ))
        }
        "cabin_beacon" => {
            let plan = {
                let mut mgr = state.offgrid_local_alerts.write().await;
                mgr.beacon_announce_plan(&cfg, &body.severity)
            };
            let driven = match plan {
                Some((pin, level)) => Some(dispatch_gpio_pin_async(pin.to_string(), level).await),
                None => None,
            };
            let mut mgr = state.offgrid_local_alerts.write().await;
            if let (Some((_, level)), Some(ok)) = (plan, driven) {
                mgr.note_beacon_drive(level, ok);
            }
            Ok(mgr.finish_beacon_announce(&cfg, &body.severity, &body.message, driven))
        }
        // SMS records synchronously (no transport is opened); unknown
        // channels error from dispatch() as before.
        _ => {
            let mut mgr = state.offgrid_local_alerts.write().await;
            mgr.dispatch(&cfg, &body.channel, &body.severity, &body.message)
                .await
        }
    };
    match entry {
        Ok(entry) => {
            let mgr = state.offgrid_local_alerts.read().await;
            Json(serde_json::json!({
                "ok": true,
                "entry": entry,
                "status": mgr.status(&cfg),
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
pub async fn post_local_alert_silence(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.load().offgrid.local_alerts.clone();
    // Phase 1.2: pin drive off-lock/off-worker, outcome recorded after.
    let needs_drive = {
        let mut mgr = state.offgrid_local_alerts.write().await;
        mgr.begin_silence()
    };
    let driven = if needs_drive {
        dispatch_gpio_pin_async(cfg.cabin_beacon_gpio_pin.to_string(), false).await
    } else {
        true
    };
    let mut mgr = state.offgrid_local_alerts.write().await;
    if needs_drive {
        mgr.note_beacon_drive(false, driven);
    }
    let message = mgr.finish_silence(driven);
    Json(serde_json::json!({
        "ok": true,
        "message": message,
        "status": mgr.status(&cfg),
    }))
    .into_response()
}

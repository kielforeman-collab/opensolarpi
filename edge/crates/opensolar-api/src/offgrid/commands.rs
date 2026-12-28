#[allow(unused_imports)]
use super::*;

pub async fn put_offgrid_config(
    State(state): State<Arc<SharedState>>,
    Json(offgrid): Json<OffGridConfig>,
) -> impl IntoResponse {
    let _w = state.config.lock_writes().await;
    let updated_cfg = {
        let mut candidate = (*state.config.load()).clone();
        candidate.offgrid = offgrid.clone();
        // Same Settings bounds as the full-config endpoint.
        if let Err(reason) = validate_offgrid_bounds(&candidate.offgrid) {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": reason })),
            )
                .into_response();
        }
        if let Err(reason) = validate_ags_relay_support(&candidate, &state.profiles) {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": reason })),
            )
                .into_response();
        }
        candidate
    };
    // Persist before publishing: on save failure RAM must keep
    // agreeing with SQLite.
    match state.storage.save_config_async(updated_cfg.clone()).await {
        Ok(()) => {
            state.config.store(updated_cfg);
            Json(offgrid).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
#[derive(Debug, Deserialize)]
pub struct AgsCommandBody {
    /// `start` | `stop` | `exercise` | `auto` | `log_oil_change` | `log_fuel`
    pub command: String,
    pub fuel_units: Option<f64>,
}
pub async fn post_ags_command(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<AgsCommandBody>,
) -> impl IntoResponse {
    let cfg = state.config.load();
    let snap = state.latest.read().await.clone();
    let now = Utc::now();

    let homestead =
        poll_homestead_sensors(&cfg.offgrid.homestead, &cfg.offgrid.ags, None, None).await;
    let (fuel_pct, gen_temp_c, interlock_warnings) = resolve_ags_interlock_inputs(&cfg, &homestead);

    if matches!(body.command.as_str(), "start" | "exercise")
        && (cfg.read_only_mode || cfg.control.global_dry_run || !cfg.control.allow_ui_writes)
    {
        return Json(serde_json::json!({"ok": false, "message": "Manual AGS start refused by write policy or safety interlock", "status": null})).into_response();
    }
    let (message, status, stats) = {
        let mut ags = state.offgrid_ags.write().await;
        ags.set_interlock_warnings(interlock_warnings);
        let msg = ags.apply_manual_command(&body.command, body.fuel_units, now);
        let st = ags.evaluate_with_interlocks(
            &cfg.offgrid.ags,
            snap.as_deref(),
            cfg.tz_offset_hours,
            now,
            fuel_pct,
            gen_temp_c,
        );
        (msg, st, ags.stats.clone())
    };
    {
        let storage = Arc::clone(&state.storage);
        let _ = tokio::task::spawn_blocking(move || save_ags_stats(&storage, &stats)).await;
    }

    Json(serde_json::json!({
        "ok": true,
        "message": message,
        "status": status,
    }))
    .into_response()
}
#[derive(Debug, Deserialize)]
pub struct LoadOverrideBody {
    /// `shed` (load-shed tier) or `dump` (opportunity dump load)
    pub kind: String,
    pub id: String,
    /// `shed` / `force_on`, `restore` / `force_off`, or `auto`
    pub mode: String,
}
pub async fn post_load_override(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<LoadOverrideBody>,
) -> impl IntoResponse {
    let cfg = state.config.load();
    let snap = state.latest.read().await.clone();
    let now = Utc::now();

    let (message, status) = {
        let mut loads = state.offgrid_loads.write().await;
        let msg = loads.set_override(&body.kind, &body.id, &body.mode, now);
        let st = loads.evaluate(&cfg.offgrid.load_shedding, snap.as_deref(), now);
        (msg, st)
    };

    Json(serde_json::json!({
        "ok": true,
        "message": message,
        "status": status,
    }))
    .into_response()
}

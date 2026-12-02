mod poller;
mod system;

use anyhow::Result;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use clap::Parser;
use opensolar_alerts::send_alert;
use opensolar_core::{
    topic_matches, AlertChannelConfig, AppConfig, DailyEnergyTotals, RegisterSpace, SiteSnapshot,
    TransportConfig,
};
use opensolar_drivers::ProfileRegistry;
use opensolar_hal::{discover_serial_ports, scan_registers};
use opensolar_mqtt::{generate_mosquitto_bridge_config, spawn_mqtt_publisher};
use opensolar_storage::{HistoryPoint, Storage};
use poller::{spawn_poller, SharedState};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tokio::sync::{broadcast, RwLock};
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};

#[derive(Parser, Debug)]
#[command(
    name = "opensolarpi",
    about = "OpenSolarPi — Local-First Raspberry Pi Solar Monitoring & Control Daemon"
)]
struct Args {
    #[arg(long, env = "OPENSOLAR_BIND", default_value = "0.0.0.0:8080")]
    bind: String,
    #[arg(long, env = "OPENSOLAR_DB", default_value = "./data/opensolarpi.db")]
    db_path: PathBuf,
    #[arg(long, env = "OPENSOLAR_PROFILES_DIR")]
    profiles_dir: Option<PathBuf>,
    #[arg(long, env = "OPENSOLAR_WEB_DIR", default_value = "./web/build")]
    web_dir: PathBuf,
    /// Seed 12 hours of realistic diurnal history when database is empty (helpful for testing/demo).
    #[arg(long, env = "OPENSOLAR_SEED_DEMO", default_value_t = false)]
    seed_demo_history: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "opensolar_api=info,opensolar_hal=info,opensolar_mqtt=info".into()),
        )
        .init();

    let args = Args::parse();

    let storage = Arc::new(Storage::open(&args.db_path)?);
    let config = match storage.load_config()? {
        Some(c) => c,
        None => {
            let default_cfg = AppConfig::default();
            storage.save_config(&default_cfg)?;
            default_cfg
        }
    };

    if args.seed_demo_history {
        seed_demo_data_if_empty(&storage)?;
    }

    let profiles = Arc::new(ProfileRegistry::load(args.profiles_dir.as_deref())?);
    tracing::info!(
        "Loaded {} hardware profiles: {:?}",
        profiles.list().len(),
        profiles.list().iter().map(|p| &p.id).collect::<Vec<_>>()
    );

    let (tx, _) = broadcast::channel::<SiteSnapshot>(64);
    let mqtt_connected = Arc::new(AtomicBool::new(false));

    let state = Arc::new(SharedState {
        config: RwLock::new(config.clone()),
        profiles,
        storage,
        latest: RwLock::new(None),
        live_ring: RwLock::new(VecDeque::with_capacity(1800)),
        tx: tx.clone(),
        mqtt_connected: Arc::clone(&mqtt_connected),
    });

    spawn_poller(Arc::clone(&state));
    spawn_mqtt_publisher(
        config.mqtt.clone(),
        config.site_id.clone(),
        config.site_name.clone(),
        tx.subscribe(),
        mqtt_connected,
    );

    let api_router = Router::new()
        .route("/api/v1/health", get(get_health))
        .route("/api/v1/metrics", get(get_metrics))
        .route("/api/v1/metrics/topics", get(get_metric_topics))
        .route("/api/v1/history", get(get_history))
        .route("/api/v1/history/export.csv", get(export_history_csv))
        .route("/api/v1/totals", get(get_totals))
        .route("/api/v1/profiles", get(list_profiles))
        .route("/api/v1/config", get(get_config).put(put_config))
        .route("/api/v1/discovery/serial", get(get_serial_ports))
        .route("/api/v1/diagnostics/modbus-scan", post(post_modbus_scan))
        .route("/api/v1/integrations/mqtt-bridge", get(get_mqtt_bridge))
        .route("/api/v1/alerts/events", get(get_alert_events))
        .route("/api/v1/alerts/test", post(post_test_alert))
        .route("/api/v1/ws/stream", get(ws_stream))
        .layer(CorsLayer::permissive())
        .with_state(Arc::clone(&state));

    let app = if args.web_dir.exists() {
        let index_file = args.web_dir.join("index.html");
        tracing::info!("Serving bundled PWA frontend from {}", args.web_dir.display());
        api_router.fallback_service(
            ServeDir::new(&args.web_dir).not_found_service(ServeFile::new(index_file)),
        )
    } else {
        tracing::warn!(
            "Web build dir {} not found — running API-only mode",
            args.web_dir.display()
        );
        api_router
    };

    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    tracing::info!("OpenSolarPi listening on http://{}", args.bind);
    axum::serve(listener, app).await?;
    Ok(())
}

async fn get_health(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await;
    let has_snap = state.latest.read().await.is_some();
    Json(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "site_id": cfg.site_id,
        "site_name": cfg.site_name,
        "read_only_mode": cfg.read_only_mode,
        "telemetry_ready": has_snap,
        "timestamp": Utc::now().to_rfc3339(),
    }))
}

async fn get_metrics(State(state): State<Arc<SharedState>>) -> Response {
    match state.latest.read().await.clone() {
        Some(snap) => Json(snap).into_response(),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error": "Waiting for first hardware poll"})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct TopicFilterQuery {
    filter: Option<String>,
}

async fn get_metric_topics(
    State(state): State<Arc<SharedState>>,
    Query(q): Query<TopicFilterQuery>,
) -> Response {
    let pattern = q.filter.unwrap_or_else(|| "*".into());
    match state.latest.read().await.clone() {
        Some(snap) => {
            let filtered: serde_json::Map<String, serde_json::Value> = snap
                .to_topic_map()
                .into_iter()
                .filter(|(k, _)| topic_matches(&pattern, k))
                .collect();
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
struct HistoryQuery {
    from: Option<i64>,
    to: Option<i64>,
    step: Option<i64>,
}

async fn get_history(
    State(state): State<Arc<SharedState>>,
    Query(q): Query<HistoryQuery>,
) -> Response {
    let now = Utc::now().timestamp();
    let to = q.to.unwrap_or(now);
    let from = q.from.unwrap_or(to - 6 * 3600);
    let step = q.step.unwrap_or_else(|| {
        let span = (to - from).max(60);
        if span <= 3600 {
            10
        } else if span <= 86400 {
            120
        } else {
            900
        }
    });

    let mut points: Vec<HistoryPoint> = state
        .storage
        .query_history(from, to, step)
        .unwrap_or_default();

    // Append recent in-memory ring points not yet flushed to SQLite for seamless live charts
    let last_db_ts = points.last().map(|p| p.ts).unwrap_or(0);
    let ring = state.live_ring.read().await;
    for snap in ring.iter() {
        let ts = snap.timestamp.timestamp();
        if ts > last_db_ts && ts >= from && ts <= to {
            let l1: f64 = snap.inverters.iter().map(|i| i.load_power_l1_w).sum();
            let l2: f64 = snap.inverters.iter().map(|i| i.load_power_l2_w).sum();
            points.push(HistoryPoint {
                ts,
                pv_w: snap.totals.pv_power_w,
                grid_w: snap.totals.grid_power_w,
                load_w: snap.totals.load_power_w,
                battery_w: snap.totals.battery_power_w,
                soc_pct: snap.totals.battery_soc_pct,
                battery_v: snap.totals.battery_voltage_v,
                load_l1_w: l1,
                load_l2_w: l2,
                cell_delta_mv: snap.battery_bank.cell_delta_mv.unwrap_or(0) as f64,
            });
        }
    }

    Json(serde_json::json!({
        "from": from,
        "to": to,
        "step": step,
        "points": points
    }))
    .into_response()
}

async fn export_history_csv(
    State(state): State<Arc<SharedState>>,
    Query(q): Query<HistoryQuery>,
) -> Response {
    let now = Utc::now().timestamp();
    let to = q.to.unwrap_or(now);
    let from = q.from.unwrap_or(to - 24 * 3600);
    let step = q.step.unwrap_or(60);

    match state.storage.export_history_csv(from, to, step) {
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

async fn get_totals(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let daily = state.storage.query_daily_totals(30).unwrap_or_default();
    let total_pv: f64 = daily.iter().map(|d| d.pv_kwh).sum();
    let total_load: f64 = daily.iter().map(|d| d.load_kwh).sum();
    let total_import: f64 = daily.iter().map(|d| d.grid_import_kwh).sum();
    let total_export: f64 = daily.iter().map(|d| d.grid_export_kwh).sum();
    let total_savings: f64 = daily.iter().map(|d| d.estimated_savings_usd).sum();
    let self_sufficiency_pct = if total_load > 0.01 {
        ((1.0 - (total_import / total_load)).clamp(0.0, 1.0) * 1000.0).round() / 10.0
    } else {
        100.0
    };
    Json(serde_json::json!({
        "days": daily,
        "summary_30d": {
            "pv_kwh": (total_pv * 100.0).round() / 100.0,
            "load_kwh": (total_load * 100.0).round() / 100.0,
            "grid_import_kwh": (total_import * 100.0).round() / 100.0,
            "grid_export_kwh": (total_export * 100.0).round() / 100.0,
            "estimated_savings_usd": (total_savings * 100.0).round() / 100.0,
            "self_sufficiency_pct": self_sufficiency_pct,
        }
    }))
}

async fn list_profiles(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let list: Vec<_> = state.profiles.list().into_iter().cloned().collect();
    Json(list)
}

async fn get_config(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    Json(cfg)
}

async fn put_config(
    State(state): State<Arc<SharedState>>,
    Json(new_cfg): Json<AppConfig>,
) -> Response {
    if let Err(e) = state.storage.save_config(&new_cfg) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }
    *state.config.write().await = new_cfg.clone();
    Json(new_cfg).into_response()
}

async fn get_serial_ports() -> impl IntoResponse {
    Json(discover_serial_ports())
}

#[derive(Deserialize)]
struct ModbusScanRequest {
    transport: TransportConfig,
    space: RegisterSpace,
    start: u16,
    count: u16,
    timeout_ms: Option<u64>,
}

async fn post_modbus_scan(Json(req): Json<ModbusScanRequest>) -> Response {
    match scan_registers(
        &req.transport,
        req.space,
        req.start,
        req.count,
        req.timeout_ms.unwrap_or(1500),
    )
    .await
    {
        Ok(res) => Json(res).into_response(),
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response(),
    }
}

async fn get_mqtt_bridge(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await;
    let bridge = generate_mosquitto_bridge_config("<RASPBERRY_PI_LAN_IP>", &cfg.mqtt);
    Json(serde_json::json!({ "mosquitto_bridge_conf": bridge }))
}

async fn get_alert_events(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let events = state.storage.recent_alerts(50).unwrap_or_default();
    Json(events)
}

#[derive(Deserialize)]
struct TestAlertRequest {
    channel: AlertChannelConfig,
}

async fn post_test_alert(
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
            let _ = state.storage.record_alert(
                "info",
                "Test Alert Sent",
                &format!("Verified channel {}", req.channel.name),
            );
            Json(serde_json::json!({"ok": true})).into_response()
        }
        Err(e) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct WsQuery {
    topics: Option<String>,
}

async fn ws_stream(
    ws: WebSocketUpgrade,
    State(state): State<Arc<SharedState>>,
    Query(q): Query<WsQuery>,
) -> impl IntoResponse {
    let filter = q.topics.unwrap_or_else(|| "*".into());
    ws.on_upgrade(move |socket| handle_ws(socket, state, filter))
}

#[derive(Serialize)]
struct WsEnvelope<'a> {
    kind: &'a str,
    snapshot: &'a SiteSnapshot,
}

async fn handle_ws(mut socket: WebSocket, state: Arc<SharedState>, filter: String) {
    // Send immediate latest snapshot on connect
    if let Some(latest) = state.latest.read().await.clone() {
        let payload = if filter == "*" {
            serde_json::to_string(&WsEnvelope {
                kind: "snapshot",
                snapshot: &latest,
            })
        } else {
            let topics: serde_json::Map<String, serde_json::Value> = latest
                .to_topic_map()
                .into_iter()
                .filter(|(k, _)| topic_matches(&filter, k))
                .collect();
            serde_json::to_string(&serde_json::json!({
                "kind": "topics",
                "timestamp": latest.timestamp,
                "topics": topics
            }))
        };
        if let Ok(text) = payload {
            if socket.send(Message::Text(text)).await.is_err() {
                return;
            }
        }
    }

    let mut rx = state.tx.subscribe();
    while let Ok(snap) = rx.recv().await {
        let payload = if filter == "*" {
            serde_json::to_string(&WsEnvelope {
                kind: "snapshot",
                snapshot: &snap,
            })
        } else {
            let topics: serde_json::Map<String, serde_json::Value> = snap
                .to_topic_map()
                .into_iter()
                .filter(|(k, _)| topic_matches(&filter, k))
                .collect();
            serde_json::to_string(&serde_json::json!({
                "kind": "topics",
                "timestamp": snap.timestamp,
                "topics": topics
            }))
        };
        if let Ok(text) = payload {
            if socket.send(Message::Text(text)).await.is_err() {
                break;
            }
        }
    }
}

/// Seeds 14 days of realistic daily energy totals & 12 hours of 5-minute history
/// when `--seed-demo-history` is enabled and the DB is brand new.
fn seed_demo_data_if_empty(storage: &Storage) -> Result<()> {
    let now = Utc::now();
    if !storage.query_daily_totals(1)?.is_empty() {
        return Ok(());
    }
    tracing::info!("Seeding realistic US split-phase demo history into empty SQLite DB...");

    let mut batch = Vec::new();
    let start_ts = now.timestamp() - 12 * 3600;
    for step in 0..144 {
        let ts = start_ts + step * 300;
        let hour_frac = (step as f64) / 12.0; // 0..12
        let solar_bell = ((hour_frac / 12.0) * std::f64::consts::PI).sin().max(0.0);
        let pv_w = (10800.0 * solar_bell * (0.92 + 0.08 * (step as f64 * 0.4).sin())).max(0.0);
        let load_w = 3400.0 + 1800.0 * ((hour_frac - 3.0) * 0.5).sin().abs();
        let batt_w = (pv_w - load_w).clamp(-4200.0, 5200.0);
        let grid_w = load_w + batt_w - pv_w;
        let soc = (42.0 + 48.0 * (hour_frac / 12.0)).clamp(20.0, 96.0);
        let snap = SiteSnapshot {
            site_id: "home-solar".into(),
            site_name: "Home Split-Phase Solar".into(),
            timestamp: chrono::DateTime::from_timestamp(ts, 0).unwrap_or(now),
            totals: opensolar_core::TotalsMetrics {
                pv_power_w: pv_w,
                grid_power_w: grid_w,
                load_power_w: load_w,
                battery_power_w: batt_w,
                battery_soc_pct: soc,
                battery_voltage_v: 51.4 + (soc - 50.0) * 0.04,
                ..Default::default()
            },
            inverters: vec![opensolar_core::InverterMetrics {
                load_power_l1_w: load_w * 0.53,
                load_power_l2_w: load_w * 0.47,
                ..Default::default()
            }],
            battery_bank: opensolar_core::BatteryBankMetrics {
                cell_delta_mv: Some(12 + ((step % 5) as u16)),
                ..Default::default()
            },
            system: Default::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        };
        batch.push(snap);
    }
    storage.flush_snapshots(&batch)?;

    let today_date = (now - chrono::Duration::hours(8)).date_naive();
    for days_ago in (1..=14).rev() {
        let d = today_date - chrono::Duration::days(days_ago);
        let factor = 0.78 + ((days_ago as f64 * 1.1).sin().abs()) * 0.35;
        let pv = (56.0 * factor * 10.0).round() / 10.0;
        let load = (41.0 + (days_ago % 4) as f64 * 2.8 * 10.0 / 10.0).round();
        let grid_imp = ((load - pv * 0.82).max(2.4) * 10.0).round() / 10.0;
        let grid_exp = ((pv - load * 0.90).max(0.0) * 10.0).round() / 10.0;
        let savings = (load - grid_imp).max(0.0) * 0.28 + grid_exp * 0.09;
        storage.upsert_daily_totals(&DailyEnergyTotals {
            date: d.format("%Y-%m-%d").to_string(),
            pv_kwh: pv,
            grid_import_kwh: grid_imp,
            grid_export_kwh: grid_exp,
            load_kwh: load,
            battery_charge_kwh: (pv * 0.42 * 10.0).round() / 10.0,
            battery_discharge_kwh: (pv * 0.39 * 10.0).round() / 10.0,
            generator_kwh: 0.0,
            grid_import_cost_usd: (grid_imp * 0.21 * 100.0).round() / 100.0,
            grid_export_credit_usd: (grid_exp * 0.09 * 100.0).round() / 100.0,
            estimated_savings_usd: (savings * 100.0).round() / 100.0,
        })?;
    }
    Ok(())
}

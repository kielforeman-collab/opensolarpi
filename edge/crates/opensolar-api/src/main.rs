mod auth;
mod control;
mod detection;
mod ecosystem;
mod offgrid;
mod poller;
mod remote;
mod setup;
mod system;
mod voice;

use anyhow::Result;
use auth::{
    build_cors_layer, get_auth_status, get_totp_recovery_codes, post_auth_login, post_auth_logout,
    post_auth_refresh, post_auth_setup, post_auth_totp_disable, post_auth_totp_enable,
    post_auth_totp_setup, post_totp_recovery_codes_regenerate, post_totp_recovery_codes_revoke,
    require_edge_auth, EdgeAuthManager,
};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use chrono::Utc;
use clap::Parser;
use control::{
    execute_audited_write, spawn_automation_loop, spawn_forecast_loop, spawn_mqtt_set_handler,
};
use detection::{
    get_detection_scan, get_profile_verifications, post_detection_confirm, post_detection_scan,
};
use ecosystem::{
    get_ev_charger_status, get_smart_meter_status, get_spot_tariffs, get_sys_ota,
    get_sys_ota_check, get_sys_status, post_ev_charger_control, post_refresh_spot_tariffs,
    post_sys_hdmi, post_sys_hotspot_password, post_sys_os_password, post_sys_ota_apply,
    post_sys_ota_rollback, post_sys_ota_rotate_key, post_sys_wifi_provision, put_plugins_config,
    run_ota_boot_watchdog_check, spawn_ota_boot_watchdog,
};
use futures_util::{SinkExt, StreamExt};
use offgrid::{
    delete_custom_profile, get_offgrid_backup_download, get_offgrid_status, list_custom_profiles,
    load_ags_stats, post_ags_command, post_load_override, post_local_alert_dispatch,
    post_local_alert_silence, post_offgrid_backup_restore, post_offgrid_backup_run,
    post_offgrid_backup_verify, post_save_custom_profile, post_validate_profile_yaml,
    put_offgrid_config, spawn_offgrid_supervisor,
};
use opensolar_alerts::send_alert;
use opensolar_automation::{default_demo_rules, fetch_pv_forecast, AutomationEngine};
use opensolar_core::{
    compute_totals_analytics, resample_daily_totals, topic_matches, us_tariff_presets,
    AlertChannelConfig, AppConfig, AutomationRule, DailyEnergyTotals, DeviceConfig,
    DeviceSettingState, RegisterSpace, SiteSnapshot, TariffConfig, TransportConfig, WriteRequest,
    WriteSource, WriteStatus,
};
use opensolar_core::{generate_claim_code, DeviceIdentity, TailscaleLoginManager};
use opensolar_drivers::{ProfileRegistry, WritePipeline};
use opensolar_hal::{discover_serial_ports, scan_registers, BusArbitrator};
use opensolar_mqtt::{
    generate_mosquitto_bridge_config, spawn_mqtt_publisher, MqttPublishCommand, MqttSetCommand,
    MqttSettingMeta,
};
use opensolar_offgrid::{
    AgsController, HardwareGuardEngine, LocalAlertManager, OffGridLoadManager, VirtualCanBmsEngine,
};
use opensolar_storage::{HistoryPoint, Storage};
use poller::{
    refresh_settings_cache, spawn_poller, spawn_settings_cache_refresher,
    spawn_telemetry_retention_loop, SharedState,
};
use remote::{
    get_remote_status, get_tailscale_login_status, post_rotate_claim_code, post_tailscale_connect,
    post_tailscale_login_cancel, post_tailscale_login_start, post_tailscale_logout,
};
use serde::{Deserialize, Serialize};
use setup::{
    delete_paired_device, get_onboarding_qr_svg, get_paired_devices, get_setup_state,
    post_setup_claim,
};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::{broadcast, mpsc, RwLock};
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;
use voice::{get_voice_status, post_voice_text, post_voice_turn};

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
    /// Developer/simulator opt-in: when no stored config exists yet, seed
    /// Kiel's localhost sim rig (RX-12K on 15020, EG4 on 15021, RX-LFP48100
    /// on 15022) instead of the empty first-run device list. Never the
    /// default — a fresh install goes through the setup wizard. The egui
    /// app's bundled-demo mode passes this when it also starts opensolar-sim.
    #[arg(long, env = "OPENSOLAR_SIM_RIG", default_value_t = false)]
    sim_rig: bool,
}

/// The PWA shell (`/` / `index.html`, any SPA fallback returning `text/html`)
/// and the service worker itself must never be served stale: browsers + the SW
/// cache a shell under a fixed name, so a rebuild would otherwise keep rendering
/// the previous UI until the cache is manually cleared. Hashed JS/CSS assets
/// stay cacheable as usual.
async fn no_cache_shell(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    let mut res = next.run(req).await;
    let is_html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|ct| ct.to_ascii_lowercase().starts_with("text/html"))
        .unwrap_or(false);
    if is_html || path == "/" || path.ends_with("/index.html") || path.ends_with("/sw.js") {
        res.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-cache"),
        );
    }
    res
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "opensolar_api=info,opensolar_hal=info,opensolar_mqtt=info,opensolar_automation=info"
                    .into()
            }),
        )
        .init();

    let args = Args::parse();

    let data_dir = args
        .db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./data"));

    let storage = Arc::new(Storage::open(&args.db_path)?);
    let mut config = match storage.load_config()? {
        Some(c) => c,
        None => {
            // Fresh install: empty device list (setup wizard adds real
            // devices), unless the developer explicitly opted into the
            // localhost simulator rig with --sim-rig / OPENSOLAR_SIM_RIG=1.
            let default_cfg = if args.sim_rig {
                tracing::info!("No stored config: seeding developer simulator rig (--sim-rig)");
                AppConfig::sim_rig()
            } else {
                AppConfig::default()
            };
            storage.save_config(&default_cfg)?;
            default_cfg
        }
    };

    // Load or generate persistent Ed25519 device keypair under <data_dir>/keys/device.key
    let key_path = data_dir.join("keys").join("device.key");
    let identity = DeviceIdentity::load_or_generate(&key_path)?;
    let mut cfg_dirty = false;
    if config.remote.device_public_key != identity.public_key_str {
        config.remote.device_public_key = identity.public_key_str.clone();
        cfg_dirty = true;
    }
    if config.remote.claim_code.trim().is_empty() || config.remote.claim_code == "OSP-4829-RX12" {
        config.remote.claim_code = generate_claim_code();
        cfg_dirty = true;
    }
    if cfg_dirty {
        storage.save_config(&config)?;
    }

    if args.seed_demo_history {
        seed_demo_data_if_empty(&storage)?;
    }

    let mut rules = storage.load_automation_rules()?;
    if rules.is_empty() && args.seed_demo_history {
        for r in default_demo_rules() {
            storage.upsert_automation_rule(&r)?;
        }
        rules = storage.load_automation_rules()?;
    }

    let profiles = Arc::new(ProfileRegistry::load(args.profiles_dir.as_deref())?);
    tracing::info!(
        "Loaded {} hardware profiles: {:?}",
        profiles.list().len(),
        profiles.list().iter().map(|p| &p.id).collect::<Vec<_>>()
    );

    let write_pipeline = WritePipeline::new(BusArbitrator::new());
    if let Ok(counts) = storage.today_eeprom_write_counts() {
        write_pipeline.seed_daily_write_counts(counts);
    }

    let (tx, _) = broadcast::channel::<SiteSnapshot>(64);
    let mqtt_connected = Arc::new(AtomicBool::new(false));
    let (mqtt_set_tx, mqtt_set_rx) = mpsc::channel::<MqttSetCommand>(64);
    let (mqtt_pub_tx, mqtt_pub_rx) = mpsc::channel::<MqttPublishCommand>(128);

    let writable_settings: Vec<MqttSettingMeta> = config
        .devices
        .iter()
        .filter(|d| d.enabled)
        .flat_map(|dev| {
            profiles
                .get(&dev.profile_id)
                .map(|prof| {
                    prof.settings
                        .iter()
                        .map(|s| MqttSettingMeta {
                            device_id: dev.id.clone(),
                            device_name: dev.name.clone(),
                            setting: s.clone(),
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .collect();

    let initial_ags_stats = load_ags_stats(&storage);
    let auth = Arc::new(EdgeAuthManager::load_or_init(&data_dir, &storage)?);

    // Phase 1 #8: sites that already have an admin password (set up before
    // the claim flow existed) are claimed by definition — never show them
    // the first-run screen.
    if !config.remote.claimed && !auth.setup_required().await {
        config.remote.claimed = true;
        if let Err(e) = storage.save_config(&config) {
            tracing::warn!("Failed persisting claimed migration: {e}");
        }
    }

    let http_client = Arc::new(
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .pool_idle_timeout(std::time::Duration::from_secs(60))
            .build()?,
    );

    let state = Arc::new(SharedState {
        config: RwLock::new(config.clone()),
        profiles,
        storage,
        latest: RwLock::new(None),
        live_ring: RwLock::new(VecDeque::with_capacity(1800)),
        settings_cache: RwLock::new(None),
        tx: tx.clone(),
        mqtt_connected: Arc::clone(&mqtt_connected),
        write_pipeline,
        automation_engine: RwLock::new(AutomationEngine::new()),
        automation_rules: RwLock::new(rules),
        forecast: RwLock::new(None),
        spot_schedule: RwLock::new(None),
        offgrid_ags: RwLock::new(AgsController::new(initial_ags_stats)),
        offgrid_can_bms: RwLock::new(VirtualCanBmsEngine::default()),
        offgrid_loads: RwLock::new(OffGridLoadManager::default()),
        offgrid_local_alerts: RwLock::new(LocalAlertManager::default()),
        offgrid_hw_guard: Arc::new(StdMutex::new(HardwareGuardEngine::default())),
        mqtt_pub_tx,
        http_client,
        auth,
        data_dir,
        detection_scans: RwLock::new(HashMap::new()),
        tailscale_login: Arc::new(TailscaleLoginManager::new()),
        ota_lock: tokio::sync::Mutex::new(()),
        voice_turn_lock: tokio::sync::Mutex::new(()),
    });

    // Phase 1 #1: first-boot kiosk — an unclaimed Pi boots into the kiosk
    // showing the first-run QR; a claimed Pi uses the user's HDMI
    // preference. No-op on non-Pi hosts.
    {
        let cfg = state.config.read().await;
        let unclaimed = !cfg.remote.claimed && state.auth.setup_required().await;
        match opensolar_sys::reconcile_first_boot_hdmi(
            &state.data_dir,
            cfg.appliance.hdmi_mode,
            cfg.appliance.kiosk_on_first_boot,
            unclaimed,
        ) {
            Ok(Some(res)) => tracing::info!("First-boot HDMI: {}", res.message),
            Ok(None) => {}
            Err(e) => tracing::warn!("First-boot HDMI reconciliation failed: {e}"),
        }
    }

    // Derive local loopback URL for reverse-tunnel HTTP/WS forwarding
    // Clean up any leftover plaintext backup temp files from a prior crash
    let cleaned_temps =
        opensolar_offgrid::cleanup_stale_backup_temps(&state.data_dir, &config.offgrid.backup);
    if cleaned_temps > 0 {
        tracing::warn!(
            "Cleaned up {cleaned_temps} stale temporary backup staging file(s) on startup"
        );
    }

    // Enforce OTA boot watchdog early at startup: if a previous upgrade failed to confirm healthy
    // before `ota_watchdog_seconds` (e.g., crash-looping before bind), roll back `versions/current`
    // to the verified previous slot before confirming anything.
    let mut rolled_back_on_boot = false;
    match run_ota_boot_watchdog_check(&state.data_dir, &config.appliance, Utc::now()) {
        Ok(Some(res)) => {
            rolled_back_on_boot = true;
            tracing::error!(
                "OTA boot watchdog rolled back unconfirmed slot on startup to {}: {}",
                res.active_version,
                res.message
            );
            let _ =
                state
                    .storage
                    .record_alert("critical", "OTA Boot Watchdog Rollback", &res.message);
        }
        Ok(None) => {}
        Err(e) => {
            tracing::warn!("OTA startup boot watchdog check warning: {e}");
        }
    }

    spawn_poller(Arc::clone(&state));
    spawn_settings_cache_refresher(Arc::clone(&state));
    spawn_telemetry_retention_loop(Arc::clone(&state));
    spawn_ota_boot_watchdog(Arc::clone(&state));
    spawn_mqtt_publisher(
        config.mqtt.clone(),
        config.site_id.clone(),
        config.site_name.clone(),
        tx.subscribe(),
        mqtt_connected,
        Some(mqtt_set_tx),
        Some(mqtt_pub_rx),
        writable_settings,
    );
    spawn_mqtt_set_handler(Arc::clone(&state), mqtt_set_rx);
    spawn_automation_loop(Arc::clone(&state));
    spawn_forecast_loop(Arc::clone(&state));
    spawn_offgrid_supervisor(Arc::clone(&state));

    let api_router = build_api_router(Arc::clone(&state));

    let app = if args.web_dir.exists() {
        let index_file = args.web_dir.join("index.html");
        tracing::info!(
            "Serving bundled PWA frontend from {}",
            args.web_dir.display()
        );
        let web_router = Router::new()
            .fallback_service(ServeDir::new(&args.web_dir).fallback(ServeFile::new(index_file)))
            .layer(axum::middleware::from_fn(no_cache_shell));
        api_router.fallback_service(web_router)
    } else {
        tracing::warn!(
            "Web build dir {} not found — running API-only mode",
            args.web_dir.display()
        );
        api_router
    };

    // NOTE: In-process TLS is intentionally out of scope here. For HTTPS + `__Host-` Secure cookies
    // on the LAN, terminate TLS in front of this listener: the Pi image ships Caddy on :443
    // (`deploy/Caddyfile.edge`, self-signed internal CA, on-demand cert), or run nginx bound
    // to 443 -> 127.0.0.1:8080. Either way set `OPENSOLAR_TRUSTED_PROXIES=127.0.0.1` so the
    // LAN-only first-boot setup / claim gates see the real client IP through the proxy.
    // Over plain HTTP LANs, the PWA uses the Bearer token
    // returned in the login/refresh JSON body (`Authorization: Bearer` + `Sec-WebSocket-Protocol`).
    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    if !rolled_back_on_boot {
        if let Err(e) = opensolar_sys::confirm_ota_boot_health(&state.data_dir) {
            tracing::warn!("OTA boot health confirmation check warning: {e}");
        }
    }
    tracing::info!("OpenSolarPi listening on http://{}", args.bind);
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}

pub(crate) fn build_api_router(state: Arc<SharedState>) -> Router {
    Router::new()
        .route("/api/v1/health", get(get_health))
        .route("/api/v1/auth/status", get(get_auth_status))
        .route("/api/v1/auth/setup", post(post_auth_setup))
        .route("/api/v1/auth/login", post(post_auth_login))
        .route("/api/v1/auth/refresh", post(post_auth_refresh))
        .route("/api/v1/auth/logout", post(post_auth_logout))
        .route("/api/v1/auth/totp/setup", post(post_auth_totp_setup))
        .route("/api/v1/auth/totp/enable", post(post_auth_totp_enable))
        .route("/api/v1/auth/totp/disable", post(post_auth_totp_disable))
        .route(
            "/api/v1/auth/totp/recovery-codes",
            get(get_totp_recovery_codes),
        )
        .route(
            "/api/v1/auth/totp/recovery-codes/regenerate",
            post(post_totp_recovery_codes_regenerate),
        )
        .route(
            "/api/v1/auth/totp/recovery-codes/revoke",
            post(post_totp_recovery_codes_revoke),
        )
        .route("/api/v1/metrics", get(get_metrics))
        .route("/api/v1/metrics/topics", get(get_metric_topics))
        .route("/api/v1/history", get(get_history))
        .route("/api/v1/history/export.csv", get(export_history_csv))
        .route("/api/v1/totals", get(get_totals))
        .route("/api/v1/totals/resample", post(post_resample_totals))
        .route("/api/v1/totals/export.csv", get(export_totals_csv))
        .route("/api/v1/tariffs", get(get_tariffs).put(put_tariffs))
        .route("/api/v1/tariffs/presets", get(get_tariff_presets))
        .route("/api/v1/forecast", get(get_forecast))
        .route("/api/v1/forecast/refresh", post(post_refresh_forecast))
        .route("/api/v1/settings", get(get_settings))
        .route("/api/v1/settings/write", post(post_write_setting))
        .route("/api/v1/settings/:device_id/:key", put(put_device_setting))
        .route("/api/v1/settings/audit", get(get_settings_audit))
        .route(
            "/api/v1/automations",
            get(get_automations).post(post_automation),
        )
        .route(
            "/api/v1/automations/:id",
            put(put_automation).delete(delete_automation),
        )
        .route(
            "/api/v1/automations/evaluate",
            post(post_evaluate_automations),
        )
        .route("/api/v1/automations/audit", get(get_automations_audit))
        .route("/api/v1/remote/status", get(get_remote_status))
        .route(
            "/api/v1/remote/pairing/rotate",
            post(post_rotate_claim_code),
        )
        .route(
            "/api/v1/remote/tailscale/connect",
            post(post_tailscale_connect),
        )
        .route(
            "/api/v1/remote/tailscale/login/start",
            post(post_tailscale_login_start),
        )
        .route(
            "/api/v1/remote/tailscale/login/status",
            get(get_tailscale_login_status),
        )
        .route(
            "/api/v1/remote/tailscale/login/cancel",
            post(post_tailscale_login_cancel),
        )
        .route(
            "/api/v1/remote/tailscale/logout",
            post(post_tailscale_logout),
        )
        .route("/api/v1/setup/state", get(get_setup_state))
        .route(
            "/api/v1/setup/onboarding-qr.svg",
            get(get_onboarding_qr_svg),
        )
        .route("/api/v1/setup/claim", post(post_setup_claim))
        .route("/api/v1/setup/devices", get(get_paired_devices))
        .route("/api/v1/setup/devices/:id", delete(delete_paired_device))
        .route("/api/v1/sys/status", get(get_sys_status))
        .route("/api/v1/sys/hdmi", post(post_sys_hdmi))
        .route("/api/v1/sys/wifi/provision", post(post_sys_wifi_provision))
        .route("/api/v1/sys/os-password", post(post_sys_os_password))
        .route(
            "/api/v1/sys/hotspot-password",
            post(post_sys_hotspot_password),
        )
        .route("/api/v1/sys/ota", get(get_sys_ota))
        .route("/api/v1/sys/ota/check", get(get_sys_ota_check))
        .route("/api/v1/sys/ota/apply", post(post_sys_ota_apply))
        .route("/api/v1/sys/ota/rollback", post(post_sys_ota_rollback))
        .route("/api/v1/sys/ota/key", post(post_sys_ota_rotate_key))
        .route("/api/v1/plugins/config", put(put_plugins_config))
        .route("/api/v1/plugins/spot-tariffs", get(get_spot_tariffs))
        .route(
            "/api/v1/plugins/spot-tariffs/refresh",
            post(post_refresh_spot_tariffs),
        )
        .route("/api/v1/plugins/smart-meter", get(get_smart_meter_status))
        .route("/api/v1/plugins/ev-charger", get(get_ev_charger_status))
        .route(
            "/api/v1/plugins/ev-charger/control",
            post(post_ev_charger_control),
        )
        .route("/api/v1/offgrid/status", get(get_offgrid_status))
        .route("/api/v1/offgrid/config", put(put_offgrid_config))
        .route("/api/v1/offgrid/ags/command", post(post_ags_command))
        .route("/api/v1/offgrid/loads/override", post(post_load_override))
        .route(
            "/api/v1/offgrid/alerts/dispatch",
            post(post_local_alert_dispatch),
        )
        .route(
            "/api/v1/offgrid/alerts/silence",
            post(post_local_alert_silence),
        )
        .route("/api/v1/offgrid/backup/run", post(post_offgrid_backup_run))
        .route(
            "/api/v1/offgrid/backup/download",
            get(get_offgrid_backup_download),
        )
        .route(
            "/api/v1/offgrid/backup/verify",
            post(post_offgrid_backup_verify),
        )
        .route(
            "/api/v1/offgrid/backup/restore",
            post(post_offgrid_backup_restore),
        )
        .route("/api/v1/profiles", get(list_profiles))
        .route(
            "/api/v1/profiles/validate-yaml",
            post(post_validate_profile_yaml),
        )
        .route(
            "/api/v1/profiles/custom",
            post(post_save_custom_profile).get(list_custom_profiles),
        )
        .route("/api/v1/profiles/custom/:id", delete(delete_custom_profile))
        .route("/api/v1/config", get(get_config).put(put_config))
        .route("/api/v1/discovery/serial", get(get_serial_ports))
        .route("/api/v1/diagnostics/modbus-scan", post(post_modbus_scan))
        .route("/api/v1/detection/scan", post(post_detection_scan))
        .route("/api/v1/detection/scan/:id", get(get_detection_scan))
        .route("/api/v1/detection/confirm", post(post_detection_confirm))
        .route(
            "/api/v1/detection/verifications",
            get(get_profile_verifications),
        )
        .route("/api/v1/integrations/mqtt-bridge", get(get_mqtt_bridge))
        .route("/api/v1/alerts/events", get(get_alert_events))
        .route(
            "/api/v1/alerts/events/:id/resolve",
            post(post_resolve_alert_event),
        )
        .route("/api/v1/alerts/test", post(post_test_alert))
        .route("/api/v1/ws/stream", get(ws_stream))
        .route("/api/v1/voice/turn", post(post_voice_turn))
        .route("/api/v1/voice/text", post(post_voice_text))
        .route("/api/v1/voice/status", get(get_voice_status))
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state),
            require_edge_auth,
        ))
        .layer(build_cors_layer())
        .with_state(state)
}

async fn get_health(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await;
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
        "auth_enforced": true,
        "telemetry_ready": has_snap,
        "telemetry_stale": telemetry_stale,
        "telemetry_age_seconds": telemetry_age_seconds,
        "timestamp": Utc::now().to_rfc3339(),
    }))
}

async fn get_metrics(State(state): State<Arc<SharedState>>) -> Response {
    match state.latest.read().await.clone() {
        // Phase 4 #24: never serve the last good value as if it were
        // live — a stale snapshot is served marked stale with every
        // reading replaced by unknown (see SiteSnapshot::serve_view).
        Some(snap) => Json(snap.serve_view(Utc::now())).into_response(),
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
            // Phase 4 #24: topic values come from the stale-marked serving
            // projection, never the raw last-good snapshot.
            let snap = snap.serve_view(Utc::now());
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
struct HistoryQuery {
    from: Option<i64>,
    to: Option<i64>,
    step: Option<i64>,
}

const MAX_HISTORY_SPAN_S: i64 = 7 * 86_400;
const MAX_HISTORY_POINTS: usize = 5_000;

fn clamp_history_window(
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

async fn get_history(
    State(state): State<Arc<SharedState>>,
    Query(q): Query<HistoryQuery>,
) -> Response {
    let (from, to, step) = clamp_history_window(q.from, q.to, q.step, 6 * 3600);

    let storage = Arc::clone(&state.storage);
    let mut points: Vec<HistoryPoint> = tokio::task::spawn_blocking(move || {
        storage.query_history(from, to, step).unwrap_or_default()
    })
    .await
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

async fn export_history_csv(
    State(state): State<Arc<SharedState>>,
    Query(q): Query<HistoryQuery>,
) -> Response {
    let (from, to, step) = clamp_history_window(q.from, q.to, q.step.or(Some(60)), 24 * 3600);
    let storage = Arc::clone(&state.storage);

    match tokio::task::spawn_blocking(move || storage.export_history_csv(from, to, step)).await {
        Ok(Ok(csv)) => (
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
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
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
    let cfg = state.config.read().await.clone();
    let storage = Arc::clone(&state.storage);
    let all_days =
        tokio::task::spawn_blocking(move || storage.query_daily_totals(400).unwrap_or_default())
            .await
            .unwrap_or_default();
    let analytics =
        compute_totals_analytics(&all_days, Utc::now(), cfg.tz_offset_hours, &cfg.tariff);
    Json(analytics)
}

#[derive(Deserialize, Default)]
struct ResampleRequest {
    from: Option<i64>,
    to: Option<i64>,
}

async fn post_resample_totals(
    State(state): State<Arc<SharedState>>,
    body: Option<Json<ResampleRequest>>,
) -> Response {
    let req = body.map(|b| b.0).unwrap_or_default();
    let cfg = state.config.read().await.clone();
    let samples = match state.storage.query_telemetry_for_resample(req.from, req.to) {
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
    let updated_days = match state.storage.upsert_daily_totals_batch(&recomputed) {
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

async fn export_totals_csv(State(state): State<Arc<SharedState>>) -> Response {
    match state.storage.export_daily_totals_csv(365) {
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

async fn get_tariffs(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await;
    Json(cfg.tariff.clone())
}

async fn put_tariffs(
    State(state): State<Arc<SharedState>>,
    Json(new_tariff): Json<TariffConfig>,
) -> Response {
    let mut cfg = state.config.write().await;
    cfg.tariff = new_tariff.clone();
    if let Err(e) = state.storage.save_config(&cfg) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }
    Json(new_tariff).into_response()
}

async fn get_tariff_presets() -> impl IntoResponse {
    Json(us_tariff_presets())
}

async fn get_forecast(State(state): State<Arc<SharedState>>) -> Response {
    if let Some(fc) = state.forecast.read().await.clone() {
        return Json(fc).into_response();
    }
    let (fc_cfg, tz) = {
        let cfg = state.config.read().await;
        (cfg.forecast.clone(), cfg.tz_offset_hours)
    };
    let report = fetch_pv_forecast(&fc_cfg, tz).await;
    *state.forecast.write().await = Some(report.clone());
    Json(report).into_response()
}

async fn post_refresh_forecast(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let (fc_cfg, tz) = {
        let cfg = state.config.read().await;
        (cfg.forecast.clone(), cfg.tz_offset_hours)
    };
    let report = fetch_pv_forecast(&fc_cfg, tz).await;
    *state.forecast.write().await = Some(report.clone());
    Json(report)
}

// --- Phase 2: Verified Settings Control Endpoints ---

async fn get_settings(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    let cached = state.settings_cache.read().await.clone();
    let all_settings: Vec<DeviceSettingState> = match cached {
        Some(list) => list,
        None => refresh_settings_cache(&state).await,
    };
    Json(serde_json::json!({
        "read_only_mode": cfg.read_only_mode,
        "control": cfg.control,
        "mqtt_allow_setting_writes": cfg.mqtt.allow_setting_writes,
        "settings": all_settings,
    }))
}

async fn post_write_setting(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<WriteRequest>,
) -> Response {
    let res = execute_audited_write(&state, req).await;
    let status_code = match res.status {
        WriteStatus::Applied | WriteStatus::Unchanged | WriteStatus::DryRun => StatusCode::OK,
        WriteStatus::Rejected => StatusCode::FORBIDDEN,
        WriteStatus::CooldownBlocked | WriteStatus::DailyCapBlocked => {
            StatusCode::TOO_MANY_REQUESTS
        }
        WriteStatus::Mismatch | WriteStatus::TransportError => StatusCode::BAD_GATEWAY,
    };
    (status_code, Json(res)).into_response()
}

#[derive(Deserialize)]
struct PutSettingBody {
    value: f64,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    source: Option<WriteSource>,
    #[serde(default)]
    reason: Option<String>,
}

async fn put_device_setting(
    State(state): State<Arc<SharedState>>,
    Path((device_id, key)): Path<(String, String)>,
    Json(body): Json<PutSettingBody>,
) -> Response {
    let req = WriteRequest {
        device_id,
        setting_key: key,
        value: body.value,
        source: body.source.unwrap_or(WriteSource::Rest),
        dry_run: body.dry_run,
        reason: body.reason,
    };
    post_write_setting(State(state), Json(req)).await
}

async fn get_settings_audit(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let storage = Arc::clone(&state.storage);
    let audits =
        tokio::task::spawn_blocking(move || storage.recent_write_audits(100).unwrap_or_default())
            .await
            .unwrap_or_default();
    Json(audits)
}

// --- Phase 2: Local Automation Rule Engine Endpoints ---

async fn get_automations(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let rules = state.automation_rules.read().await.clone();
    let states = state.automation_engine.read().await.runtime_states();
    Json(serde_json::json!({
        "rules": rules,
        "states": states,
    }))
}

async fn post_automation(
    State(state): State<Arc<SharedState>>,
    Json(mut rule): Json<AutomationRule>,
) -> Response {
    if rule.id.trim().is_empty() {
        rule.id = format!("rule-{}", &Uuid::new_v4().to_string()[..8]);
    }
    if let Err(e) = state.storage.upsert_automation_rule(&rule) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
            .into_response();
    }
    if let Ok(reloaded) = state.storage.load_automation_rules() {
        *state.automation_rules.write().await = reloaded;
    }
    Json(rule).into_response()
}

async fn put_automation(
    State(state): State<Arc<SharedState>>,
    Path(id): Path<String>,
    Json(mut rule): Json<AutomationRule>,
) -> Response {
    rule.id = id;
    post_automation(State(state), Json(rule)).await
}

async fn delete_automation(
    State(state): State<Arc<SharedState>>,
    Path(id): Path<String>,
) -> Response {
    match state.storage.delete_automation_rule(&id) {
        Ok(deleted) => {
            if let Ok(reloaded) = state.storage.load_automation_rules() {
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

async fn post_evaluate_automations(State(state): State<Arc<SharedState>>) -> Response {
    let Some(snap) = state.latest.read().await.clone() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error": "Waiting for first hardware poll"})),
        )
            .into_response();
    };
    let cfg = state.config.read().await.clone();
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

async fn get_automations_audit(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let audits = state
        .storage
        .recent_automation_audits(100)
        .unwrap_or_default();
    Json(audits)
}

async fn list_profiles(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let list: Vec<_> = state.profiles.list().into_iter().cloned().collect();
    Json(list)
}

async fn get_config(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await.clone();
    Json(cfg.to_redacted_json())
}

fn validate_and_clamp_config(
    new_cfg: &mut AppConfig,
    existing: &AppConfig,
    profiles: &ProfileRegistry,
) -> std::result::Result<(), String> {
    new_cfg.preserve_redacted_secrets_from(existing);

    // Forbid rotating OTA release signing public key via generic PUT /api/v1/config
    if new_cfg.appliance.ota_mldsa87_public_key_hex != existing.appliance.ota_mldsa87_public_key_hex
    {
        return Err(
            "Changing appliance.ota_mldsa87_public_key_hex is forbidden via PUT /api/v1/config; use a dedicated OTA key-rotation flow."
                .into(),
        );
    }

    // Validate device IDs (non-empty, safe slug, no duplicates), profile_ids, and transport fields
    let mut seen_ids = std::collections::HashSet::new();
    for dev in &new_cfg.devices {
        let id = dev.id.trim();
        if id.is_empty()
            || id.contains('/')
            || id.contains("..")
            || id.chars().any(char::is_whitespace)
        {
            return Err(format!("Invalid device id '{}'", dev.id));
        }
        if !seen_ids.insert(id.to_string()) {
            return Err(format!("Duplicate device id '{id}'"));
        }
        if profiles.get(&dev.profile_id).is_none() {
            return Err(format!(
                "Unknown profile_id '{}' for device '{id}'",
                dev.profile_id
            ));
        }
        match &dev.transport {
            TransportConfig::ModbusTcp { host, port, .. }
            | TransportConfig::RtuOverTcp { host, port, .. } => {
                if host.trim().is_empty() || *port == 0 {
                    return Err(format!("Device '{id}' has invalid TCP transport host/port"));
                }
            }
            TransportConfig::ModbusRtu {
                port, baud_rate, ..
            }
            | TransportConfig::PassiveRs485 {
                port, baud_rate, ..
            } => {
                if port.trim().is_empty() || *baud_rate == 0 {
                    return Err(format!(
                        "Device '{id}' has invalid serial transport port/baud"
                    ));
                }
            }
        }
    }

    // Clamp control caps and polling/storage intervals to safe bounds
    new_cfg.control.default_daily_write_cap = new_cfg.control.default_daily_write_cap.clamp(1, 500);
    new_cfg.poll_interval_ms = new_cfg.poll_interval_ms.clamp(500, 30_000);
    new_cfg.storage_flush_interval_s = new_cfg.storage_flush_interval_s.clamp(5, 300);
    new_cfg.appliance.ota_watchdog_seconds = new_cfg.appliance.ota_watchdog_seconds.clamp(15, 600);

    Ok(())
}

async fn put_config(
    State(state): State<Arc<SharedState>>,
    Json(mut new_cfg): Json<AppConfig>,
) -> Response {
    // F4 race fix: validate, save, and publish under ONE config write
    // lock. Previously validation ran under a read lock, the save went
    // to SQLite, and the publish took a separate write lock — two
    // concurrent PUTs could interleave as A-save, B-save, B-publish,
    // A-publish, leaving the DB holding B while memory held A. The
    // guard is held across the `spawn_blocking` save await; that is
    // one short SQLite upsert, and no other lock is taken while it is
    // held. The settings cache is cleared after the guard drops (it
    // was never nested under the config lock anywhere).
    let mut cfg_guard = state.config.write().await;
    if let Err(msg) = validate_and_clamp_config(&mut new_cfg, &cfg_guard, &state.profiles) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": msg})),
        )
            .into_response();
    }
    let storage = Arc::clone(&state.storage);
    let cfg_to_save = new_cfg.clone();
    match tokio::task::spawn_blocking(move || storage.save_config(&cfg_to_save)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response();
        }
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({"error": e.to_string()})),
            )
                .into_response();
        }
    }
    *cfg_guard = new_cfg.clone();
    drop(cfg_guard);
    *state.settings_cache.write().await = None;
    Json(new_cfg.to_redacted_json()).into_response()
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

/// Phase 3 #21 — resolve one alert event server-side. The alert log was
/// read-only (`GET /api/v1/alerts/events` only); resolving is one-way
/// and idempotent — resolving an already-resolved event still answers
/// 200, an unknown id answers 404.
async fn post_resolve_alert_event(
    State(state): State<Arc<SharedState>>,
    Path(id): Path<i64>,
) -> Response {
    match state.storage.resolve_alert(id) {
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

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum WsClientCommand {
    SetSetting {
        device_id: String,
        setting_key: String,
        value: f64,
        #[serde(default)]
        dry_run: bool,
    },
}

async fn ws_stream(
    headers: axum::http::HeaderMap,
    ws: WebSocketUpgrade,
    State(state): State<Arc<SharedState>>,
    Query(q): Query<WsQuery>,
) -> Response {
    // Defense-in-depth: require Edge auth headers/cookie BEFORE upgrading.
    // Query `?token=` is intentionally NOT accepted on the Edge API.
    if !state.auth.is_request_authenticated(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer realm=\"OpenSolarPi\"")],
            Json(serde_json::json!({
                "error": "Authentication required for WebSocket stream",
                "auth_required": true,
            })),
        )
            .into_response();
    }
    let filter = q.topics.unwrap_or_else(|| "*".into());
    let has_v1_subprotocol = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|raw| raw.split(',').any(|p| p.trim() == "opensolar.v1"));
    let ws = if has_v1_subprotocol {
        ws.protocols(["opensolar.v1"])
    } else {
        ws
    };
    ws.on_upgrade(move |socket| handle_ws(socket, state, filter))
        .into_response()
}

#[derive(Serialize)]
struct WsEnvelope<'a> {
    kind: &'a str,
    snapshot: &'a SiteSnapshot,
}

fn format_ws_snapshot(snap: &SiteSnapshot, filter: &str) -> Option<String> {
    // Phase 4 #24: the WebSocket serves the same stale-marked projection
    // as REST — a client that connects while the poller is dead must get
    // `stale: true` with unknown values, not the frozen last-good frame.
    let snap = snap.clone().serve_view(Utc::now());
    let snap = &snap;
    if filter == "*" {
        serde_json::to_string(&WsEnvelope {
            kind: "snapshot",
            snapshot: snap,
        })
        .ok()
    } else {
        let topics: serde_json::Map<String, serde_json::Value> = snap
            .to_topic_map()
            .into_iter()
            .filter(|(k, _)| topic_matches(filter, k))
            .collect();
        serde_json::to_string(&serde_json::json!({
            "kind": "topics",
            "timestamp": snap.timestamp,
            "topics": topics
        }))
        .ok()
    }
}

async fn handle_ws(socket: WebSocket, state: Arc<SharedState>, filter: String) {
    let (mut sender, mut receiver) = socket.split();

    // Send immediate latest snapshot on connect
    if let Some(latest) = state.latest.read().await.clone() {
        if let Some(text) = format_ws_snapshot(&latest, &filter) {
            if sender.send(Message::Text(text)).await.is_err() {
                return;
            }
        }
    }

    let mut rx = state.tx.subscribe();
    loop {
        tokio::select! {
            snap_res = rx.recv() => {
                match snap_res {
                    Ok(snap) => {
                        if let Some(text) = format_ws_snapshot(&snap, &filter) {
                            if sender.send(Message::Text(text)).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            ws_msg = receiver.next() => {
                match ws_msg {
                    Some(Ok(Message::Text(txt))) => {
                        if let Ok(WsClientCommand::SetSetting { device_id, setting_key, value, dry_run }) =
                            serde_json::from_str::<WsClientCommand>(&txt)
                        {
                            let res = execute_audited_write(&state, WriteRequest {
                                device_id,
                                setting_key,
                                value,
                                source: WriteSource::WebSocket,
                                dry_run,
                                reason: Some("WebSocket control command".into()),
                            }).await;
                            let reply = serde_json::json!({
                                "kind": "write_result",
                                "result": res,
                            });
                            if let Ok(out) = serde_json::to_string(&reply) {
                                if sender.send(Message::Text(out)).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    _ => {}
                }
            }
        }
    }
}

/// Seeds 45 days of realistic daily energy totals & 12 hours of 5-minute history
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
            stale: false,
            age_seconds: 0.0,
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
    for days_ago in (1..=45).rev() {
        let d = today_date - chrono::Duration::days(days_ago);
        let factor = 0.78 + ((days_ago as f64 * 0.85).sin().abs()) * 0.35;
        let pv = (56.0 * factor * 10.0).round() / 10.0;
        let load = (41.0 + (days_ago % 4) as f64 * 2.8).round();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::SESSION_COOKIE_NAME;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::{header as ws_header, HeaderValue};
    use tokio_tungstenite::tungstenite::{Error as WsError, Message as ClientWsMsg};

    pub(crate) fn make_test_state(dir: &std::path::Path) -> Arc<SharedState> {
        std::fs::create_dir_all(dir).unwrap();
        let storage = Arc::new(Storage::open(&dir.join("test.db")).unwrap());
        let cfg = AppConfig::default();
        storage.save_config(&cfg).unwrap();
        let profiles = Arc::new(ProfileRegistry::load(None).unwrap());
        let auth = Arc::new(EdgeAuthManager::load_or_init(dir, &storage).unwrap());
        let (tx, _) = broadcast::channel::<SiteSnapshot>(16);
        let (mqtt_pub_tx, _mqtt_pub_rx) = mpsc::channel::<MqttPublishCommand>(16);
        Arc::new(SharedState {
            config: RwLock::new(cfg),
            profiles,
            storage,
            latest: RwLock::new(Some(SiteSnapshot {
                site_id: "test-site".into(),
                site_name: "Test Site".into(),
                timestamp: Utc::now(),
                stale: false,
                age_seconds: 0.0,
                totals: opensolar_core::TotalsMetrics {
                    battery_soc_pct: 64.0,
                    battery_voltage_v: 52.8,
                    pv_power_w: 2400.0,
                    load_power_w: 1100.0,
                    ..Default::default()
                },
                inverters: vec![],
                battery_bank: Default::default(),
                system: Default::default(),
                active_tou_tier: None,
                active_tou_rate_usd: None,
            })),
            live_ring: RwLock::new(VecDeque::with_capacity(16)),
            settings_cache: RwLock::new(None),
            tx,
            mqtt_connected: Arc::new(AtomicBool::new(false)),
            write_pipeline: WritePipeline::new(BusArbitrator::new()),
            automation_engine: RwLock::new(AutomationEngine::new()),
            automation_rules: RwLock::new(vec![]),
            forecast: RwLock::new(None),
            spot_schedule: RwLock::new(None),
            offgrid_ags: RwLock::new(AgsController::new(Default::default())),
            offgrid_can_bms: RwLock::new(VirtualCanBmsEngine::default()),
            offgrid_loads: RwLock::new(OffGridLoadManager::default()),
            offgrid_local_alerts: RwLock::new(LocalAlertManager::default()),
            offgrid_hw_guard: Arc::new(StdMutex::new(HardwareGuardEngine::default())),
            mqtt_pub_tx,
            http_client: Arc::new(reqwest::Client::new()),
            auth,
            data_dir: dir.to_path_buf(),
            detection_scans: RwLock::new(HashMap::new()),
            tailscale_login: Arc::new(TailscaleLoginManager::new()),
            ota_lock: tokio::sync::Mutex::new(()),
            voice_turn_lock: tokio::sync::Mutex::new(()),
        })
    }

    async fn spawn_test_server(state: Arc<SharedState>) -> std::net::SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = build_api_router(state);
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await;
        });
        addr
    }

    #[tokio::test]
    async fn ws_stream_rejects_unauthenticated_and_allows_authenticated_set_setting() {
        let dir = std::env::temp_dir().join(format!("osp_ws_auth_test_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let boot_tok = state.auth.bootstrap_token().to_string();

        // 1. Unauthenticated WS attempt -> must fail with HTTP 401 (no upgrade, no snapshot)
        let unauth_url = format!("ws://{addr}/api/v1/ws/stream");
        let err = tokio_tungstenite::connect_async(&unauth_url)
            .await
            .expect_err("Unauthenticated WS must be rejected");
        match err {
            WsError::Http(resp) => assert_eq!(resp.status(), 401),
            other => panic!("Expected HTTP 401 on unauthenticated WS, got {other:?}"),
        }

        // 2. Query ?token=<valid> MUST also be rejected with HTTP 401 on Edge API
        let query_tok_url = format!("ws://{addr}/api/v1/ws/stream?token={boot_tok}");
        let err_q = tokio_tungstenite::connect_async(&query_tok_url)
            .await
            .expect_err("Query ?token= WS must be rejected on Edge API");
        match err_q {
            WsError::Http(resp) => assert_eq!(resp.status(), 401),
            other => panic!("Expected HTTP 401 on query-token WS, got {other:?}"),
        }

        // 3. Authenticated WS with Authorization: Bearer -> receives snapshot and executes SetSetting
        let mut req = unauth_url.clone().into_client_request().unwrap();
        req.headers_mut().insert(
            ws_header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {session_tok}")).unwrap(),
        );
        let (mut ws, _) = tokio_tungstenite::connect_async(req)
            .await
            .expect("Authenticated Bearer WS must upgrade");

        let first_msg = ws.next().await.unwrap().unwrap().into_text().unwrap();
        let first_json: serde_json::Value = serde_json::from_str(&first_msg).unwrap();
        assert_eq!(first_json["kind"], "snapshot");

        let cmd = serde_json::json!({
            "kind": "set_setting",
            "device_id": "inverter_1",
            "setting_key": "work_mode",
            "value": 1.0,
            "dry_run": true
        });
        ws.send(ClientWsMsg::Text(cmd.to_string())).await.unwrap();
        let reply_txt = ws.next().await.unwrap().unwrap().into_text().unwrap();
        let reply_json: serde_json::Value = serde_json::from_str(&reply_txt).unwrap();
        assert_eq!(reply_json["kind"], "write_result");
        assert_eq!(reply_json["result"]["source"], "web_socket");
        let _ = ws.close(None).await;

        // 4. Authenticated WS via __Host-osp_session cookie -> upgrades and receives snapshot
        let mut cookie_req = unauth_url.into_client_request().unwrap();
        cookie_req.headers_mut().insert(
            ws_header::COOKIE,
            HeaderValue::from_str(&format!("{SESSION_COOKIE_NAME}={session_tok}")).unwrap(),
        );
        let (mut ws_cookie, _) = tokio_tungstenite::connect_async(cookie_req)
            .await
            .expect("Authenticated cookie WS must upgrade");
        let snap_txt = ws_cookie
            .next()
            .await
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        let snap_json: serde_json::Value = serde_json::from_str(&snap_txt).unwrap();
        assert_eq!(snap_json["kind"], "snapshot");
        let _ = ws_cookie.close(None).await;

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn admin_get_config_redacts_all_secret_fields() {
        let dir = std::env::temp_dir().join(format!("osp_cfg_redact_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);

        // Populate every secret field in AppConfig
        {
            let mut cfg = state.config.write().await;
            cfg.mqtt.password = Some("super-secret-mqtt-pass".into());
            cfg.forecast.solcast_api_key = Some("solcast-key-998877".into());
            cfg.remote.claim_code = "OSP-9999-SECRET".into();
            cfg.alert_channels.push(AlertChannelConfig {
                id: "ntfy-1".into(),
                name: "Ntfy".into(),
                kind: opensolar_core::AlertChannelKind::Ntfy,
                endpoint: "https://ntfy.example/topic".into(),
                token_or_secret: Some("ntfy-bearer-secret-42".into()),
                enabled: true,
            });
            cfg.plugins.spot_tariff.api_token = Some("amber-token-12345".into());
            cfg.plugins.smart_meter.api_token = Some("shelly-meter-token-67890".into());
            state.storage.save_config(&cfg).unwrap();
        }

        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        let resp = client
            .get(format!("http://{addr}/api/v1/config"))
            .bearer_auth(&session_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp.text().await.unwrap();

        for leaked in [
            "super-secret-mqtt-pass",
            "solcast-key-998877",
            "OSP-9999-SECRET",
            "ntfy-bearer-secret-42",
            "amber-token-12345",
            "shelly-meter-token-67890",
        ] {
            assert!(
                !body.contains(leaked),
                "GET /api/v1/config leaked secret '{leaked}'"
            );
        }

        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["mqtt"]["password"], "***");
        assert_eq!(json["forecast"]["solcast_api_key"], "***");
        assert_eq!(json["remote"]["claim_code"], "***");
        assert_eq!(json["alert_channels"][0]["token_or_secret"], "***");
        assert_eq!(json["plugins"]["spot_tariff"]["api_token"], "***");
        assert_eq!(json["plugins"]["smart_meter"]["api_token"], "***");

        // Round-tripping the redacted plugins payload through PUT /api/v1/plugins/config
        // must preserve stored tokens AND never echo plaintext secrets back in the response.
        let put_plugins_resp = client
            .put(format!("http://{addr}/api/v1/plugins/config"))
            .bearer_auth(&session_tok)
            .json(&json["plugins"])
            .send()
            .await
            .unwrap();
        assert_eq!(put_plugins_resp.status(), StatusCode::OK);
        let put_plugins_body = put_plugins_resp.text().await.unwrap();
        assert!(
            !put_plugins_body.contains("amber-token-12345"),
            "PUT /api/v1/plugins/config leaked spot_tariff.api_token"
        );
        assert!(
            !put_plugins_body.contains("shelly-meter-token-67890"),
            "PUT /api/v1/plugins/config leaked smart_meter.api_token"
        );
        let put_plugins_json: serde_json::Value = serde_json::from_str(&put_plugins_body).unwrap();
        assert_eq!(put_plugins_json["spot_tariff"]["api_token"], "***");
        assert_eq!(put_plugins_json["smart_meter"]["api_token"], "***");
        let saved_cfg = state.config.read().await;
        assert_eq!(
            saved_cfg.plugins.spot_tariff.api_token.as_deref(),
            Some("amber-token-12345")
        );
        assert_eq!(
            saved_cfg.plugins.smart_meter.api_token.as_deref(),
            Some("shelly-meter-token-67890")
        );
        drop(saved_cfg);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn get_offgrid_status_is_strictly_read_only() {
        let dir = std::env::temp_dir().join(format!("osp_offgrid_ro_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);

        // Configure conditions that WOULD mutate every engine if evaluate()/tick() were called:
        // - AGS enabled & Running (started 10m ago) -> evaluate() would accrue runtime & fuel
        // - CAN-BMS cold temp 0.0°C (heater currently false) -> evaluate() would flip heater ON
        // - Load shedding enabled with low SOC 15% -> evaluate() would shed tiers
        // - HardwareGuard enabled with low voltage 44.0V & socketcan_tx_enabled -> tick() would TX CAN frames & arm LVD
        {
            let mut cfg = state.config.write().await;
            cfg.offgrid.ags.enabled = true;
            cfg.offgrid.load_shedding.enabled = true;
            cfg.offgrid.hardware_guard.socketcan_tx_enabled = true;
            cfg.offgrid.hardware_guard.critical_shutdown_voltage_v = 46.0;
        }
        {
            let mut ags = state.offgrid_ags.write().await;
            ags.state = opensolar_offgrid::AgsRunState::Running;
            ags.run_started_at = Some(Utc::now() - chrono::Duration::minutes(10));
            ags.last_tick_at = Utc::now() - chrono::Duration::minutes(5);
        }
        {
            let mut snap = state.latest.write().await;
            if let Some(s) = snap.as_mut() {
                s.totals.battery_soc_pct = 15.0;
                s.totals.battery_voltage_v = 44.0;
                s.battery_bank.soc_pct = 15.0;
                s.battery_bank.voltage_v = 44.0;
                s.battery_bank.max_temp_c = 0.0;
            }
        }

        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        let r1: serde_json::Value = client
            .get(format!("http://{addr}/api/v1/offgrid/status"))
            .bearer_auth(&session_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let r2: serde_json::Value = client
            .get(format!("http://{addr}/api/v1/offgrid/status"))
            .bearer_auth(&session_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();

        // AGS runtime & fuel must NOT accrue from GET
        assert_eq!(r1["ags"]["stats"]["total_runtime_hours"], 0.0);
        assert_eq!(r2["ags"]["stats"]["total_runtime_hours"], 0.0);
        assert_eq!(r2["ags"]["stats"]["total_fuel_consumed"], 0.0);

        // CAN-BMS heater hysteresis must NOT flip from GET
        assert_eq!(r1["can_bms"]["heater_pad_active"], false);
        assert_eq!(r2["can_bms"]["heater_pad_active"], false);

        // Load shedding tiers must NOT flip to shed from GET
        for tier in r2["loads"]["tiers"].as_array().unwrap() {
            assert_eq!(tier["shed"], false);
        }

        // Hardware guard must send ZERO CAN frames and NOT arm LVD from GET
        assert_eq!(r1["hardware_guard"]["can_tx_count"], 0);
        assert_eq!(r2["hardware_guard"]["can_tx_count"], 0);
        assert!(r2["hardware_guard"]["sniffer_frames"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(r2["hardware_guard"]["low_voltage_countdown_s"].is_null());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ota_apply_rejects_caller_supplied_public_key_and_unconfigured_key() {
        let dir = std::env::temp_dir().join(format!("osp_ota_key_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        // Pin the key to None: release builds bake a default key in, and this
        // test must exercise the fail-closed path regardless of build env.
        state
            .config
            .write()
            .await
            .appliance
            .ota_mldsa87_public_key_hex = None;
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        // 1. Passing caller-supplied `public_key_hex` in request body must be rejected (422)
        let body_with_key = serde_json::json!({
            "manifest": {
                "version": "1.2.3",
                "channel": "stable",
                "artifact_url": "https://releases.example.com/opensolarpi",
                "sha256_hex": "0000000000000000000000000000000000000000000000000000000000000000",
                "released_at": Utc::now().to_rfc3339(),
                "release_notes": "",
                "signature_b64": "AAAA"
            },
            "public_key_hex": "0000000000000000000000000000000000000000000000000000000000000000"
        });
        let resp1 = client
            .post(format!("http://{addr}/api/v1/sys/ota/apply"))
            .bearer_auth(&session_tok)
            .json(&body_with_key)
            .send()
            .await
            .unwrap();
        assert_eq!(resp1.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // 2. Without a configured appliance.ota_mldsa87_public_key_hex, apply must fail closed (400)
        let body_no_key = serde_json::json!({
            "manifest": body_with_key["manifest"]
        });
        let resp2 = client
            .post(format!("http://{addr}/api/v1/sys/ota/apply"))
            .bearer_auth(&session_tok)
            .json(&body_no_key)
            .send()
            .await
            .unwrap();
        assert_eq!(resp2.status(), StatusCode::BAD_REQUEST);
        let err_txt = resp2.text().await.unwrap();
        assert!(err_txt.contains("not configured"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn put_config_validates_devices_clamps_limits_and_forbids_ota_key_change() {
        let dir = std::env::temp_dir().join(format!("osp_put_cfg_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();
        let url = format!("http://{addr}/api/v1/config");

        let base_cfg = state.config.read().await.clone();

        // Default config ships with no devices (Phase 2 #12), so build the
        // one-device config these validation cases exercise.
        let mut base_cfg = base_cfg;
        base_cfg.devices = vec![DeviceConfig {
            id: "inverter_1".into(),
            name: "RUiXU RX-12K".into(),
            profile_id: "ruixu_rx12k_saj_h2".into(),
            enabled: true,
            allow_writes: true,
            transport: TransportConfig::ModbusTcp {
                host: "127.0.0.1".into(),
                port: 15020,
                unit_id: 1,
            },
        }];

        // 1. Unknown profile_id -> 400
        let mut bad_prof = base_cfg.clone();
        bad_prof.devices[0].profile_id = "nonexistent_inverter_profile".into();
        let r1 = client
            .put(&url)
            .bearer_auth(&session_tok)
            .json(&bad_prof)
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::BAD_REQUEST);

        // 2. Duplicate device_id -> 400
        let mut dup_dev = base_cfg.clone();
        let clone_dev = dup_dev.devices[0].clone();
        dup_dev.devices.push(clone_dev);
        let r2 = client
            .put(&url)
            .bearer_auth(&session_tok)
            .json(&dup_dev)
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::BAD_REQUEST);

        // 3. Empty/invalid device_id -> 400
        let mut empty_dev = base_cfg.clone();
        empty_dev.devices[0].id = "".into();
        let r3 = client
            .put(&url)
            .bearer_auth(&session_tok)
            .json(&empty_dev)
            .send()
            .await
            .unwrap();
        assert_eq!(r3.status(), StatusCode::BAD_REQUEST);

        // 4. Attempting to change appliance.ota_mldsa87_public_key_hex via PUT /config -> 400
        let mut ota_key_cfg = base_cfg.clone();
        ota_key_cfg.appliance.ota_mldsa87_public_key_hex = Some("ab".repeat(2592));
        let r4 = client
            .put(&url)
            .bearer_auth(&session_tok)
            .json(&ota_key_cfg)
            .send()
            .await
            .unwrap();
        assert_eq!(r4.status(), StatusCode::BAD_REQUEST);

        // 5. Extreme caps & intervals get clamped safely
        let mut clamp_cfg = base_cfg.clone();
        clamp_cfg.control.default_daily_write_cap = u32::MAX;
        clamp_cfg.poll_interval_ms = 1;
        clamp_cfg.storage_flush_interval_s = 999_999;
        let r5 = client
            .put(&url)
            .bearer_auth(&session_tok)
            .json(&clamp_cfg)
            .send()
            .await
            .unwrap();
        assert_eq!(r5.status(), StatusCode::OK);
        let saved: serde_json::Value = r5.json().await.unwrap();
        assert_eq!(saved["control"]["default_daily_write_cap"], 500);
        assert_eq!(saved["poll_interval_ms"], 500);
        assert_eq!(saved["storage_flush_interval_s"], 300);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Phase 3 #21 — POST /api/v1/alerts/events/:id/resolve flips the
    /// stored `resolved` flag (idempotent) and 404s an unknown id.
    #[tokio::test]
    async fn alert_events_resolve_endpoint_marks_resolved() {
        let dir = std::env::temp_dir().join(format!("osp_alert_resolve_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        state
            .storage
            .record_alert("warning", "Low SOC", "Battery below 20%")
            .unwrap();
        let list: Vec<serde_json::Value> = client
            .get(format!("http://{addr}/api/v1/alerts/events"))
            .bearer_auth(&session_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["resolved"], false);
        let id = list[0]["id"].as_i64().unwrap();

        // Unknown id -> 404.
        let r404 = client
            .post(format!(
                "http://{addr}/api/v1/alerts/events/{}/resolve",
                id + 999
            ))
            .bearer_auth(&session_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(r404.status(), StatusCode::NOT_FOUND);

        // Resolve -> 200, newly_resolved true; GET shows resolved.
        let r1 = client
            .post(format!("http://{addr}/api/v1/alerts/events/{id}/resolve"))
            .bearer_auth(&session_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::OK);
        let b1: serde_json::Value = r1.json().await.unwrap();
        assert_eq!(b1["ok"], true);
        assert_eq!(b1["newly_resolved"], true);

        // Second resolve -> still 200, newly_resolved false (idempotent).
        let r2 = client
            .post(format!("http://{addr}/api/v1/alerts/events/{id}/resolve"))
            .bearer_auth(&session_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::OK);
        let b2: serde_json::Value = r2.json().await.unwrap();
        assert_eq!(b2["newly_resolved"], false);

        let list2: Vec<serde_json::Value> = client
            .get(format!("http://{addr}/api/v1/alerts/events"))
            .bearer_auth(&session_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(list2[0]["resolved"], true);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn edge_auth_rate_limit_cookie_security_refresh_and_logout_revocation() {
        let dir = std::env::temp_dir().join(format!("osp_auth_hard_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        state
            .auth
            .set_password(&state.storage, "StrongSolarPass2026!")
            .await
            .unwrap();
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let client = reqwest::Client::new();

        // 1. Login returns __Host-osp_session with HttpOnly; Secure; SameSite=Strict and 1h TTL
        let login_resp = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "StrongSolarPass2026!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(login_resp.status(), StatusCode::OK);
        let set_cookie = login_resp
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(set_cookie.starts_with("__Host-osp_session="));
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("Secure"));
        assert!(set_cookie.contains("SameSite=Strict"));
        assert!(set_cookie.contains("Max-Age=3600"));
        let login_json: serde_json::Value = login_resp.json().await.unwrap();
        let tok1 = login_json["token"].as_str().unwrap().to_string();

        // 2. Refresh rotates token & immediately revokes old token
        let ref_resp = client
            .post(format!("http://{addr}/api/v1/auth/refresh"))
            .bearer_auth(&tok1)
            .send()
            .await
            .unwrap();
        assert_eq!(ref_resp.status(), StatusCode::OK);
        let tok2 = ref_resp.json::<serde_json::Value>().await.unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();
        assert_ne!(tok1, tok2);

        let old_replay = client
            .get(format!("http://{addr}/api/v1/config"))
            .bearer_auth(&tok1)
            .send()
            .await
            .unwrap();
        assert_eq!(old_replay.status(), StatusCode::UNAUTHORIZED);

        // 3. Logout revokes tok2 immediately (replaying Bearer token fails with 401)
        let logout_resp = client
            .post(format!("http://{addr}/api/v1/auth/logout"))
            .bearer_auth(&tok2)
            .send()
            .await
            .unwrap();
        assert_eq!(logout_resp.status(), StatusCode::OK);

        let post_logout = client
            .get(format!("http://{addr}/api/v1/config"))
            .bearer_auth(&tok2)
            .send()
            .await
            .unwrap();
        assert_eq!(post_logout.status(), StatusCode::UNAUTHORIZED);

        // 4. Five failed logins trigger 429 Too Many Requests lockout
        for _ in 0..5 {
            let bad = client
                .post(format!("http://{addr}/api/v1/auth/login"))
                .header("x-forwarded-for", "198.51.100.7")
                .json(&serde_json::json!({"password": "wrong-password"}))
                .send()
                .await
                .unwrap();
            assert_eq!(bad.status(), StatusCode::UNAUTHORIZED);
        }
        let locked = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .header("x-forwarded-for", "198.51.100.7")
            .json(&serde_json::json!({"password": "StrongSolarPass2026!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(locked.status(), StatusCode::TOO_MANY_REQUESTS);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn get_history_caps_span_to_7_days_and_5000_points() {
        let dir = std::env::temp_dir().join(format!("osp_hist_cap_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let now_ts = Utc::now().timestamp();

        // Seed 6,000 raw 1-second points within a 2-hour window
        let mut batch = Vec::with_capacity(6_000);
        for i in 0..6_000i64 {
            batch.push(SiteSnapshot {
                site_id: "test-site".into(),
                site_name: "Test Site".into(),
                timestamp: chrono::DateTime::<Utc>::from_timestamp(now_ts - 6_000 + i, 0).unwrap(),
                stale: false,
                age_seconds: 0.0,
                totals: opensolar_core::TotalsMetrics {
                    pv_power_w: 1500.0,
                    load_power_w: 900.0,
                    battery_soc_pct: 80.0,
                    battery_voltage_v: 53.0,
                    ..Default::default()
                },
                inverters: vec![],
                battery_bank: Default::default(),
                system: Default::default(),
                active_tou_tier: None,
                active_tou_rate_usd: None,
            });
        }
        state.storage.flush_snapshots(&batch).unwrap();

        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        // 1. Requesting a 30-day window with step=1 must be clamped to <= 7 days and step >= ceil(7d/5000)
        let resp_wide = client
            .get(format!(
                "http://{addr}/api/v1/history?from={}&to={}&step=1",
                now_ts - 30 * 86_400,
                now_ts
            ))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(resp_wide.status(), StatusCode::OK);
        let wide_json: serde_json::Value = resp_wide.json().await.unwrap();
        let wide_span = wide_json["to"].as_i64().unwrap() - wide_json["from"].as_i64().unwrap();
        assert!(
            wide_span <= 7 * 86_400,
            "GET /history must clamp span to <= 7 days, got {wide_span}s"
        );
        assert!(wide_json["step"].as_i64().unwrap() >= 121);
        assert!(wide_json["points"].as_array().unwrap().len() <= 5_000);

        // 2. Requesting 6,000 points at step=1 must still return <= 5,000 points
        let resp_dense = client
            .get(format!(
                "http://{addr}/api/v1/history?from={}&to={}&step=1",
                now_ts - 6_000,
                now_ts
            ))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(resp_dense.status(), StatusCode::OK);
        let dense_json: serde_json::Value = resp_dense.json().await.unwrap();
        let pts = dense_json["points"].as_array().unwrap();
        assert!(
            pts.len() <= 5_000,
            "GET /history must cap returned points to <= 5,000, got {}",
            pts.len()
        );
        assert!(!pts.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn get_settings_serves_cached_copy_without_blocking_on_modbus() {
        let dir = std::env::temp_dir().join(format!("osp_settings_cache_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);

        // Populate warm settings cache with a known setting snapshot
        *state.settings_cache.write().await = Some(vec![DeviceSettingState {
            device_id: "inv_cached".into(),
            device_name: "Cached Inverter".into(),
            profile_id: "ruixu_rx12k_saj_h2".into(),
            key: "work_mode".into(),
            label: "Work Mode".into(),
            category: "Mode".into(),
            unit: None,
            description: Some("Cached setting".into()),
            address: 13824,
            current_value: Some(2.0),
            current_label: Some("Backup".into()),
            min: Some(0.0),
            max: Some(2.0),
            scale: 1.0,
            enum_values: Default::default(),
            eeprom_cooldown_s: 60,
            cooldown_remaining_s: 0,
            writes_today: 0,
            daily_write_limit: 20,
            writable: false,
        }]);

        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        let t0 = std::time::Instant::now();
        let resp = client
            .get(format!("http://{addr}/api/v1/settings"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(
            t0.elapsed() < std::time::Duration::from_millis(200),
            "Cached GET /settings must return immediately without Modbus roundtrip"
        );
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["settings"][0]["device_id"], "inv_cached");
        assert_eq!(body["settings"][0]["current_value"], 2.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ota_boot_watchdog_rolls_back_expired_unconfirmed_slot() {
        let dir = std::env::temp_dir().join(format!("osp_ota_wd_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let (signing_key, pub_hex) = opensolar_sys::generate_mldsa87_keypair();

        // Prepare two signed local release binaries (v0.1.0 good, v0.2.0 unconfirmed)
        let bin_v1 = b"#!/bin/sh\necho opensolarpi-v0.1.0\n";
        let bin_v2 = b"#!/bin/sh\necho opensolarpi-v0.2.0-broken\n";
        let p1 = dir.join("opensolarpi-0.1.0.bin");
        let p2 = dir.join("opensolarpi-0.2.0.bin");
        std::fs::write(&p1, bin_v1).unwrap();
        std::fs::write(&p2, bin_v2).unwrap();

        let sign_manifest = |version: &str, path: &std::path::Path, bytes: &[u8]| {
            let mut m = opensolar_sys::OtaReleaseManifest {
                version: version.into(),
                channel: "stable".into(),
                released_at: "2026-12-02".into(),
                artifact_url: format!("file://{}", path.display()),
                sha256_hex: opensolar_sys::sha256_hex(bytes),
                release_notes: "test".into(),
                signature_b64: String::new(),
            };
            opensolar_sys::sign_ota_manifest(&mut m, &signing_key);
            m
        };

        let offline_opts = opensolar_sys::OtaApplyOptions {
            allow_offline_file: true,
            ..Default::default()
        };

        // Install v0.1.0 and confirm it healthy
        let m1 = sign_manifest("0.1.0", &p1, bin_v1);
        opensolar_sys::apply_signed_ota_update_with_options(
            &dir,
            &m1,
            Some(&pub_hex),
            &offline_opts,
        )
        .await
        .unwrap();
        opensolar_sys::confirm_ota_boot_health(&dir).unwrap();

        // Install v0.2.0 and do NOT confirm healthy (simulating crash-looping bad upgrade)
        let m2 = sign_manifest("0.2.0", &p2, bin_v2);
        opensolar_sys::apply_signed_ota_update_with_options(
            &dir,
            &m2,
            Some(&pub_hex),
            &offline_opts,
        )
        .await
        .unwrap();

        let appliance = opensolar_core::ApplianceConfig {
            ota_mldsa87_public_key_hex: Some(pub_hex),
            ota_watchdog_seconds: 60,
            ..Default::default()
        };

        // Before deadline (+10s): must NOT roll back yet
        let before = run_ota_boot_watchdog_check(
            &dir,
            &appliance,
            Utc::now() + chrono::Duration::seconds(10),
        )
        .unwrap();
        assert!(before.is_none());

        // Past watchdog deadline (+90s) with no confirm: must roll back to verified 0.1.0
        let rolled = run_ota_boot_watchdog_check(
            &dir,
            &appliance,
            Utc::now() + chrono::Duration::seconds(90),
        )
        .unwrap()
        .expect("Expired unconfirmed OTA slot must roll back");
        assert_eq!(rolled.active_version, "0.1.0");
        assert!(rolled.verified_signature);

        let st = opensolar_sys::get_ota_state(&dir, 60).unwrap();
        assert_eq!(st.active_version, "0.1.0");
        assert!(!st.pending_health_confirm);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn edge_plain_http_login_refresh_and_ws_subprotocol_auth() {
        let dir = std::env::temp_dir().join(format!("osp_plain_http_pwa_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        // Plain HTTP client with NO cookie jar — mirrors a browser on http://<pi-ip>:8080
        // dropping the `Secure` `__Host-osp_session` cookie.
        let client = reqwest::Client::new();

        // 1. Setup admin password using bootstrap token
        let boot_tok = state.auth.bootstrap_token().to_string();
        let setup_resp = client
            .post(format!("http://{addr}/api/v1/auth/setup"))
            .json(&serde_json::json!({
                "password": "LanPlainHttpPass2026!",
                "bootstrap_token": boot_tok,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(setup_resp.status(), StatusCode::OK);

        // 2. Plain HTTP login returns Bearer token in JSON body
        let login_resp = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "LanPlainHttpPass2026!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(login_resp.status(), StatusCode::OK);
        let login_json: serde_json::Value = login_resp.json().await.unwrap();
        let tok1 = login_json["token"].as_str().unwrap().to_string();

        // 3. Protected REST call works over plain HTTP via Authorization: Bearer (no cookies)
        let cfg_resp = client
            .get(format!("http://{addr}/api/v1/config"))
            .bearer_auth(&tok1)
            .send()
            .await
            .unwrap();
        assert_eq!(cfg_resp.status(), StatusCode::OK);

        // 4. Plain HTTP refresh rotates token via Authorization: Bearer (no cookies)
        let ref_resp = client
            .post(format!("http://{addr}/api/v1/auth/refresh"))
            .bearer_auth(&tok1)
            .send()
            .await
            .unwrap();
        assert_eq!(ref_resp.status(), StatusCode::OK);
        let tok2 = ref_resp.json::<serde_json::Value>().await.unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();
        assert_ne!(tok1, tok2);

        // 5. Plain HTTP browser WebSocket authenticates via Sec-WebSocket-Protocol header
        // (no cookies, no ?token= query string) and server echoes only `opensolar.v1`
        let ws_url = format!("ws://{addr}/api/v1/ws/stream");
        let mut ws_req = ws_url.into_client_request().unwrap();
        ws_req.headers_mut().insert(
            ws_header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_str(&format!("opensolar.v1, opensolar-auth.{tok2}")).unwrap(),
        );
        let (mut ws, resp) = tokio_tungstenite::connect_async(ws_req)
            .await
            .expect("Plain HTTP WS with Sec-WebSocket-Protocol Bearer token must upgrade");
        assert_eq!(
            resp.headers()
                .get(ws_header::SEC_WEBSOCKET_PROTOCOL)
                .and_then(|v| v.to_str().ok()),
            Some("opensolar.v1"),
            "Server must negotiate only opensolar.v1 and never echo back the auth token"
        );
        let msg = ws.next().await.unwrap().unwrap().into_text().unwrap();
        let env: serde_json::Value = serde_json::from_str(&msg).unwrap();
        assert_eq!(env["kind"], "snapshot");
        let _ = ws.close(None).await;

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn first_boot_setup_without_token_from_loopback() {
        // GUI-only first boot: open the UI, set a password, done — no
        // bootstrap token, no terminal. The test server binds loopback,
        // so the request arrives from a local IP, exactly like a browser
        // on the Pi or on the LAN.
        let dir = std::env::temp_dir().join(format!("osp_gui_setup_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let client = reqwest::Client::new();

        // 1. Status says setup is required AND token-free GUI setup is
        // available from this (local) device.
        let status: serde_json::Value = client
            .get(format!("http://{addr}/api/v1/auth/status"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(status["setup_required"], true);
        assert_eq!(status["local_setup_available"], true);

        // 2. Set the admin password with NO bootstrap_token at all.
        let setup_resp = client
            .post(format!("http://{addr}/api/v1/auth/setup"))
            .json(&serde_json::json!({ "password": "GuiFirstBoot2026!" }))
            .send()
            .await
            .unwrap();
        assert_eq!(setup_resp.status(), StatusCode::OK);
        let setup_json: serde_json::Value = setup_resp.json().await.unwrap();
        assert_eq!(setup_json["authenticated"], true);
        let tok = setup_json["token"].as_str().unwrap().to_string();

        // 3. The setup session unlocks protected calls immediately.
        let cfg_resp = client
            .get(format!("http://{addr}/api/v1/config"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(cfg_resp.status(), StatusCode::OK);

        // 4. Setup is one-shot: a second setup attempt is refused, and
        // the status no longer offers token-free setup.
        let again_resp = client
            .post(format!("http://{addr}/api/v1/auth/setup"))
            .json(&serde_json::json!({ "password": "AnotherPass2026!" }))
            .send()
            .await
            .unwrap();
        assert_eq!(again_resp.status(), StatusCode::CONFLICT);
        let status2: serde_json::Value = client
            .get(format!("http://{addr}/api/v1/auth/status"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(status2["setup_required"], false);
        assert_eq!(status2["local_setup_available"], false);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hotspot_password_change_requires_reauth_and_persists_file() {
        // Phase 2 #15: the setup-hotspot PSK changes from the UI. No
        // nmcli in the test env, so the file must persist and
        // applied_live must be false — never a faked "applied".
        let dir = std::env::temp_dir().join(format!("osp_hotspot_pw_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let client = reqwest::Client::new();

        // 1. Unauthenticated: the default-deny middleware refuses first.
        let anon = client
            .post(format!("http://{addr}/api/v1/sys/hotspot-password"))
            .json(&serde_json::json!({
                "current_password": "whatever123",
                "new_password": "new-hotspot-pw",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(anon.status(), StatusCode::UNAUTHORIZED);

        // 2. Set the admin password (token-free LAN setup, loopback).
        let setup_resp = client
            .post(format!("http://{addr}/api/v1/auth/setup"))
            .json(&serde_json::json!({ "password": "HotspotAdmin2026!" }))
            .send()
            .await
            .unwrap();
        assert_eq!(setup_resp.status(), StatusCode::OK);
        let tok = setup_resp.json::<serde_json::Value>().await.unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();

        // 3. Wrong current admin password → 401 (re-auth gate).
        let wrong = client
            .post(format!("http://{addr}/api/v1/sys/hotspot-password"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({
                "current_password": "not-the-password",
                "new_password": "new-hotspot-pw",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

        // 4. Too short → 400.
        let short = client
            .post(format!("http://{addr}/api/v1/sys/hotspot-password"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({
                "current_password": "HotspotAdmin2026!",
                "new_password": "short",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(short.status(), StatusCode::BAD_REQUEST);

        // 5. Success: file written 0600, applied_live false (no nmcli).
        let ok = client
            .post(format!("http://{addr}/api/v1/sys/hotspot-password"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({
                "current_password": "HotspotAdmin2026!",
                "new_password": "new-hotspot-pw",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        let body: serde_json::Value = ok.json().await.unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["applied_live"], false);
        let pw_path = dir.join("sys").join("hotspot-password");
        assert_eq!(
            std::fs::read_to_string(&pw_path).unwrap().trim(),
            "new-hotspot-pw"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&pw_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        // 6. Sys status now reports the hotspot password as changed.
        let status: serde_json::Value = client
            .get(format!("http://{addr}/api/v1/sys/status"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(status["wifi"]["hotspot_password_is_default"], false);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn os_password_change_without_helper_is_honest_503() {
        // Phase 2 #15: without the image's root helper the endpoint must
        // say the install cannot do it (503), never pretend it worked.
        let dir = std::env::temp_dir().join(format!("osp_os_pw_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let client = reqwest::Client::new();

        let setup_resp = client
            .post(format!("http://{addr}/api/v1/auth/setup"))
            .json(&serde_json::json!({ "password": "OsPwAdmin2026!" }))
            .send()
            .await
            .unwrap();
        assert_eq!(setup_resp.status(), StatusCode::OK);
        let tok = setup_resp.json::<serde_json::Value>().await.unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();

        // Wrong current admin password → 401 before the helper is even
        // considered.
        let wrong = client
            .post(format!("http://{addr}/api/v1/sys/os-password"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({
                "current_password": "not-the-password",
                "new_password": "a-valid-new-os-password",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

        // Short new password → 400.
        let short = client
            .post(format!("http://{addr}/api/v1/sys/os-password"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({
                "current_password": "OsPwAdmin2026!",
                "new_password": "short",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(short.status(), StatusCode::BAD_REQUEST);

        // Valid request on a machine without the helper → 503 + honest
        // error (unless this test env genuinely has the helper installed,
        // in which case a real change would run — the sys-level test pins
        // the Unavailable path instead).
        if !std::path::Path::new(opensolar_sys::OS_PASSWORD_HELPER).exists() {
            let resp = client
                .post(format!("http://{addr}/api/v1/sys/os-password"))
                .bearer_auth(&tok)
                .json(&serde_json::json!({
                    "current_password": "OsPwAdmin2026!",
                    "new_password": "a-valid-new-os-password",
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
            let body: serde_json::Value = resp.json().await.unwrap();
            assert_eq!(body["unavailable"], true);
            assert!(body["error"]
                .as_str()
                .unwrap()
                .contains("not available on this install"));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ags_unsupported_dry_contact_refuses_once_without_alert_loop() {
        let dir = std::env::temp_dir().join(format!("osp_ags_drycontact_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);

        // Configure AGS enabled in InverterDryContact mode targeting a profile without generator_dry_contact_enable
        let mut cfg = state.config.read().await.clone();
        cfg.offgrid.ags.enabled = true;
        cfg.offgrid.ags.relay_mode = opensolar_core::AgsRelayMode::InverterDryContact;
        cfg.offgrid.ags.relay_target = "inverter_1".into();
        let snap = state.latest.read().await.clone();
        let now = Utc::now();

        let ags_status = {
            let mut ags = state.offgrid_ags.write().await;
            ags.apply_manual_command("start", None, now);
            ags.evaluate(&cfg.offgrid.ags, snap.as_ref(), cfg.tz_offset_hours, now)
        };

        let mut last_ags_relay: Option<bool> = None;
        let mut unsupported_latched: Option<String> = None;

        // Run 6 consecutive supervisor ticks — must refuse ONCE and record ONLY 1 alert (no loop!)
        for tick in 0..6 {
            offgrid::run_ags_actuation_tick(
                &state,
                &cfg,
                &ags_status,
                now + chrono::Duration::seconds(tick * 5),
                &mut last_ags_relay,
                &mut unsupported_latched,
            )
            .await;
        }

        let alerts = state.storage.recent_alerts(20).unwrap();
        assert_eq!(
            alerts.len(),
            1,
            "Unsupported InverterDryContact must emit exactly 1 refusal alert, not loop (got {})",
            alerts.len()
        );
        assert!(alerts[0].message.contains("generator_dry_contact_enable"));

        let fault = state.offgrid_ags.read().await.fault_reason.clone();
        assert!(
            fault
                .as_deref()
                .is_some_and(|r| r.contains("InverterDryContact")),
            "AGS fault_reason must clearly explain InverterDryContact refusal"
        );

        // PUT /api/v1/offgrid/config also rejects enabling unsupported InverterDryContact with 400
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (tok, _) = state.auth.issue_session_token().unwrap();
        let resp = reqwest::Client::new()
            .put(format!("http://{addr}/api/v1/offgrid/config"))
            .bearer_auth(&tok)
            .json(&cfg.offgrid)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Poller-death simulation (Phase 4 #24): there is no test harness
    /// that runs a real poller to death, so the simulation seeds exactly
    /// the state a dead poller leaves behind — a `latest` snapshot whose
    /// timestamp stops advancing — and asserts every serving path treats
    /// it as unknown, never as the last good value.
    #[tokio::test]
    async fn metrics_serves_stale_snapshot_as_unknown_after_threshold() {
        let dir = std::env::temp_dir().join(format!("osp_metrics_stale_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        // Healthy-looking snapshot, timestamped 30 s ago: the poller died
        // mid-day with the sun up and the battery at 64%.
        let stale_snap = SiteSnapshot {
            site_id: "test-site".into(),
            site_name: "Test Site".into(),
            timestamp: Utc::now() - chrono::Duration::seconds(30),
            stale: false,
            age_seconds: 0.0,
            totals: opensolar_core::TotalsMetrics {
                battery_soc_pct: 64.0,
                battery_voltage_v: 52.8,
                pv_power_w: 2400.0,
                load_power_w: 1100.0,
                ..Default::default()
            },
            inverters: vec![opensolar_core::InverterMetrics {
                id: "inverter_1".into(),
                name: "RUiXU RX-12K".into(),
                online: true,
                device_mode: "Online".into(),
                pv_total_power_w: 2400.0,
                grid_frequency_hz: 60.0,
                battery_soc_pct: 64.0,
                ..opensolar_core::InverterMetrics::default()
            }],
            battery_bank: opensolar_core::BatteryBankMetrics {
                soc_pct: 64.0,
                voltage_v: 52.8,
                ..Default::default()
            },
            system: Default::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        };
        *state.latest.write().await = Some(stale_snap);

        // 1. GET /api/v1/metrics serves stale + unknown, never last-good.
        let resp = client
            .get(format!("http://{addr}/api/v1/metrics"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["stale"], true, "daemon must mark the snapshot stale");
        assert!(
            body["age_seconds"].as_f64().unwrap() >= 30.0,
            "age_seconds must reflect the dead poller: {}",
            body["age_seconds"]
        );
        assert_eq!(body["totals"]["pv_power_w"], 0.0);
        assert_eq!(body["totals"]["load_power_w"], 0.0);
        assert_eq!(body["totals"]["battery_soc_pct"], 0.0);
        assert_eq!(body["totals"]["battery_voltage_v"], 0.0);
        assert_eq!(body["inverters"][0]["online"], false);
        assert_eq!(body["inverters"][0]["device_mode"], "Unknown");
        assert_eq!(body["inverters"][0]["pv_total_power_w"], 0.0);
        assert_eq!(body["battery_bank"]["soc_pct"], 0.0);

        // 2. GET /api/v1/metrics/topics serves zeroed values + staleness topics.
        let resp = client
            .get(format!("http://{addr}/api/v1/metrics/topics"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let topics: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(topics["total/pv_power"], 0.0);
        assert_eq!(topics["total/battery_state_of_charge"], 0.0);
        assert_eq!(topics["telemetry/stale"], true);
        assert!(topics["telemetry/age_seconds"].as_f64().unwrap() >= 30.0);

        // 3. GET /api/v1/health reports the staleness instead of a clean "ready".
        let resp = client
            .get(format!("http://{addr}/api/v1/health"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        let health: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(health["telemetry_ready"], true);
        assert_eq!(health["telemetry_stale"], true);
        assert!(health["telemetry_age_seconds"].as_f64().unwrap() >= 30.0);

        // 4. Fresh snapshot (poller alive) is served normally — control case.
        *state.latest.write().await = Some(SiteSnapshot {
            site_id: "test-site".into(),
            site_name: "Test Site".into(),
            timestamp: Utc::now(),
            stale: false,
            age_seconds: 0.0,
            totals: opensolar_core::TotalsMetrics {
                battery_soc_pct: 64.0,
                battery_voltage_v: 52.8,
                pv_power_w: 2400.0,
                load_power_w: 1100.0,
                ..Default::default()
            },
            inverters: vec![],
            battery_bank: Default::default(),
            system: Default::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        });
        let resp = client
            .get(format!("http://{addr}/api/v1/metrics"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["stale"], false);
        assert_eq!(body["totals"]["pv_power_w"], 2400.0);
        assert_eq!(body["totals"]["battery_soc_pct"], 64.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AGS at the API level (Phase 4 #24): the supervisor's evaluate +
    /// actuation tick run against a stale emergency-low snapshot must
    /// leave the generator stopped and never energize the relay.
    #[tokio::test]
    async fn ags_does_not_start_on_stale_snapshot_at_api_level() {
        let dir = std::env::temp_dir().join(format!("osp_ags_stale_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);

        let mut cfg = state.config.read().await.clone();
        cfg.offgrid.ags.enabled = true;
        cfg.offgrid.ags.relay_mode = opensolar_core::AgsRelayMode::DryRun;
        cfg.offgrid.ags.start_soc_pct = 20.0;
        cfg.offgrid.ags.emergency_soc_pct = 12.0;
        let now = Utc::now();

        // Frozen emergency-low snapshot: poller died with SOC at 10%.
        *state.latest.write().await = Some(SiteSnapshot {
            site_id: "test-site".into(),
            site_name: "Test Site".into(),
            timestamp: now - chrono::Duration::seconds(30),
            stale: false,
            age_seconds: 0.0,
            totals: opensolar_core::TotalsMetrics {
                battery_soc_pct: 10.0,
                battery_voltage_v: 48.0,
                load_power_w: 900.0,
                ..Default::default()
            },
            inverters: vec![],
            battery_bank: Default::default(),
            system: Default::default(),
            active_tou_tier: None,
            active_tou_rate_usd: None,
        });
        let snap = state.latest.read().await.clone();

        let ags_status = {
            let mut ags = state.offgrid_ags.write().await;
            ags.evaluate(&cfg.offgrid.ags, snap.as_ref(), cfg.tz_offset_hours, now)
        };
        assert_eq!(ags_status.state, opensolar_offgrid::AgsRunState::Stopped);
        assert!(!ags_status.relay_energized);
        assert!(ags_status.telemetry_stale);
        assert!(ags_status.active_reason.contains("Telemetry stale"));

        // One supervisor actuation tick: the relay must only ever be
        // established in the OFF state, never energized.
        let mut last_ags_relay: Option<bool> = None;
        let mut unsupported_latched: Option<String> = None;
        offgrid::run_ags_actuation_tick(
            &state,
            &cfg,
            &ags_status,
            now,
            &mut last_ags_relay,
            &mut unsupported_latched,
        )
        .await;
        assert_eq!(
            last_ags_relay,
            Some(false),
            "stale input must never energize the AGS relay"
        );
        assert_eq!(state.offgrid_ags.read().await.stats.total_starts, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ags_interlocks_ignore_offline_fuel_and_inverter_temp_and_fire_on_manual_command() {
        let dir = std::env::temp_dir().join(format!("osp_ags_interlocks_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);

        // 1. Offline fuel sensor (returns simulated 62.0% / "offline-estimate") must NOT be treated as 62% full
        let mut cfg = state.config.read().await.clone();
        cfg.offgrid.homestead.enabled = true;
        cfg.offgrid.homestead.fuel_tank_endpoint = Some("http://127.0.0.1:1/sensor/fuel".into());
        let offline_homestead = opensolar_offgrid::poll_homestead_sensors(
            &cfg.offgrid.homestead,
            &cfg.offgrid.ags,
            None,
            None,
        )
        .await;
        assert_eq!(offline_homestead.fuel_tank_source, "offline-estimate");
        let (trusted_fuel, gen_temp, warnings) =
            offgrid::resolve_ags_interlock_inputs(&cfg, &offline_homestead);
        assert!(
            trusted_fuel.is_none(),
            "Offline/simulated 62% fallback must NOT satisfy the fuel interlock"
        );
        assert!(
            gen_temp.is_none(),
            "Inverter temperature must NOT be presented as a generator temperature interlock"
        );
        assert!(
            warnings.iter().any(|w| w.contains("unavailable/untrusted")),
            "Must surface warning when configured fuel sensor is offline: {:?}",
            warnings
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("No dedicated generator temperature sensor")),
            "Must surface warning when no generator temp sensor exists: {:?}",
            warnings
        );

        // 2. Live low-fuel sensor (5.0%) trips safety interlock IMMEDIATELY on POST /api/v1/offgrid/ags/command
        let fuel_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fuel_addr = fuel_listener.local_addr().unwrap();
        let fuel_router = axum::Router::new().route(
            "/sensor/fuel",
            axum::routing::get(|| async { axum::Json(serde_json::json!({ "value": 5.0 })) }),
        );
        tokio::spawn(async move {
            let _ = axum::serve(fuel_listener, fuel_router).await;
        });

        {
            let mut c = state.config.write().await;
            c.offgrid.ags.enabled = true;
            c.offgrid.ags.min_fuel_cutoff_pct = 10.0;
            c.offgrid.homestead.enabled = true;
            c.offgrid.homestead.fuel_tank_endpoint =
                Some(format!("http://{fuel_addr}/sensor/fuel"));
        }

        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (tok, _) = state.auth.issue_session_token().unwrap();
        let resp = reqwest::Client::new()
            .post(format!("http://{addr}/api/v1/offgrid/ags/command"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({ "command": "start" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(
            body["status"]["state"], "cooling_down",
            "Manual start with live 5% fuel must trip low-fuel interlock immediately on command"
        );
        assert!(body["status"]["active_reason"]
            .as_str()
            .unwrap_or("")
            .contains("SAFETY INTERLOCK: Fuel level"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Phase 4 #31 + #28 (API level): the cabin beacon dispatch drives
    /// the GPIO pin for real and reports the actual drive result, and
    /// the off-grid status exposes per-sensor sources so the UI can
    /// badge simulated values instead of presenting them as live.
    #[tokio::test]
    async fn cabin_beacon_dispatch_reports_honest_gpio_and_homestead_sources_are_simulated() {
        let dir = std::env::temp_dir().join(format!("osp_beacon_api_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        // 1. Critical dispatch: mode goes Critical; this host has no
        // GPIO hardware, so delivered_live must be false, never faked.
        let resp = client
            .post(format!("http://{addr}/api/v1/offgrid/alerts/dispatch"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({"channel": "cabin_beacon", "severity": "critical", "message": "test"}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["entry"]["delivered_live"], false);
        assert_eq!(body["status"]["cabin_beacon_mode"], "critical");
        assert_eq!(body["status"]["cabin_beacon_gpio_ok"], false);

        // 2. Silence mutes the mode.
        let sil = client
            .post(format!("http://{addr}/api/v1/offgrid/alerts/silence"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(sil.status(), StatusCode::OK);
        let sil_body: serde_json::Value = sil.json().await.unwrap();
        assert_eq!(sil_body["status"]["cabin_beacon_mode"], "silenced");

        // 3. Off-grid status: every homestead sensor is simulated by
        // default (no endpoints configured) and says so in its source.
        let st = client
            .get(format!("http://{addr}/api/v1/offgrid/status"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(st.status(), StatusCode::OK);
        let st_body: serde_json::Value = st.json().await.unwrap();
        assert_eq!(
            st_body["homestead"]["cistern_source"],
            "simulated-homestead"
        );
        assert_eq!(
            st_body["homestead"]["fuel_tank_source"],
            "simulated-homestead"
        );
        assert_eq!(
            st_body["homestead"]["battery_room_source"],
            "simulated-ds18b20"
        );
        assert_eq!(
            st_body["homestead"]["barometric_source"],
            "simulated-homestead"
        );
        assert_eq!(
            st_body["homestead"]["outdoor_source"],
            "simulated-homestead"
        );
        assert_eq!(st_body["local_alerts"]["cabin_beacon_gpio_ok"], false);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn edge_totp_login_gate_end_to_end() {
        use crate::auth::totp_code_for_step;

        let dir = std::env::temp_dir().join(format!("osp_totp_http_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        state
            .auth
            .set_password(&state.storage, "TotpHttp2026!")
            .await
            .unwrap();
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let client = reqwest::Client::new();
        let now_step = || (chrono::Utc::now().timestamp().max(0) as u64) / 30;

        // 1. Password-only login works while TOTP is off.
        let login = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "TotpHttp2026!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(login.status(), StatusCode::OK);
        let tok = login.json::<serde_json::Value>().await.unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();

        // 2. Enrolment setup returns secret + otpauth URI + QR SVG.
        let setup = client
            .post(format!("http://{addr}/api/v1/auth/totp/setup"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(setup.status(), StatusCode::OK);
        let setup_json: serde_json::Value = setup.json().await.unwrap();
        let secret = setup_json["secret"].as_str().unwrap().to_string();
        assert!(setup_json["otpauth_uri"]
            .as_str()
            .unwrap()
            .starts_with("otpauth://totp/"));
        assert!(setup_json["qr_svg"].as_str().unwrap().contains("<svg"));

        // 3. Wrong code does not enable.
        let real_code = totp_code_for_step(&secret, now_step()).unwrap();
        let mut wrong = real_code.as_bytes().to_vec();
        wrong[5] = if wrong[5] == b'0' { b'1' } else { b'0' };
        let wrong_enable_code = String::from_utf8(wrong).unwrap();
        let bad_enable = client
            .post(format!("http://{addr}/api/v1/auth/totp/enable"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({"code": wrong_enable_code}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_enable.status(), StatusCode::BAD_REQUEST);

        // 4. Correct code enables, sets refreshed __Host-osp_session cookie, and returns a fresh session token.
        let enrol_code = totp_code_for_step(&secret, now_step() - 1).unwrap();
        let enable = client
            .post(format!("http://{addr}/api/v1/auth/totp/enable"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({"code": enrol_code}))
            .send()
            .await
            .unwrap();
        assert_eq!(enable.status(), StatusCode::OK);
        let enable_cookie = enable
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            enable_cookie.contains("__Host-osp_session=") && enable_cookie.contains("Secure"),
            "POST /totp/enable must emit refreshed __Host-osp_session cookie, got: {enable_cookie}"
        );
        let enable_json: serde_json::Value = enable.json().await.unwrap();
        assert_eq!(enable_json["totp_enabled"], true);
        let fresh_tok = enable_json["token"].as_str().unwrap().to_string();

        // 4b. Re-calling /totp/setup while 2FA is active returns 409 Conflict (never clobbers active 2FA)
        let re_setup = client
            .post(format!("http://{addr}/api/v1/auth/totp/setup"))
            .bearer_auth(&fresh_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(re_setup.status(), StatusCode::CONFLICT);

        // 5. Old token is dead; fresh token reports TOTP enabled.
        let stale = client
            .get(format!("http://{addr}/api/v1/config"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(stale.status(), StatusCode::UNAUTHORIZED);
        let status = client
            .get(format!("http://{addr}/api/v1/auth/status"))
            .bearer_auth(&fresh_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(status.status(), StatusCode::OK);
        let status_json: serde_json::Value = status.json().await.unwrap();
        assert_eq!(status_json["totp_enabled"], true);

        // 6. Login now requires the code: missing -> totp_required, wrong -> 401,
        //    next step -> 200, replaying same code -> 401!
        let no_code = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "TotpHttp2026!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(no_code.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            no_code.json::<serde_json::Value>().await.unwrap()["totp_required"],
            true
        );
        let code_now = totp_code_for_step(&secret, now_step()).unwrap();
        let mut wrong_login = code_now.as_bytes().to_vec();
        wrong_login[5] = if wrong_login[5] == b'0' { b'1' } else { b'0' };
        let wrong_login_code = String::from_utf8(wrong_login).unwrap();
        let wrong_code = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "TotpHttp2026!", "totp_code": wrong_login_code}))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong_code.status(), StatusCode::UNAUTHORIZED);
        let with_code = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "TotpHttp2026!", "totp_code": code_now}))
            .send()
            .await
            .unwrap();
        assert_eq!(with_code.status(), StatusCode::OK);

        // Replaying the exact same code at the same 30s step MUST fail (401)
        let replay = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "TotpHttp2026!", "totp_code": code_now}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            replay.status(),
            StatusCode::UNAUTHORIZED,
            "Replaying an already-consumed TOTP code must be rejected"
        );

        // 7. Disable needs the password and rate-limits bad attempts (5 fails -> 429 on 6th);
        //    succeeding on a fresh test or before lockout emits refreshed Set-Cookie.
        let bad_disable = client
            .post(format!("http://{addr}/api/v1/auth/totp/disable"))
            .bearer_auth(&fresh_tok)
            .json(&serde_json::json!({"password": "WrongPassword1"}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_disable.status(), StatusCode::BAD_REQUEST);
        let disable = client
            .post(format!("http://{addr}/api/v1/auth/totp/disable"))
            .bearer_auth(&fresh_tok)
            .json(&serde_json::json!({"password": "TotpHttp2026!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(disable.status(), StatusCode::OK);
        let disable_cookie = disable
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            disable_cookie.contains("__Host-osp_session="),
            "POST /totp/disable must emit refreshed __Host-osp_session cookie"
        );
        let disable_json: serde_json::Value = disable.json().await.unwrap();
        let post_disable_tok = disable_json["token"].as_str().unwrap().to_string();

        // 5 failed disable password attempts lock out with 429
        for _ in 0..5 {
            let r = client
                .post(format!("http://{addr}/api/v1/auth/totp/disable"))
                .bearer_auth(&post_disable_tok)
                .json(&serde_json::json!({"password": "WrongPassword1"}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        }
        let locked_disable = client
            .post(format!("http://{addr}/api/v1/auth/totp/disable"))
            .bearer_auth(&post_disable_tok)
            .json(&serde_json::json!({"password": "TotpHttp2026!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(locked_disable.status(), StatusCode::TOO_MANY_REQUESTS);

        // Note: IP 127.0.0.1 is now rate-limited for auth endpoints, so verify disable persisted directly
        assert!(!state.auth.totp_enabled().await);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Phase 4 #22, HTTP level: recovery codes are issued once at enrolment,
    /// listed (hashes never leave the server), satisfy a login exactly once,
    /// and regenerate/revoke behave — all behind auth + password gates.
    #[tokio::test]
    async fn edge_totp_recovery_codes_http_end_to_end() {
        use crate::auth::totp_code_for_step;

        let dir = std::env::temp_dir().join(format!("osp_recovery_http_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        state
            .auth
            .set_password(&state.storage, "RecoveryHttp2026!")
            .await
            .unwrap();
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let client = reqwest::Client::new();
        let now_step = || (chrono::Utc::now().timestamp().max(0) as u64) / 30;

        let login = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "RecoveryHttp2026!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(login.status(), StatusCode::OK);
        let tok = login.json::<serde_json::Value>().await.unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();

        // Recovery-code list is authenticated-only and empty while TOTP is off.
        let unauthed = client
            .get(format!("http://{addr}/api/v1/auth/totp/recovery-codes"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauthed.status(), StatusCode::UNAUTHORIZED);
        let empty_list = client
            .get(format!("http://{addr}/api/v1/auth/totp/recovery-codes"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(empty_list.status(), StatusCode::OK);
        let empty_json: serde_json::Value = empty_list.json().await.unwrap();
        assert_eq!(empty_json["totp_enabled"], false);
        assert_eq!(empty_json["remaining"], 0);

        // Enrol + enable: the enable response carries the raw codes once.
        let setup = client
            .post(format!("http://{addr}/api/v1/auth/totp/setup"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(setup.status(), StatusCode::OK);
        let setup_json: serde_json::Value = setup.json().await.unwrap();
        let secret = setup_json["secret"].as_str().unwrap().to_string();
        let enrol_code = totp_code_for_step(&secret, now_step() - 1).unwrap();
        let enable = client
            .post(format!("http://{addr}/api/v1/auth/totp/enable"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({"code": enrol_code}))
            .send()
            .await
            .unwrap();
        assert_eq!(enable.status(), StatusCode::OK);
        let enable_json: serde_json::Value = enable.json().await.unwrap();
        let codes: Vec<String> = enable_json["recovery_codes"]
            .as_array()
            .expect("Enable must return the recovery codes once")
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(codes.len(), 10);
        let fresh_tok = enable_json["token"].as_str().unwrap().to_string();

        // List shows 10 unused codes, suffixes only — no raw code, no hash.
        let list = client
            .get(format!("http://{addr}/api/v1/auth/totp/recovery-codes"))
            .bearer_auth(&fresh_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(list.status(), StatusCode::OK);
        let list_json: serde_json::Value = list.json().await.unwrap();
        assert_eq!(list_json["totp_enabled"], true);
        assert_eq!(list_json["total"], 10);
        assert_eq!(list_json["remaining"], 10);
        let listed_codes = list_json["codes"].as_array().unwrap();
        assert_eq!(listed_codes.len(), 10);
        for (i, entry) in listed_codes.iter().enumerate() {
            assert_eq!(entry["suffix"].as_str().unwrap(), &codes[i][10..14]);
            assert!(entry["used_at"].is_null());
            assert!(entry.get("hash").is_none());
        }

        // A recovery code logs in as the second factor, flags it, and the
        // remaining count drops; the same code is dead on the second try.
        let with_recovery = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": codes[0]}))
            .send()
            .await
            .unwrap();
        assert_eq!(with_recovery.status(), StatusCode::OK);
        let with_recovery_json: serde_json::Value = with_recovery.json().await.unwrap();
        assert_eq!(with_recovery_json["used_recovery_code"], true);
        assert_eq!(with_recovery_json["recovery_codes_remaining"], 9);
        let reuse = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": codes[0]}))
            .send()
            .await
            .unwrap();
        assert_eq!(reuse.status(), StatusCode::UNAUTHORIZED);
        let wrong_recovery = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": "AAAA-BBBB-CCCC"}))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong_recovery.status(), StatusCode::UNAUTHORIZED);

        // Regenerate needs the password; it kills every old code.
        let bad_regen = client
            .post(format!(
                "http://{addr}/api/v1/auth/totp/recovery-codes/regenerate"
            ))
            .bearer_auth(&fresh_tok)
            .json(&serde_json::json!({"password": "WrongPassword1"}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_regen.status(), StatusCode::UNAUTHORIZED);
        let regen = client
            .post(format!(
                "http://{addr}/api/v1/auth/totp/recovery-codes/regenerate"
            ))
            .bearer_auth(&fresh_tok)
            .json(&serde_json::json!({"password": "RecoveryHttp2026!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(regen.status(), StatusCode::OK);
        let regen_json: serde_json::Value = regen.json().await.unwrap();
        let fresh_codes: Vec<String> = regen_json["codes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(fresh_codes.len(), 10);
        assert_ne!(fresh_codes, codes);
        let old_code_dead = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": codes[1]}))
            .send()
            .await
            .unwrap();
        assert_eq!(old_code_dead.status(), StatusCode::UNAUTHORIZED);

        // Revoke one code by id, then revoke the whole set.
        let list2: serde_json::Value = client
            .get(format!("http://{addr}/api/v1/auth/totp/recovery-codes"))
            .bearer_auth(&fresh_tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let victim_id = list2["codes"][2]["id"].as_str().unwrap().to_string();
        let revoke_one = client
            .post(format!(
                "http://{addr}/api/v1/auth/totp/recovery-codes/revoke"
            ))
            .bearer_auth(&fresh_tok)
            .json(&serde_json::json!({"password": "RecoveryHttp2026!", "code_id": victim_id}))
            .send()
            .await
            .unwrap();
        assert_eq!(revoke_one.status(), StatusCode::OK);
        assert_eq!(
            revoke_one.json::<serde_json::Value>().await.unwrap()["remaining"],
            9
        );
        let revoked_dead = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(
                &serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": fresh_codes[2]}),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(revoked_dead.status(), StatusCode::UNAUTHORIZED);
        let revoke_all = client
            .post(format!(
                "http://{addr}/api/v1/auth/totp/recovery-codes/revoke"
            ))
            .bearer_auth(&fresh_tok)
            .json(&serde_json::json!({"password": "RecoveryHttp2026!"}))
            .send()
            .await
            .unwrap();
        assert_eq!(revoke_all.status(), StatusCode::OK);
        assert_eq!(
            revoke_all.json::<serde_json::Value>().await.unwrap()["remaining"],
            0
        );

        // With no codes left, a normal TOTP code still logs in.
        let code_now = totp_code_for_step(&secret, now_step()).unwrap();
        let totp_login = client
            .post(format!("http://{addr}/api/v1/auth/login"))
            .json(&serde_json::json!({"password": "RecoveryHttp2026!", "totp_code": code_now}))
            .send()
            .await
            .unwrap();
        assert_eq!(totp_login.status(), StatusCode::OK);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ota_key_rotation_requires_password_totp_and_rate_limits() {
        use crate::auth::totp_code_for_step;
        let dir = std::env::temp_dir().join(format!("osp_ota_key_auth_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        // Pin the key to None: release builds bake a default key in, and this
        // test asserts the key starts unset regardless of build env.
        state
            .config
            .write()
            .await
            .appliance
            .ota_mldsa87_public_key_hex = None;
        state
            .auth
            .set_password(&state.storage, "OtaAdminPass2026!")
            .await
            .unwrap();
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();
        let new_key = "ab".repeat(2592);

        // 1. Missing password is rejected (422 deserialize error, key unchanged)
        let missing_pw = client
            .post(format!("http://{addr}/api/v1/sys/ota/key"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({"public_key_hex": new_key}))
            .send()
            .await
            .unwrap();
        assert_eq!(missing_pw.status(), StatusCode::UNPROCESSABLE_ENTITY);

        // 2. Wrong password returns 401 and does NOT rotate key
        let wrong_pw = client
            .post(format!("http://{addr}/api/v1/sys/ota/key"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({
                "public_key_hex": new_key,
                "password": "WrongPassword99!"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong_pw.status(), StatusCode::UNAUTHORIZED);
        assert!(state
            .config
            .read()
            .await
            .appliance
            .ota_mldsa87_public_key_hex
            .is_none());

        // 3. Enable TOTP (step - 1) -> password alone returns 401 with totp_required=true
        let (secret, _, _) = state.auth.start_totp_enrolment().await.unwrap();
        let now_step = (Utc::now().timestamp().max(0) as u64) / 30;
        let code_enrol = totp_code_for_step(&secret, now_step - 1).unwrap();
        assert!(state
            .auth
            .confirm_totp_enrolment(&state.storage, &code_enrol)
            .await
            .unwrap()
            .is_some());
        let (tok2, _) = state.auth.issue_session_token().unwrap();

        let no_totp = client
            .post(format!("http://{addr}/api/v1/sys/ota/key"))
            .bearer_auth(&tok2)
            .json(&serde_json::json!({
                "public_key_hex": new_key,
                "password": "OtaAdminPass2026!"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(no_totp.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            no_totp.json::<serde_json::Value>().await.unwrap()["totp_required"],
            true
        );

        // 4. Valid password + next TOTP step rotates key
        let code_now =
            totp_code_for_step(&secret, (Utc::now().timestamp().max(0) as u64) / 30).unwrap();
        let ok = client
            .post(format!("http://{addr}/api/v1/sys/ota/key"))
            .bearer_auth(&tok2)
            .json(&serde_json::json!({
                "public_key_hex": new_key,
                "password": "OtaAdminPass2026!",
                "totp_code": code_now
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(
            state
                .config
                .read()
                .await
                .appliance
                .ota_mldsa87_public_key_hex
                .as_deref(),
            Some(new_key.as_str())
        );

        // 5. Five wrong-password attempts trigger HTTP 429 rate-limit lockout
        for _ in 0..5 {
            let r = client
                .post(format!("http://{addr}/api/v1/sys/ota/key"))
                .bearer_auth(&tok2)
                .json(&serde_json::json!({
                    "public_key_hex": "cd".repeat(32),
                    "password": "WrongPassword99!"
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        }
        let locked = client
            .post(format!("http://{addr}/api/v1/sys/ota/key"))
            .bearer_auth(&tok2)
            .json(&serde_json::json!({
                "public_key_hex": "cd".repeat(32),
                "password": "OtaAdminPass2026!",
                "totp_code": code_now
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(locked.status(), StatusCode::TOO_MANY_REQUESTS);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn no_cache_shell_marks_spa_subroutes_and_sw_uncacheable_but_leaves_hashed_assets() {
        let dir = std::env::temp_dir().join(format!("osp_nocache_{}", Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(
            dir.join("index.html"),
            "<!doctype html><html><body>app</body></html>",
        )
        .unwrap();
        std::fs::write(dir.join("sw.js"), "// service worker").unwrap();
        std::fs::write(dir.join("assets/index-abc123.js"), "console.log(1);").unwrap();

        let index_file = dir.join("index.html");
        let web_router = Router::new()
            .fallback_service(ServeDir::new(&dir).fallback(ServeFile::new(index_file)))
            .layer(axum::middleware::from_fn(no_cache_shell));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, web_router).await;
        });

        let client = reqwest::Client::new();
        for uncacheable in ["/", "/index.html", "/sw.js", "/settings", "/kiosk"] {
            let resp = client
                .get(format!("http://{addr}{uncacheable}"))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(
                resp.headers()
                    .get(header::CACHE_CONTROL)
                    .and_then(|v| v.to_str().ok()),
                Some("no-cache"),
                "Route {uncacheable} must carry Cache-Control: no-cache"
            );
        }

        let asset = client
            .get(format!("http://{addr}/assets/index-abc123.js"))
            .send()
            .await
            .unwrap();
        assert_eq!(asset.status(), StatusCode::OK);
        assert!(
            asset.headers().get(header::CACHE_CONTROL).is_none(),
            "Hashed JS asset must remain cacheable"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Phase 1 #4/#5/#8/#9 end-to-end over HTTP: unclaimed state exposes
    /// the code + onboarding URI, the QR renders, a wrong code is rejected,
    /// the typed bare code claims the site (single-use: the old code then
    /// fails, the rotated code re-pairs), the minted device token
    /// authenticates, and revoking it ends its access.
    #[tokio::test]
    async fn setup_claim_flow_single_use_and_device_token() {
        let dir = std::env::temp_dir().join(format!("osp_claim_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        {
            let mut cfg = state.config.write().await;
            cfg.remote.claim_code = "OSP-2345-6789".into();
            cfg.remote.claimed = false;
            state.storage.save_config(&cfg).unwrap();
        }
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let client = reqwest::Client::new();

        // Unclaimed: state exposes the code + onboarding URI, QR renders.
        let st: serde_json::Value = client
            .get(format!("http://{addr}/api/v1/setup/state"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(st["claimed"], false);
        assert_eq!(st["owner_exists"], false);
        assert_eq!(st["claim_code"], "OSP-2345-6789");
        assert!(st["onboarding_uri"]
            .as_str()
            .unwrap()
            .starts_with("osp://onboard?v=1&"));
        let qr = client
            .get(format!("http://{addr}/api/v1/setup/onboarding-qr.svg"))
            .send()
            .await
            .unwrap();
        assert_eq!(qr.status(), StatusCode::OK);
        assert!(qr.text().await.unwrap().contains("<svg"));

        // Wrong code -> 401 (and does not rotate the code).
        let bad = client
            .post(format!("http://{addr}/api/v1/setup/claim"))
            .json(&serde_json::json!({"claim_code": "OSP-9999-9999"}))
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), StatusCode::UNAUTHORIZED);

        // Typed bare 8-char code claims the site; device token is minted.
        let claimed: serde_json::Value = client
            .post(format!("http://{addr}/api/v1/setup/claim"))
            .json(&serde_json::json!({
                "claim_code": "23456789",
                "device_name": "Test Phone",
                "device_public_key": "ed25519:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(claimed["claimed"], true);
        let device_token = claimed["device_token"].as_str().unwrap().to_string();
        assert!(device_token.starts_with("osp_dev_"));
        let device_id = claimed["device"]["id"].as_str().unwrap().to_string();
        let session_tok = claimed["token"].as_str().unwrap().to_string();

        // Claimed: state hides the code/URI, QR is gone.
        let st2: serde_json::Value = client
            .get(format!("http://{addr}/api/v1/setup/state"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(st2["claimed"], true);
        assert_eq!(st2["owner_exists"], true);
        assert!(st2.get("claim_code").is_none());
        assert!(st2.get("onboarding_uri").is_none());
        let qr2 = client
            .get(format!("http://{addr}/api/v1/setup/onboarding-qr.svg"))
            .send()
            .await
            .unwrap();
        assert_eq!(qr2.status(), StatusCode::GONE);

        // The old code is single-use: presenting it again fails…
        let replay = client
            .post(format!("http://{addr}/api/v1/setup/claim"))
            .json(&serde_json::json!({"claim_code": "OSP-2345-6789"}))
            .send()
            .await
            .unwrap();
        assert_eq!(replay.status(), StatusCode::UNAUTHORIZED);

        // …but the rotated code (as an authenticated owner would fetch via
        // the rotate endpoint) re-pairs a second phone.
        let rotated = state.config.read().await.remote.claim_code.clone();
        assert_ne!(rotated, "OSP-2345-6789");
        let repair = client
            .post(format!("http://{addr}/api/v1/setup/claim"))
            .json(&serde_json::json!({"claim_code": rotated, "device_name": "Second Phone"}))
            .send()
            .await
            .unwrap();
        assert_eq!(repair.status(), StatusCode::OK);

        // The minted device token authenticates as owner…
        let cfg_resp = client
            .get(format!("http://{addr}/api/v1/config"))
            .header("Authorization", format!("Bearer {device_token}"))
            .send()
            .await
            .unwrap();
        assert_eq!(cfg_resp.status(), StatusCode::OK);

        // …until revoked in Settings.
        let devices: serde_json::Value = client
            .get(format!("http://{addr}/api/v1/setup/devices"))
            .header("Authorization", format!("Bearer {session_tok}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(devices.as_array().unwrap().len(), 2);
        let revoked = client
            .delete(format!("http://{addr}/api/v1/setup/devices/{device_id}"))
            .header("Authorization", format!("Bearer {session_tok}"))
            .send()
            .await
            .unwrap();
        assert_eq!(revoked.status(), StatusCode::OK);
        let locked = client
            .get(format!("http://{addr}/api/v1/config"))
            .header("Authorization", format!("Bearer {device_token}"))
            .send()
            .await
            .unwrap();
        assert_eq!(locked.status(), StatusCode::UNAUTHORIZED);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Phase 1c: the relay and its tunnel internal token are gone, so the
    /// claim guard is the LAN/loopback check alone — and it must still
    /// refuse non-LAN sources. The old relay-token test is replaced by a
    /// direct check of that gate: loopback and RFC1918 peers pass, a
    /// public (and a tailnet 100.64/10 CGNAT) peer does not. The
    /// end-to-end loopback claim is covered by
    /// `setup_claim_flow_single_use_and_device_token`.
    #[test]
    fn setup_claim_guard_rejects_non_lan_peers() {
        use std::net::{IpAddr, SocketAddr};
        let dir = std::env::temp_dir().join(format!("osp_claim_lan_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let headers = axum::http::HeaderMap::new();
        let peer = |ip: &str| SocketAddr::new(ip.parse::<IpAddr>().unwrap(), 12345);
        assert!(state.auth.is_local_request(peer("127.0.0.1"), &headers));
        assert!(state.auth.is_local_request(peer("192.168.1.42"), &headers));
        assert!(state.auth.is_local_request(peer("10.0.0.5"), &headers));
        assert!(!state.auth.is_local_request(peer("203.0.113.5"), &headers));
        // Tailnet CGNAT space is not RFC1918: claims over Tailscale are
        // refused exactly like any other non-LAN source.
        assert!(!state.auth.is_local_request(peer("100.64.0.7"), &headers));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Phase 1b #2/#6: the interactive login endpoints answer with a
    /// well-formed status payload. This host has no usable `tailscale`
    /// binary (the stub here rejects `--version`), so start fails cleanly
    /// as not-installed instead of hanging — the real login flow needs a
    /// Pi with Tailscale installed and a real account.
    #[tokio::test]
    async fn tailscale_login_status_without_binary() {
        let dir = std::env::temp_dir().join(format!("osp_tslogin_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        let status: serde_json::Value = client
            .get(format!(
                "http://{addr}/api/v1/remote/tailscale/login/status"
            ))
            .header("Authorization", format!("Bearer {session_tok}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        // No usable binary here: either idle (status read) …
        assert!(matches!(
            status["phase"].as_str(),
            Some("idle") | Some("failed")
        ));

        let start: serde_json::Value = client
            .post(format!("http://{addr}/api/v1/remote/tailscale/login/start"))
            .header("Authorization", format!("Bearer {session_tok}"))
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        // …and start reports not-installed rather than spawning anything.
        // (On a host with a real tailscale binary this would be
        // starting/waiting_login instead.)
        if start["phase"] == "failed" {
            assert_eq!(start["error_kind"], "not_installed");
        } else {
            assert!(matches!(
                start["phase"].as_str(),
                Some("starting") | Some("waiting_login") | Some("connected")
            ));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Phase 2 detection wizard end-to-end over HTTP against a virtual
    /// Modbus TCP RX-12K: POST scan (202) -> poll GET until done ->
    /// candidate shape matches the API contract -> POST confirm (201)
    /// creates the device in persisted config -> double-confirm is 409.
    #[tokio::test]
    async fn detection_scan_to_confirm_flow_over_http() {
        use opensolar_hal::{serve_modbus_tcp, RegisterBank};
        use std::time::Duration;

        let dir = std::env::temp_dir().join(format!("osp_detect_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);

        // Virtual RX-12K: holding block @16384 with live-looking values.
        let bank = Arc::new(tokio::sync::RwLock::new(RegisterBank::default()));
        {
            let mut b = bank.write().await;
            let vals: [(u16, u16); 10] = [
                (16388, 2),    // device_mode = Self-Use (Normal)
                (16390, 4020), // pv_voltage_1 = 402.0 V
                (16391, 1230), // pv_current_1 = 12.30 A
                (16392, 4800), // pv_power_1 = 4800 W
                (16404, 1210), // grid_voltage_l1 = 121.0 V
                (16405, 1205), // grid_voltage_l2 = 120.5 V
                (16406, 6001), // grid_frequency = 60.01 Hz
                (16407, 1500), // grid_power_l1 = 1500 W
                (16420, 520),  // battery_voltage = 52.0 V
                (16423, 523),  // battery_soc = 52.3 %
            ];
            for (addr, val) in vals {
                b.holding.insert(addr, val);
            }
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let virt_port = listener.local_addr().unwrap().port();
        drop(listener);
        let bind = format!("127.0.0.1:{virt_port}");
        let srv_bank = Arc::clone(&bank);
        tokio::spawn(async move {
            let _ = serve_modbus_tcp(&bind, srv_bank).await;
        });
        tokio::time::sleep(Duration::from_millis(50)).await;

        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        // 0. Unauthenticated scan must be rejected (routes sit behind edge auth).
        let unauth = client
            .post(format!("http://{addr}/api/v1/detection/scan"))
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // 1. POST scan with explicit tcp_hosts (replaces the configured-device
        // default) and no serial ports -> 202 + scan_id.
        let scan_resp = client
            .post(format!("http://{addr}/api/v1/detection/scan"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({
                "tcp_hosts": [{ "host": "127.0.0.1", "port": virt_port }],
                "serial_ports": []
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(scan_resp.status(), StatusCode::ACCEPTED);
        let scan_json: serde_json::Value = scan_resp.json().await.unwrap();
        let scan_id = scan_json["scan_id"].as_str().unwrap().to_string();
        assert!(!scan_id.is_empty());

        // 2. Unknown scan id -> 404.
        let missing = client
            .get(format!(
                "http://{addr}/api/v1/detection/scan/does-not-exist"
            ))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        // 3. Poll until done (scan runs async; virtual device answers fast).
        let mut scan: serde_json::Value = serde_json::json!({});
        for _ in 0..120 {
            scan = client
                .get(format!("http://{addr}/api/v1/detection/scan/{scan_id}"))
                .bearer_auth(&tok)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if scan["status"] == "done" {
                break;
            }
            assert_ne!(
                scan["status"], "failed",
                "detection scan failed: {}",
                scan["error"]
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        assert_eq!(scan["status"], "done");
        let candidates = scan["candidates"].as_array().unwrap();
        assert!(
            !candidates.is_empty(),
            "scan must find at least the virtual RX-12K"
        );
        let rx_idx = candidates
            .iter()
            .position(|c| c["profile_id"] == "ruixu_rx12k_saj_h2")
            .expect("RX-12K candidate must be present");
        let rx = &candidates[rx_idx];
        // Exact contract shape for a candidate.
        assert_eq!(rx["kind"], "inverter");
        assert_eq!(rx["port"], format!("127.0.0.1:{virt_port}"));
        assert_eq!(rx["transport"], "modbus_tcp");
        assert_eq!(rx["baud"], 9600);
        assert_eq!(rx["unit_id"], 1);
        let conf = rx["confidence"].as_f64().unwrap();
        assert!(
            (0.0..=1.0).contains(&conf) && conf >= 0.70,
            "RX-12K confidence must be >= 0.70, got {conf}"
        );
        assert!(rx["evidence"].as_array().unwrap().len() >= 2);
        assert!(rx["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e.as_str().unwrap_or("").contains("grid_frequency")));

        // 4. Confirm with an out-of-range index -> 400, nothing written.
        let bad_idx = client
            .post(format!("http://{addr}/api/v1/detection/confirm"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({ "scan_id": scan_id, "candidate_index": 999 }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_idx.status(), StatusCode::BAD_REQUEST);
        // Phase 2 #12: first-run defaults ship an empty device list, so
        // a failed confirm must leave zero devices behind.
        assert_eq!(state.config.read().await.devices.len(), 0);

        // 5. Confirm the RX-12K candidate -> 201 + created device.
        let confirm = client
            .post(format!("http://{addr}/api/v1/detection/confirm"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({ "scan_id": scan_id, "candidate_index": rx_idx }))
            .send()
            .await
            .unwrap();
        assert_eq!(confirm.status(), StatusCode::CREATED);
        let body: serde_json::Value = confirm.json().await.unwrap();
        let device = &body["device"];
        assert_eq!(device["profile_id"], "ruixu_rx12k_saj_h2");
        assert_eq!(device["id"], "detected-ruixu_rx12k_saj_h2");
        assert_eq!(device["transport"]["type"], "modbus_tcp");
        assert_eq!(device["transport"]["host"], "127.0.0.1");
        assert_eq!(device["transport"]["port"], virt_port);
        assert_eq!(device["transport"]["unit_id"], 1);
        assert_eq!(device["enabled"], true);
        // Wizard-detected devices are read-only until deliberately enabled.
        assert_eq!(device["allow_writes"], false);
        // Phase 3 #19: the scan match IS the verification — the confirm
        // response carries the row, for this device only.
        let mv = &body["map_verified"];
        assert_eq!(mv["device_id"], "detected-ruixu_rx12k_saj_h2");
        assert_eq!(mv["profile_id"], "ruixu_rx12k_saj_h2");
        assert_eq!(mv["method"], "live-scan");
        assert_eq!(mv["scan_id"], scan_id);
        assert!(mv["confidence"].as_f64().unwrap() >= 0.70);
        assert!(!mv["evidence"].as_array().unwrap().is_empty());
        // Phase 3 #18: no shipped profile declares a generator
        // dry-contact register, so there is no AGS pre-fill to apply.
        assert!(body["ags_prefill"].is_null());

        // 6. Device is persisted in config (same save path as PUT /config).
        let cfg: serde_json::Value = client
            .get(format!("http://{addr}/api/v1/config"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(cfg["devices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["id"] == "detected-ruixu_rx12k_saj_h2"));
        let saved = state.storage.load_config().unwrap().unwrap();
        assert!(saved
            .devices
            .iter()
            .any(|d| d.id == "detected-ruixu_rx12k_saj_h2"));

        // 7. Confirming the same candidate again -> 409 (no duplicate device).
        let again = client
            .post(format!("http://{addr}/api/v1/detection/confirm"))
            .bearer_auth(&tok)
            .json(&serde_json::json!({ "scan_id": scan_id, "candidate_index": rx_idx }))
            .send()
            .await
            .unwrap();
        assert_eq!(again.status(), StatusCode::CONFLICT);
        // Empty first-run defaults (Phase 2 #12) + the one confirmed
        // device = 1; the duplicate confirm must not add a second.
        assert_eq!(state.config.read().await.devices.len(), 1);

        // 8. Phase 3 #19: the verification row is listed, and the shipped
        // profile YAML is untouched (still register_map_verified: false).
        let verifs: serde_json::Value = client
            .get(format!("http://{addr}/api/v1/detection/verifications"))
            .bearer_auth(&tok)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let rows = verifs["verifications"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["device_id"], "detected-ruixu_rx12k_saj_h2");
        assert_eq!(rows[0]["method"], "live-scan");
        assert_eq!(rows[0]["current"], true);
        let prof = state.profiles.get("ruixu_rx12k_saj_h2").unwrap();
        assert!(!prof.register_map_verified);

        // 9. Phase 3 #19: with ONLY read_only_mode off + per-device
        // allow_writes on (the manual unverified-writes opt-in stays
        // OFF), a setting write to the scan-verified device applies —
        // the live scan lifted the map gate, nothing else.
        assert!(
            !state
                .config
                .read()
                .await
                .control
                .allow_unverified_register_writes
        );
        let mut enabled_cfg = state.config.read().await.clone();
        enabled_cfg.read_only_mode = false;
        enabled_cfg.devices[0].allow_writes = true;
        let put_cfg = client
            .put(format!("http://{addr}/api/v1/config"))
            .bearer_auth(&tok)
            .json(&enabled_cfg)
            .send()
            .await
            .unwrap();
        assert_eq!(put_cfg.status(), StatusCode::OK);
        let write = client
            .put(format!(
                "http://{addr}/api/v1/settings/detected-ruixu_rx12k_saj_h2/work_mode"
            ))
            .bearer_auth(&tok)
            .json(&serde_json::json!({ "value": 1.0 }))
            .send()
            .await
            .unwrap();
        assert_eq!(write.status(), StatusCode::OK);
        let write_body: serde_json::Value = write.json().await.unwrap();
        assert_eq!(write_body["status"], "APPLIED");
        assert_eq!(bank.read().await.holding.get(&13824), Some(&1));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn backup_download_is_auth_gated_and_streams_ospbak() {
        let dir = std::env::temp_dir().join(format!("osp_bak_dl_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        // No token → 401 (the download is admin-gated, never public).
        let unauth = client
            .get(format!("http://{addr}/api/v1/offgrid/backup/download"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // With a session token → 200 + attachment .ospbak + sha header.
        let resp = client
            .get(format!("http://{addr}/api/v1/offgrid/backup/download"))
            .bearer_auth(&session_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let cd = resp
            .headers()
            .get(axum::http::header::CONTENT_DISPOSITION)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(cd.starts_with("attachment;"), "Content-Disposition: {cd}");
        assert!(cd.contains(".ospbak"), "Content-Disposition: {cd}");
        assert!(resp.headers().contains_key("x-backup-sha256"));
        let bytes = resp.bytes().await.unwrap();
        assert!(!bytes.is_empty(), "downloaded backup must not be empty");
        // A fresh backup must also have landed in the inventory.
        let cfg = state.config.read().await.clone();
        let inv = opensolar_offgrid::list_backups(&dir, &cfg.offgrid.backup);
        assert_eq!(inv.backups.len(), 1);
        assert!(inv.backups[0].filename.ends_with(".ospbak"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ota_check_reports_unreachable_manifest_as_bad_gateway() {
        let dir = std::env::temp_dir().join(format!("osp_ota_check_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        // Point at a dead local port so the check fails deterministically
        // without depending on outside network access.
        state.config.write().await.appliance.ota_manifest_url =
            "https://127.0.0.1:1/manifest.json".to_string();
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        // Unauthenticated → 401.
        let unauth = client
            .get(format!("http://{addr}/api/v1/sys/ota/check"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        // Authenticated but manifest unreachable → 502 with an error, not a fake "up to date".
        let resp = client
            .get(format!("http://{addr}/api/v1/sys/ota/check"))
            .bearer_auth(&session_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert!(body["error"].as_str().unwrap_or("").contains("manifest"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn voice_routes_are_auth_gated() {
        let dir = std::env::temp_dir().join(format!("osp_voice_auth_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let client = reqwest::Client::new();

        // GET status without a token → 401.
        let unauth_status = client
            .get(format!("http://{addr}/api/v1/voice/status"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth_status.status(), StatusCode::UNAUTHORIZED);

        // POST turn without a token → 401 (never runs the voice binary).
        let unauth_turn = client
            .post(format!("http://{addr}/api/v1/voice/turn"))
            .body(b"RIFF\x00\x00\x00\x00WAVE".to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(unauth_turn.status(), StatusCode::UNAUTHORIZED);

        // POST text without a token → 401.
        let unauth_text = client
            .post(format!("http://{addr}/api/v1/voice/text"))
            .json(&serde_json::json!({ "text": "what is the battery at" }))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth_text.status(), StatusCode::UNAUTHORIZED);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn voice_status_returns_last_audit_entry() {
        let dir = std::env::temp_dir().join(format!("osp_voice_status_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let log_path = dir.join("voice-audit.jsonl");
        std::fs::write(
            &log_path,
            "{\"ts\":\"2026-12-07T10:00:00Z\",\"transcript\":\"what is the battery at\",\"reply\":\"Battery is at 74 percent.\"}\n",
        )
        .unwrap();
        // Point the status handler at the test log (no other test reads
        // this var).
        std::env::set_var("OPENSOLAR_VOICE_AUDIT_LOG", &log_path);
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        let resp = client
            .get(format!("http://{addr}/api/v1/voice/status"))
            .bearer_auth(&session_tok)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body["wake_word"], "hey jarvis");
        assert_eq!(body["offline_only"], true);
        assert_eq!(body["last"]["transcript"], "what is the battery at");
        assert_eq!(body["last"]["reply"], "Battery is at 74 percent.");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn voice_turn_rejects_non_wav_and_reports_missing_binary() {
        let dir = std::env::temp_dir().join(format!("osp_voice_turn_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        // Non-WAV bytes → 400, before any binary is spawned.
        let bad = client
            .post(format!("http://{addr}/api/v1/voice/turn"))
            .bearer_auth(&session_tok)
            .body(b"not a wav file at all".to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

        // A RIFF/WAVE header with a voice binary that does not exist →
        // 503 (spawn failure), not a fake turn result.
        std::env::set_var("OPENSOLAR_VOICE_BINARY", "/nonexistent/opensolarpi-voice");
        let missing = client
            .post(format!("http://{addr}/api/v1/voice/turn"))
            .bearer_auth(&session_tok)
            .body(b"RIFF\x00\x00\x00\x00WAVE".to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::SERVICE_UNAVAILABLE);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn voice_text_rejects_empty_and_reports_missing_binary() {
        let dir = std::env::temp_dir().join(format!("osp_voice_text_{}", Uuid::new_v4()));
        let state = make_test_state(&dir);
        let addr = spawn_test_server(Arc::clone(&state)).await;
        let (session_tok, _) = state.auth.issue_session_token().unwrap();
        let client = reqwest::Client::new();

        // Empty text → 400, before any binary is spawned.
        let empty = client
            .post(format!("http://{addr}/api/v1/voice/text"))
            .bearer_auth(&session_tok)
            .json(&serde_json::json!({ "text": "   " }))
            .send()
            .await
            .unwrap();
        assert_eq!(empty.status(), StatusCode::BAD_REQUEST);

        // A real question with a voice binary that does not exist →
        // 503 (spawn failure), not a fake answer.
        std::env::set_var("OPENSOLAR_VOICE_BINARY", "/nonexistent/opensolarpi-voice");
        let missing = client
            .post(format!("http://{addr}/api/v1/voice/text"))
            .bearer_auth(&session_tok)
            .json(&serde_json::json!({ "text": "what is the battery at" }))
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::SERVICE_UNAVAILABLE);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

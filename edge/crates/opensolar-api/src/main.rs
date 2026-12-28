mod auth;
mod control;
mod detection;
mod ecosystem;
mod handlers;
mod offgrid;
mod poller;
mod profile_studio;
mod remote;
mod router;
mod seed;
mod setup;
mod state;
mod system;
mod voice;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(crate) use handlers::alerts::{get_alert_events, post_resolve_alert_event, post_test_alert};
#[allow(unused_imports)]
pub(crate) use handlers::automation::{
    delete_automation, get_automations, get_automations_audit, post_automation,
    post_evaluate_automations, put_automation,
};
#[allow(unused_imports)]
pub(crate) use handlers::config::{
    get_config, get_config_defaults, get_mqtt_bridge, get_serial_ports, list_profiles,
    post_modbus_scan, put_config, validate_and_clamp_config,
};
#[allow(unused_imports)]
pub(crate) use handlers::metrics::{
    export_history_csv, export_totals_csv, get_forecast, get_health, get_history,
    get_metric_topics, get_metrics, get_tariff_presets, get_tariffs, get_totals,
    post_refresh_forecast, post_resample_totals, put_tariffs,
};
#[allow(unused_imports)]
pub(crate) use handlers::settings::{
    get_settings, get_settings_audit, post_write_setting, put_device_setting,
};
#[allow(unused_imports)]
pub(crate) use handlers::ws::ws_stream;

use anyhow::Result;
use auth::{auth_disabled_bind_refused, auth_disabled_from_env};
use auth::{
    build_cors_layer, delete_google_config, get_auth_status, get_google_callback,
    get_google_config, get_google_start, get_totp_recovery_codes, post_auth_login,
    post_auth_logout, post_auth_refresh, post_auth_setup, post_auth_totp_disable,
    post_auth_totp_enable, post_auth_totp_setup, post_local_password,
    post_totp_recovery_codes_regenerate, post_totp_recovery_codes_revoke, put_google_config,
    require_edge_auth, EdgeAuthManager,
};
use axum::extract::Request;
use axum::http::header;
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use axum::Router;
use chrono::Utc;
use clap::Parser;
use control::{spawn_automation_loop, spawn_forecast_loop, spawn_mqtt_set_handler};
use detection::{
    get_detection_scan, get_profile_verifications, post_detection_confirm, post_detection_scan,
};
use ecosystem::{
    get_ev_charger_status, get_firmware_image, get_firmware_manifest, get_smart_meter_status,
    get_spot_tariffs, get_sys_ota, get_sys_ota_check, get_sys_status, post_ev_charger_control,
    post_refresh_spot_tariffs, post_sys_hdmi, post_sys_hotspot_password, post_sys_os_password,
    post_sys_ota_apply, post_sys_ota_rollback, post_sys_ota_rotate_key, post_sys_wifi_provision,
    put_plugins_config, run_ota_boot_watchdog_check, spawn_ota_boot_watchdog,
};
use offgrid::{
    get_offgrid_backup_download, get_offgrid_status, load_ags_stats, post_ags_command,
    post_load_override, post_local_alert_dispatch, post_local_alert_silence,
    post_offgrid_backup_restore, post_offgrid_backup_run, post_offgrid_backup_verify,
    put_offgrid_config, spawn_offgrid_supervisor,
};
use opensolar_automation::{default_demo_rules, AutomationEngine};
use opensolar_core::{generate_claim_code, DeviceIdentity};
use opensolar_core::{AppConfig, DailyEnergyTotals, SiteSnapshot};
use opensolar_drivers::{ProfileRegistry, WritePipeline};
use opensolar_hal::BusArbitrator;
use opensolar_mqtt::{spawn_mqtt_publisher, MqttPublishCommand, MqttSetCommand, MqttSettingMeta};
use opensolar_offgrid::{
    AgsController, HardwareGuardEngine, LocalAlertManager, OffGridLoadManager, VirtualCanBmsEngine,
};
use opensolar_storage::Storage;
use opensolar_sys::TailscaleLoginManager;
use poller::{spawn_poller, spawn_settings_cache_refresher, spawn_telemetry_retention_loop};
use profile_studio::{
    delete_custom_profile, list_custom_profiles, post_save_custom_profile,
    post_validate_profile_yaml,
};
use remote::{
    get_remote_status, get_tailscale_login_status, post_rotate_claim_code, post_tailscale_connect,
    post_tailscale_login_cancel, post_tailscale_login_start, post_tailscale_logout,
};
use router::{build_api_router, no_cache_shell, security_headers};
use seed::seed_demo_data_if_empty;
use setup::{
    delete_paired_device, get_onboarding_qr_svg, get_paired_devices, get_setup_state,
    post_setup_claim,
};
use state::SharedState;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::{broadcast, mpsc, RwLock};
use tower_http::services::{ServeDir, ServeFile};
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
    /// Demo inverter selection for the sim rig (Dec 13 2026): profile
    /// id of the primary simulated inverter, e.g.
    /// `sunon12_sumry_ges48120` for the SUNON 12 demo. Only used when
    /// seeding a fresh database with `--sim-rig`; a stored config is
    /// never rewritten by this flag.
    #[arg(long, env = "OPENSOLAR_SIM_INVERTER")]
    sim_inverter: Option<String>,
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

    // Phase 0.1 (audit 1.4): auth-disabled mode is loopback-only, for
    // every truthy spelling of OPENSOLAR_DISABLE_AUTH — the shared
    // check in auth.rs is the single source of truth, and refusal
    // happens before any storage/poller/automation startup.
    if auth_disabled_bind_refused(&args.bind, auth_disabled_from_env()) {
        anyhow::bail!(
            "OPENSOLAR_DISABLE_AUTH is set but bind {} is not loopback — refusing to serve unauthenticated on a reachable interface (bind 127.0.0.1 or unset OPENSOLAR_DISABLE_AUTH)",
            args.bind
        );
    }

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
                AppConfig::sim_rig_with_inverter(
                    args.sim_inverter.as_deref().unwrap_or("ruixu_rx12k_saj_h2"),
                )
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
        config.remote.claim_expires_at_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
            + crate::setup::CLAIM_ROTATION_SECS;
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

    let (tx, _) = broadcast::channel::<Arc<SiteSnapshot>>(64);
    let (ws_tx, _) = broadcast::channel::<axum::extract::ws::Utf8Bytes>(64);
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

    // Phase 1.2 (audit 2.3): one shared client for the whole daemon.
    let http_client = opensolar_core::shared_http_client();

    let state = Arc::new(SharedState {
        config: state::ConfigCell::new(config.clone()),
        profiles,
        storage,
        latest: RwLock::new(None),
        latest_ws: RwLock::new(None),
        ws_tx,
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
        serving_port: std::sync::atomic::AtomicU16::new(opensolar_core::ONBOARDING_SETUP_PORT),
    });

    // Phase 1 #1: first-boot kiosk — an unclaimed Pi boots into the kiosk
    // showing the first-run QR; a claimed Pi uses the user's HDMI
    // preference. No-op on non-Pi hosts.
    {
        let cfg = state.config.load();
        let unclaimed = !cfg.remote.claimed && state.auth.setup_required().await;
        let data_dir = state.data_dir.clone();
        let (hdmi_mode, kiosk) = (cfg.appliance.hdmi_mode, cfg.appliance.kiosk_on_first_boot);
        let res = tokio::task::spawn_blocking(move || {
            opensolar_sys::reconcile_first_boot_hdmi(&data_dir, hdmi_mode, kiosk, unclaimed)
        })
        .await;
        match res {
            Ok(Ok(Some(res))) => tracing::info!("First-boot HDMI: {}", res.message),
            Ok(Ok(None)) => {}
            Ok(Err(e)) => tracing::warn!("First-boot HDMI reconciliation failed: {e}"),
            Err(e) => tracing::warn!("First-boot HDMI task failed: {e}"),
        }
    }

    // Derive local loopback URL for reverse-tunnel HTTP/WS forwarding
    // Clean up any leftover plaintext backup temp files from a prior crash
    let cleaned_temps = {
        let data_dir = state.data_dir.clone();
        let backup_cfg = config.offgrid.backup.clone();
        tokio::task::spawn_blocking(move || {
            opensolar_offgrid::cleanup_stale_backup_temps(&data_dir, &backup_cfg)
        })
        .await
        .unwrap_or(0)
    };
    if cleaned_temps > 0 {
        tracing::warn!(
            "Cleaned up {cleaned_temps} stale temporary backup staging file(s) on startup"
        );
    }

    // Enforce OTA boot watchdog early at startup: if a previous upgrade failed to confirm healthy
    // before `ota_watchdog_seconds` (e.g., crash-looping before bind), roll back `versions/current`
    // to the verified previous slot before confirming anything.
    let mut rolled_back_on_boot = false;
    let watchdog_check = {
        let data_dir = state.data_dir.clone();
        let appliance = config.appliance.clone();
        tokio::task::spawn_blocking(move || {
            run_ota_boot_watchdog_check(&data_dir, &appliance, Utc::now())
        })
        .await
        .unwrap_or_else(|e| Err(anyhow::anyhow!("OTA watchdog task failed: {e}")))
    };
    match watchdog_check {
        Ok(Some(res)) => {
            rolled_back_on_boot = true;
            tracing::error!(
                "OTA boot watchdog rolled back unconfirmed slot on startup to {}: {}",
                res.active_version,
                res.message
            );
            let _ = state
                .storage
                .record_alert_async("critical", "OTA Boot Watchdog Rollback", &res.message)
                .await;
        }
        Ok(None) => {}
        Err(e) => {
            tracing::warn!("OTA startup boot watchdog check warning: {e}");
        }
    }

    // Phase 1.2 graceful shutdown (audit 2.1): SIGTERM/SIGINT stops
    // accepting, signals the poller to flush telemetry, joins/aborts
    // background tasks, checkpoints the WAL and magic-closes the
    // hardware watchdog — instead of dying mid-flush.
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let poller_handle = spawn_poller(Arc::clone(&state), shutdown_rx);
    let mut task_handles = vec![
        spawn_settings_cache_refresher(Arc::clone(&state)),
        spawn_telemetry_retention_loop(Arc::clone(&state)),
        spawn_ota_boot_watchdog(Arc::clone(&state)),
        spawn_mqtt_publisher(
            config.mqtt.clone(),
            config.site_id.clone(),
            config.site_name.clone(),
            tx.subscribe(),
            mqtt_connected,
            Some(mqtt_set_tx),
            Some(mqtt_pub_rx),
            writable_settings,
        ),
        spawn_mqtt_set_handler(Arc::clone(&state), mqtt_set_rx),
        spawn_automation_loop(Arc::clone(&state)),
        spawn_forecast_loop(Arc::clone(&state)),
        spawn_offgrid_supervisor(Arc::clone(&state)),
    ];

    let api_router = build_api_router(Arc::clone(&state));

    let app = if args.web_dir.exists() {
        let index_file = args.web_dir.join("index.html");
        tracing::info!(
            "Serving bundled PWA frontend from {}",
            args.web_dir.display()
        );
        let web_router = Router::new()
            .fallback_service(ServeDir::new(&args.web_dir).fallback(ServeFile::new(index_file)))
            .layer(axum::middleware::from_fn(no_cache_shell))
            .layer(axum::middleware::from_fn(security_headers));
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
    // Record the *actual* bound port (handles `--bind …:0` too) so
    // the onboarding QR / setup link points at the serving port,
    // not a hardcoded 8080.
    if let Ok(addr) = listener.local_addr() {
        state
            .serving_port
            .store(addr.port(), std::sync::atomic::Ordering::Relaxed);
    }
    if !rolled_back_on_boot {
        let data_dir = state.data_dir.clone();
        let res =
            tokio::task::spawn_blocking(move || opensolar_sys::confirm_ota_boot_health(&data_dir))
                .await;
        match res {
            Ok(Err(e)) => {
                tracing::warn!("OTA boot health confirmation check warning: {e}")
            }
            Err(e) => tracing::warn!("OTA boot health task failed: {e}"),
            Ok(Ok(())) => {}
        }
    }
    tracing::info!("OpenSolarPi listening on http://{}", args.bind);
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        tracing::info!("Shutdown signal received; draining");
        let _ = shutdown_tx.send(true);
    })
    .await?;

    // Poller flushes telemetry on shutdown; give it a bounded join.
    match tokio::time::timeout(std::time::Duration::from_secs(15), poller_handle).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!("Poller task failed during shutdown: {e}"),
        Err(_) => tracing::warn!("Poller did not finish shutdown flush within 15s"),
    }
    for handle in task_handles.drain(..) {
        handle.abort();
    }
    // Kill/reap persistent gpioset holders (§3.7#3) so they are not
    // orphaned holding GPIO lines after SIGTERM.
    let _ = tokio::task::spawn_blocking(opensolar_offgrid::shutdown_gpio_holders).await;
    if let Err(e) = state.storage.checkpoint_wal_async().await {
        tracing::warn!("WAL checkpoint on shutdown failed: {e}");
    }
    // Hardware watchdog magic-close ('V') so a clean systemd stop
    // does not trigger a watchdog reboot.
    {
        let hw = Arc::clone(&state.offgrid_hw_guard);
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(mut guard) = hw.lock() {
                guard.close_watchdog();
            }
        })
        .await;
    }
    tracing::info!("OpenSolarPi shutdown complete");
    Ok(())
}

/// SIGTERM (systemd) or SIGINT (Ctrl-C) — whichever arrives first.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(e) => {
                tracing::warn!("Cannot install SIGTERM handler: {e}");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

//! HTTP router + shell middleware (Phase 2.1: split out of main.rs).

#[allow(unused_imports)]
use crate::*;

/// The PWA shell (`/` / `index.html`, any SPA fallback returning `text/html`)
/// and the service worker itself must never be served stale: browsers + the SW
/// cache a shell under a fixed name, so a rebuild would otherwise keep rendering
/// the previous UI until the cache is manually cleared. Hashed JS/CSS assets
/// stay cacheable as usual.
pub(crate) async fn security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, header::HeaderValue::from_static("default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self' ws: wss:; object-src 'none'; base-uri 'self'; frame-ancestors 'none'; form-action 'self'"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::X_FRAME_OPTIONS,
        header::HeaderValue::from_static("DENY"),
    );
    h.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        header::HeaderName::from_static("permissions-policy"),
        header::HeaderValue::from_static("camera=(self), microphone=(self), geolocation=()"),
    );
    res
}
pub(crate) async fn no_cache_shell(req: Request, next: Next) -> Response {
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

pub(crate) fn build_api_router(state: Arc<SharedState>) -> Router {
    Router::new()
        .route("/api/v1/health", get(get_health))
        .route("/api/v1/auth/status", get(get_auth_status))
        .route("/api/v1/auth/setup", post(post_auth_setup))
        .route("/api/v1/auth/login", post(post_auth_login))
        .route("/api/v1/auth/refresh", post(post_auth_refresh))
        .route("/api/v1/auth/logout", post(post_auth_logout))
        .route("/api/v1/auth/google/start", get(get_google_start))
        .route("/api/v1/auth/google/callback", get(get_google_callback))
        // Admin-gated (not in the public allowlist): Settings → Security
        // Google client config; the secret is never returned.
        .route(
            "/api/v1/auth/google/config",
            get(get_google_config)
                .put(put_google_config)
                .delete(delete_google_config),
        )
        .route("/api/v1/auth/local-password", post(post_local_password))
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
        .route(
            "/api/v1/settings/{device_id}/{key}",
            put(put_device_setting),
        )
        .route("/api/v1/settings/audit", get(get_settings_audit))
        .route(
            "/api/v1/automations",
            get(get_automations).post(post_automation),
        )
        .route(
            "/api/v1/automations/{id}",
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
        .route("/api/v1/setup/devices/{id}", delete(delete_paired_device))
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
        .route(
            "/api/v1/firmware/{variant}/manifest.json",
            get(get_firmware_manifest),
        )
        .route(
            "/api/v1/firmware/{variant}/firmware.bin",
            get(get_firmware_image),
        )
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
        .route(
            "/api/v1/profiles/custom/{id}",
            delete(delete_custom_profile),
        )
        .route("/api/v1/config", get(get_config).put(put_config))
        .route("/api/v1/config/defaults", get(get_config_defaults))
        .route("/api/v1/discovery/serial", get(get_serial_ports))
        .route("/api/v1/diagnostics/modbus-scan", post(post_modbus_scan))
        .route("/api/v1/detection/scan", post(post_detection_scan))
        .route("/api/v1/detection/scan/{id}", get(get_detection_scan))
        .route("/api/v1/detection/confirm", post(post_detection_confirm))
        .route(
            "/api/v1/detection/verifications",
            get(get_profile_verifications),
        )
        .route("/api/v1/integrations/mqtt-bridge", get(get_mqtt_bridge))
        .route("/api/v1/alerts/events", get(get_alert_events))
        .route(
            "/api/v1/alerts/events/{id}/resolve",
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
        .layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024))
        .layer(axum::middleware::from_fn(security_headers))
        .layer(build_cors_layer())
        .with_state(state)
}

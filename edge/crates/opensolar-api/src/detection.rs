//! Phase 2 detection wizard API (`POST /api/v1/detection/scan`,
//! `GET /api/v1/detection/scan/{id}`, `POST /api/v1/detection/confirm`,
//! `GET /api/v1/detection/verifications`).
//!
//! Contract (other wizard streams depend on this exact shape):
//! - `POST /api/v1/detection/scan` `{}` → `202 { "scan_id": "<id>" }`
//!   (the scan runs async in the background)
//! - `GET /api/v1/detection/scan/{id}` → `{ "status": "running"|"done"|"failed",
//!   "candidates": [{ "port", "profile_id", "kind": "inverter"|"battery"|"meter",
//!   "baud", "unit_id", "confidence", "evidence" }] }`
//! - `POST /api/v1/detection/confirm` `{ "scan_id", "candidate_index" }` →
//!   `201 { "device", "map_verified", "ags_prefill" }`. Confirm is the
//!   ONLY step that writes config — and the ONLY step that records a
//!   live-scan map verification (Phase 3 #19): a scan match IS the
//!   verification, so the confirmed device's register map is marked
//!   verified for that device only. `ags_prefill` (Phase 3 #18) is
//!   present when the profile declares a generator dry-contact register.
//! - `GET /api/v1/detection/verifications` → `{ "verifications": [...] }`
//!   (one row per scan-verified device, each with `current`: true only
//!   while the device still matches the profile + transport scanned).
//!
//! The scan itself is strictly read-only: it only issues Modbus register
//! reads via the detection engine, never writes to hardware or config.

use crate::offgrid::GENERATOR_DRY_CONTACT_SETTING_KEY;
use crate::poller::SharedState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use opensolar_core::{AppConfig, DeviceConfig, DeviceProfile, TransportConfig};
use opensolar_drivers::{
    run_detection_scan, DetectionCandidate, DetectionScanOptions, DetectionTransport,
};
use opensolar_storage::ProfileVerificationRecord;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// Audit 1.9: scan records are capped + TTL'd — every POST used to
/// insert a record that lived forever.
pub const MAX_DETECTION_SCANS: usize = 32;
pub const DETECTION_SCAN_TTL_SECS: i64 = 3600;

/// Drop expired records, then evict oldest finished (then oldest
/// overall, never `keep_id`) until within cap.
pub fn prune_detection_scans(
    scans: &mut HashMap<String, DetectionScanRecord>,
    now: DateTime<Utc>,
    keep_id: &str,
) {
    scans.retain(|id, rec| {
        id == keep_id
            || now
                .signed_duration_since(rec.finished_at.unwrap_or(rec.started_at))
                .num_seconds()
                < DETECTION_SCAN_TTL_SECS
    });
    while scans.len() > MAX_DETECTION_SCANS {
        let victim = scans
            .values()
            .filter(|r| r.scan_id != keep_id && r.status != DetectionScanStatus::Running)
            .min_by_key(|r| r.started_at)
            .or_else(|| {
                scans
                    .values()
                    .filter(|r| r.scan_id != keep_id)
                    .min_by_key(|r| r.started_at)
            })
            .map(|r| r.scan_id.clone());
        match victim {
            Some(id) => {
                scans.remove(&id);
            }
            None => break,
        }
    }
}

/// Scan lifecycle as the API contract spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectionScanStatus {
    Running,
    Done,
    Failed,
}

/// One scan record, kept in-memory on [`SharedState::detection_scans`].
/// `transports` is the exact [`TransportConfig`] per candidate (kept
/// server-side so confirm never has to re-parse the display `port` string);
/// it is never serialized.
#[derive(Debug, Clone, Serialize)]
pub struct DetectionScanRecord {
    pub scan_id: String,
    pub status: DetectionScanStatus,
    pub candidates: Vec<DetectionCandidate>,
    #[serde(skip)]
    pub transports: Vec<TransportConfig>,
    pub error: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TcpHostTarget {
    pub host: String,
    pub port: u16,
}

/// `POST /api/v1/detection/scan` body. Every field is optional — `{}` scans
/// discovered serial ports at the default bauds plus the Modbus TCP / RTU
/// endpoints of already-configured devices. Passing `tcp_hosts` replaces
/// (does not extend) the configured-device default; passing `serial_ports`
/// replaces serial discovery.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DetectionScanRequest {
    pub tcp_hosts: Option<Vec<TcpHostTarget>>,
    pub serial_ports: Option<Vec<String>>,
    pub baud_rates: Option<Vec<u32>>,
    pub unit_ids: Option<Vec<u8>>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DetectionConfirmRequest {
    pub scan_id: String,
    pub candidate_index: usize,
}

/// What `POST /api/v1/detection/confirm` returns (201): the created
/// device, the live-scan verification recorded for it, and the AGS
/// dry-contact pre-fill for the wizard's generator step.
#[derive(Debug, Clone, Serialize)]
pub struct DetectionConfirmResponse {
    pub device: DeviceConfig,
    /// The map-verification row now in storage (Phase 3 #19). Always
    /// present for a confirmed candidate — a scan match IS the
    /// verification, for this device only.
    pub map_verified: Option<ProfileVerificationRecord>,
    /// AGS pre-fill for the generator step (Phase 3 #18). `None` when
    /// the profile declares no generator dry-contact register — which
    /// is every shipped profile today.
    pub ags_prefill: Option<AgsPrefill>,
}

/// Phase 3 #18 — AGS dry-contact pre-fill for the wizard's generator
/// step. Present only when the confirmed inverter's profile declares a
/// `generator_dry_contact_enable` setting: the wizard can then ask
/// "generator connected?" with the relay mode + target already filled
/// in, instead of making the user configure AGS by hand. No shipped
/// profile declares the setting today (the register address is
/// unverified — see the profile YAML notes), so this is `None` until a
/// live scan pins the address down; the plumbing is live meanwhile.
#[derive(Debug, Clone, Serialize)]
pub struct AgsPrefill {
    /// `AgsRelayMode` as config JSON spells it (`inverter_dry_contact`).
    pub relay_mode: String,
    pub relay_target: String,
    pub dry_contact_supported: bool,
    pub note: String,
}

/// The AGS pre-fill for a confirmed device, or `None` when its profile
/// declares no `generator_dry_contact_enable` register. Pure function
/// over the profile — no I/O, so the wizard logic is unit-testable
/// without hardware.
pub fn ags_dry_contact_prefill(profile: &DeviceProfile, device_id: &str) -> Option<AgsPrefill> {
    if !profile
        .settings
        .iter()
        .any(|s| s.key == GENERATOR_DRY_CONTACT_SETTING_KEY)
    {
        return None;
    }
    Some(AgsPrefill {
        relay_mode: "inverter_dry_contact".into(),
        relay_target: device_id.into(),
        dry_contact_supported: true,
        note: format!(
            "Profile '{}' declares a generator dry-contact register — AGS can start the generator through the inverter.",
            profile.id
        ),
    })
}

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

/// TCP endpoints of already-configured devices (deduped), used as the
/// default `tcp_hosts` when the caller passes none. A fresh install with no
/// devices configured scans serial only.
fn configured_tcp_hosts(cfg: &AppConfig) -> Vec<(String, u16)> {
    let mut hosts: Vec<(String, u16)> = Vec::new();
    for dev in &cfg.devices {
        let host_port = match &dev.transport {
            TransportConfig::ModbusTcp { host, port, .. }
            | TransportConfig::RtuOverTcp { host, port, .. } => Some((host.clone(), *port)),
            _ => None,
        };
        if let Some(hp) = host_port {
            if !hosts.contains(&hp) {
                hosts.push(hp);
            }
        }
    }
    hosts
}

fn same_transport(a: &TransportConfig, b: &TransportConfig) -> bool {
    match (a, b) {
        (
            TransportConfig::ModbusTcp {
                host: h1,
                port: p1,
                unit_id: u1,
            },
            TransportConfig::ModbusTcp {
                host: h2,
                port: p2,
                unit_id: u2,
            },
        ) => h1 == h2 && p1 == p2 && u1 == u2,
        (
            TransportConfig::RtuOverTcp {
                host: h1,
                port: p1,
                unit_id: u1,
            },
            TransportConfig::RtuOverTcp {
                host: h2,
                port: p2,
                unit_id: u2,
            },
        ) => h1 == h2 && p1 == p2 && u1 == u2,
        (
            TransportConfig::ModbusRtu {
                port: p1,
                baud_rate: b1,
                unit_id: u1,
            },
            TransportConfig::ModbusRtu {
                port: p2,
                baud_rate: b2,
                unit_id: u2,
            },
        ) => p1 == p2 && b1 == b2 && u1 == u2,
        (
            TransportConfig::PassiveRs485 {
                port: p1,
                baud_rate: b1,
                unit_id: u1,
            },
            TransportConfig::PassiveRs485 {
                port: p2,
                baud_rate: b2,
                unit_id: u2,
            },
        ) => p1 == p2 && b1 == b2 && u1 == u2,
        _ => false,
    }
}

pub async fn post_detection_scan(
    State(state): State<Arc<SharedState>>,
    body: Option<Json<DetectionScanRequest>>,
) -> Response {
    let req = body.map(|b| b.0).unwrap_or_default();

    if let Some(bauds) = &req.baud_rates {
        if bauds.is_empty() || bauds.iter().any(|b| *b < 300 || *b > 1_000_000) {
            return err(
                StatusCode::BAD_REQUEST,
                "baud_rates must be non-empty with each baud in 300..=1000000",
            );
        }
    }
    if let Some(timeout) = req.timeout_ms {
        if !(200..=5000).contains(&timeout) {
            return err(StatusCode::BAD_REQUEST, "timeout_ms must be in 200..=5000");
        }
    }
    if let Some(hosts) = &req.tcp_hosts {
        for h in hosts {
            if h.host.trim().is_empty() || h.port == 0 {
                return err(
                    StatusCode::BAD_REQUEST,
                    "tcp_hosts entries need a non-empty host and a non-zero port",
                );
            }
        }
    }

    if req.tcp_hosts.as_ref().map(|v| v.len()).unwrap_or(0) > 16
        || req.serial_ports.as_ref().map(|v| v.len()).unwrap_or(0) > 16
        || req.unit_ids.as_ref().map(|v| v.len()).unwrap_or(0) > 16
    {
        return err(
            StatusCode::BAD_REQUEST,
            "scan target lists are capped at 16 entries",
        );
    }
    if req
        .unit_ids
        .as_ref()
        .map(|v| v.iter().any(|u| *u == 0 || *u > 247))
        .unwrap_or(false)
    {
        return err(
            StatusCode::BAD_REQUEST,
            "unit_ids must be 1..=247 (0 is Modbus broadcast)",
        );
    }
    if req
        .serial_ports
        .as_ref()
        .map(|v| {
            v.iter()
                .any(|p| !p.starts_with("/dev/") || p.contains(".."))
        })
        .unwrap_or(false)
    {
        return err(StatusCode::BAD_REQUEST, "serial_ports must be /dev/ paths");
    }
    let tcp_hosts: Vec<(String, u16)> = match req.tcp_hosts {
        Some(hosts) => hosts.into_iter().map(|h| (h.host, h.port)).collect(),
        None => {
            let cfg = state.config.read().await;
            configured_tcp_hosts(&cfg)
        }
    };

    let opts = DetectionScanOptions {
        serial_ports: req.serial_ports,
        tcp_hosts: Some(tcp_hosts),
        baud_rates: req.baud_rates,
        unit_ids: req.unit_ids,
        timeout_ms: req.timeout_ms,
        tcp_modes: Some(vec![
            DetectionTransport::ModbusTcp,
            DetectionTransport::RtuOverTcp,
        ]),
    };

    let scan_id = uuid::Uuid::new_v4().to_string();
    {
        let mut scans = state.detection_scans.write().await;
        prune_detection_scans(&mut scans, Utc::now(), &scan_id);
        scans.insert(
            scan_id.clone(),
            DetectionScanRecord {
                scan_id: scan_id.clone(),
                status: DetectionScanStatus::Running,
                candidates: Vec::new(),
                transports: Vec::new(),
                error: None,
                started_at: Utc::now(),
                finished_at: None,
            },
        );
        prune_detection_scans(&mut scans, Utc::now(), &scan_id);
    }

    let task_state = Arc::clone(&state);
    let task_scan_id = scan_id.clone();
    tokio::spawn(async move {
        let profiles = Arc::clone(&task_state.profiles);
        let arb = task_state.write_pipeline.arbitrator().clone();
        let result = run_detection_scan(&profiles, &opts, Some(&arb)).await;
        let transports: Vec<TransportConfig> = result
            .iter()
            .filter_map(|c| c.transport_config().ok())
            .collect();
        let mut scans = task_state.detection_scans.write().await;
        if let Some(rec) = scans.get_mut(&task_scan_id) {
            rec.status = DetectionScanStatus::Done;
            rec.candidates = result;
            rec.transports = transports;
            rec.finished_at = Some(Utc::now());
        }
    });

    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "scan_id": scan_id })),
    )
        .into_response()
}

pub async fn get_detection_scan(
    State(state): State<Arc<SharedState>>,
    Path(scan_id): Path<String>,
) -> Response {
    match state.detection_scans.read().await.get(&scan_id) {
        Some(rec) => Json(rec).into_response(),
        None => err(
            StatusCode::NOT_FOUND,
            format!("unknown scan_id '{scan_id}'"),
        ),
    }
}

pub async fn post_detection_confirm(
    State(state): State<Arc<SharedState>>,
    Json(req): Json<DetectionConfirmRequest>,
) -> Response {
    let rec = match state.detection_scans.read().await.get(&req.scan_id) {
        Some(r) => r.clone(),
        None => {
            return err(
                StatusCode::NOT_FOUND,
                format!("unknown scan_id '{}'", req.scan_id),
            );
        }
    };
    match rec.status {
        DetectionScanStatus::Running => {
            return err(
                StatusCode::CONFLICT,
                "scan is still running — wait for status done",
            );
        }
        DetectionScanStatus::Failed => {
            return err(
                StatusCode::CONFLICT,
                format!(
                    "scan failed: {}",
                    rec.error.as_deref().unwrap_or("unknown error")
                ),
            );
        }
        DetectionScanStatus::Done => {}
    }
    let Some(candidate) = rec.candidates.get(req.candidate_index) else {
        return err(
            StatusCode::BAD_REQUEST,
            format!(
                "candidate_index {} out of range ({} candidates)",
                req.candidate_index,
                rec.candidates.len()
            ),
        );
    };
    let Some(transport) = rec.transports.get(req.candidate_index) else {
        return err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "scan record is missing the candidate transport",
        );
    };
    let Some(profile) = state.profiles.get(&candidate.profile_id) else {
        return err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("unknown profile '{}'", candidate.profile_id),
        );
    };

    // Refuse a second device for the exact same profile on the exact same
    // transport+unit (double-confirm / double-click guard).
    {
        let cfg = state.config.read().await;
        if cfg.devices.iter().any(|d| {
            d.profile_id == candidate.profile_id && same_transport(&d.transport, transport)
        }) {
            return err(
                StatusCode::CONFLICT,
                format!(
                    "a device with profile '{}' already exists on this transport",
                    candidate.profile_id
                ),
            );
        }
    }

    // Build the device. Writes stay OFF by default (`allow_writes:
    // false` + the global `read_only_mode` default) — the live scan
    // only lifts the *register-map* gate (Phase 3 #19): the map is
    // verified for this device because the scan just matched it, but
    // nothing becomes writable until the operator opts in deliberately.
    let mut new_cfg = state.config.read().await.clone();
    let base_id = format!("detected-{}", candidate.profile_id);
    let mut device_id = base_id.clone();
    let mut suffix = 2;
    while new_cfg.devices.iter().any(|d| d.id == device_id) {
        device_id = format!("{base_id}-{suffix}");
        suffix += 1;
    }
    let device = DeviceConfig {
        id: device_id,
        name: format!("{} {} (detected)", profile.vendor, profile.model),
        profile_id: candidate.profile_id.clone(),
        enabled: true,
        allow_writes: false,
        transport: transport.clone(),
    };
    new_cfg.devices.push(device.clone());

    // Reuse the existing config validation (profile must exist, transport
    // fields sane, caps clamped) before persisting.
    {
        let existing = state.config.read().await;
        if let Err(msg) = crate::validate_and_clamp_config(&mut new_cfg, &existing, &state.profiles)
        {
            return err(StatusCode::BAD_REQUEST, msg);
        }
    }

    // Phase 3 #19 — record the live-scan verification BEFORE saving
    // config: a scan match IS the verification. Recording first means a
    // config-save failure leaves at most an orphan row for a device
    // that was never created (harmless: the write gate only consults
    // rows for devices in config), never a created device without its
    // verification. The row is keyed to this device's profile +
    // transport fingerprint, so a later edit voids it (see
    // `ProfileVerificationRecord::matches_device`).
    let verification = ProfileVerificationRecord {
        device_id: device.id.clone(),
        profile_id: candidate.profile_id.clone(),
        transport_fingerprint: transport.fingerprint(),
        scan_id: req.scan_id.clone(),
        confidence: candidate.confidence,
        evidence: candidate.evidence.clone(),
        verified_at: Utc::now().to_rfc3339(),
        method: "live-scan".into(),
        profile_content_hash: profile.content_hash().to_owned(),
    };
    let storage = Arc::clone(&state.storage);
    let verification_to_save = verification.clone();
    match tokio::task::spawn_blocking(move || {
        storage.record_profile_verification(&verification_to_save)
    })
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            return err(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed recording live-scan verification: {e}"),
            );
        }
        Err(e) => {
            return err(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed recording live-scan verification: {e}"),
            );
        }
    }

    let storage = Arc::clone(&state.storage);
    let cfg_to_save = new_cfg.clone();
    match tokio::task::spawn_blocking(move || storage.save_config(&cfg_to_save)).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            return err(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed saving config: {e}"),
            );
        }
        Err(e) => {
            return err(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed saving config: {e}"),
            );
        }
    }
    *state.config.write().await = new_cfg;
    *state.settings_cache.write().await = None;
    let ags_prefill = ags_dry_contact_prefill(&profile, &device.id);
    (
        StatusCode::CREATED,
        Json(DetectionConfirmResponse {
            device,
            map_verified: Some(verification),
            ags_prefill,
        }),
    )
        .into_response()
}

/// `GET /api/v1/detection/verifications` — the live-scan verification
/// rows (Phase 3 #19): one per device whose map a scan matched, with
/// the evidence the scan produced. Each row carries `current`: true
/// only while the device still exists in config with the same profile
/// + transport the scan saw (a profile swap or transport edit voids
/// the row — the device must be re-scanned). The shipped profile YAML
/// is never touched; these rows are the per-device verification state.
pub async fn get_profile_verifications(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    let cfg = state.config.read().await;
    let rows = state
        .storage
        .list_profile_verifications()
        .unwrap_or_default();
    let verifications: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|rec| {
            let current = cfg
                .devices
                .iter()
                .find(|d| d.id == rec.device_id)
                .map(|d| {
                    rec.matches_device(d)
                        && state
                            .profiles
                            .get(&d.profile_id)
                            .map(|prof| prof.content_hash() == rec.profile_content_hash.as_str())
                            .unwrap_or(false)
                })
                .unwrap_or(false);
            let mut v = serde_json::to_value(&rec).unwrap_or(serde_json::Value::Null);
            if let Some(obj) = v.as_object_mut() {
                obj.insert("current".into(), serde_json::Value::Bool(current));
            }
            v
        })
        .collect();
    Json(serde_json::json!({ "verifications": verifications }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensolar_drivers::ProfileRegistry;

    #[test]
    fn ags_prefill_present_only_when_profile_declares_dry_contact() {
        let reg = ProfileRegistry::load(None).unwrap();
        let base = reg.get("ruixu_rx12k_saj_h2").unwrap();

        // As shipped, the RX-12K profile declares no dry-contact
        // register, so there is nothing to pre-fill.
        assert!(ags_dry_contact_prefill(base, "detected-ruixu_rx12k_saj_h2").is_none());

        // A profile that DOES declare the setting pre-fills relay mode
        // + target for the wizard's generator step.
        let mut with_contact = base.clone();
        let mut setting = with_contact.settings[0].clone();
        setting.key = GENERATOR_DRY_CONTACT_SETTING_KEY.into();
        with_contact.settings.push(setting);
        let prefill =
            ags_dry_contact_prefill(&with_contact, "detected-ruixu_rx12k_saj_h2").unwrap();
        assert_eq!(prefill.relay_mode, "inverter_dry_contact");
        assert_eq!(prefill.relay_target, "detected-ruixu_rx12k_saj_h2");
        assert!(prefill.dry_contact_supported);
    }

    /// Tripwire for Phase 3 #18: NO shipped profile may declare a
    /// `generator_dry_contact_enable` register until a live hardware
    /// scan pins the real register address down. The RX-12K profile
    /// used to carry `gen_auto_start_soc` / `gen_auto_stop_soc` at
    /// 13850/13851, but the SAJ H2 map shows those addresses are
    /// charge-schedule registers, not generator settings — they were
    /// removed 2026-12-10 (see register-map-report.md §3.5/§3.6). The
    /// 12000XP's `gen_charge_*` thresholds (hold 194-197) are charge
    /// thresholds, not a relay enable. If this test fails, someone
    /// added the register: make sure the address came from the live
    /// scan (or the vendor spec it cites), then update this test
    /// deliberately — never to a guessed address.
    #[test]
    fn no_shipped_profile_declares_generator_dry_contact_yet() {
        let reg = ProfileRegistry::load(None).unwrap();
        let declaring: Vec<String> = reg
            .list()
            .iter()
            .filter(|p| {
                p.settings
                    .iter()
                    .any(|s| s.key == GENERATOR_DRY_CONTACT_SETTING_KEY)
            })
            .map(|p| p.id.clone())
            .collect();
        assert!(
            declaring.is_empty(),
            "profiles declaring `{GENERATOR_DRY_CONTACT_SETTING_KEY}` without a live-scan-verified address: {declaring:?}"
        );
    }
    #[test]
    fn detection_scans_capped_and_ttl_pruned() {
        let now = Utc::now();
        let mut scans: HashMap<String, DetectionScanRecord> = HashMap::new();
        for i in 0..(MAX_DETECTION_SCANS + 10) {
            let id = format!("scan-{i}");
            scans.insert(
                id.clone(),
                DetectionScanRecord {
                    scan_id: id,
                    status: DetectionScanStatus::Done,
                    candidates: Vec::new(),
                    transports: Vec::new(),
                    error: None,
                    started_at: now - chrono::Duration::seconds(i as i64),
                    finished_at: Some(now),
                },
            );
        }
        // One long-expired record.
        scans.insert(
            "ancient".into(),
            DetectionScanRecord {
                scan_id: "ancient".into(),
                status: DetectionScanStatus::Done,
                candidates: Vec::new(),
                transports: Vec::new(),
                error: None,
                started_at: now - chrono::Duration::seconds(DETECTION_SCAN_TTL_SECS + 60),
                finished_at: Some(now - chrono::Duration::seconds(DETECTION_SCAN_TTL_SECS + 60)),
            },
        );
        prune_detection_scans(&mut scans, now, "scan-0");
        assert!(scans.len() <= MAX_DETECTION_SCANS, "{}", scans.len());
        assert!(!scans.contains_key("ancient"));
        assert!(scans.contains_key("scan-0"), "kept id survives");
    }
}

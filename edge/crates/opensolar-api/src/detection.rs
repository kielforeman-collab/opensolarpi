//! Phase 2 detection wizard API (`POST /api/v1/detection/scan`,
//! `GET /api/v1/detection/scan/{id}`, `POST /api/v1/detection/confirm`).
//!
//! Contract (other wizard streams depend on this exact shape):
//! - `POST /api/v1/detection/scan` `{}` → `202 { "scan_id": "<id>" }`
//!   (the scan runs async in the background)
//! - `GET /api/v1/detection/scan/{id}` → `{ "status": "running"|"done"|"failed",
//!   "candidates": [{ "port", "profile_id", "kind": "inverter"|"battery"|"meter",
//!   "baud", "unit_id", "confidence", "evidence" }] }`
//! - `POST /api/v1/detection/confirm` `{ "scan_id", "candidate_index" }` →
//!   the created device (201). Confirm is the ONLY step that writes config.
//!
//! The scan itself is strictly read-only: it only issues Modbus register
//! reads via the detection engine, never writes to hardware or config.

use crate::poller::SharedState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use opensolar_core::{AppConfig, DeviceConfig, TransportConfig};
use opensolar_drivers::{
    run_detection_scan, DetectionCandidate, DetectionScanOptions, DetectionTransport,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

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

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (
        status,
        Json(serde_json::json!({ "error": msg.into() })),
    )
        .into_response()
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
            return err(
                StatusCode::BAD_REQUEST,
                "timeout_ms must be in 200..=5000",
            );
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
        None => err(StatusCode::NOT_FOUND, format!("unknown scan_id '{scan_id}'")),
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
        if cfg
            .devices
            .iter()
            .any(|d| d.profile_id == candidate.profile_id && same_transport(&d.transport, transport))
        {
            return err(
                StatusCode::CONFLICT,
                format!(
                    "a device with profile '{}' already exists on this transport",
                    candidate.profile_id
                ),
            );
        }
    }

    // Build the device: writes stay OFF by default — every shipped profile
    // is still register_map_verified: false, and a wizard-detected device
    // must not become writable until the operator enables it deliberately.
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
        if let Err(msg) =
            crate::validate_and_clamp_config(&mut new_cfg, &existing, &state.profiles)
        {
            return err(StatusCode::BAD_REQUEST, msg);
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
    (StatusCode::CREATED, Json(device)).into_response()
}

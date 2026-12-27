use crate::control::execute_audited_write;
use crate::state::SharedState;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use chrono::Utc;
use opensolar_core::{
    validate_offgrid_bounds, AgsRelayMode, OffGridConfig, WriteRequest, WriteSource,
};
use opensolar_drivers::ProfileRegistry;
use opensolar_offgrid::{
    actuate_circuit_relay, compute_autonomy_forecast, create_encrypted_backup,
    device_download_passphrase, dispatch_gpio_pin, dispatch_gpio_pin_async, dispatch_meshtastic,
    dispatch_shelly_relay, evaluate_offgrid_diagnostics, evaluate_parallel_stack, list_backups,
    poll_homestead_sensors, read_live_shunt_cached, resolve_backup_passphrase,
    restore_encrypted_backup, verify_encrypted_backup, AgsPersistedStats, AgsStatus,
    AutonomyForecast, BackupInventory, HardwareGuardStatus, HomesteadSensorSnapshot,
    LoadManagerStatus, LocalAlertingStatus, OffGridHealthReport, ParallelStackReport,
    VirtualCanBmsStatus,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

mod ags;
mod supervisor;
mod status;
mod commands;
mod backup;
mod alerts;
#[allow(unused_imports)]
pub use ags::*;
#[allow(unused_imports)]
pub use supervisor::*;
#[allow(unused_imports)]
pub use status::*;
#[allow(unused_imports)]
pub use commands::*;
#[allow(unused_imports)]
pub use backup::*;
#[allow(unused_imports)]
pub use alerts::*;

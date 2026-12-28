//! Auto-detection engine for the Phase 2 setup wizard.
//!
//! Probes serial ports and TCP hosts across every known YAML profile
//! (baud rates x unit IDs) using **read-only** Modbus register reads, and
//! ranks the responses by confidence with human-readable evidence.
//!
//! Design notes:
//! - The probe reuses the existing [`opensolar_hal::read_registers`] path —
//!   no second Modbus implementation, no writes to hardware, ever.
//! - Only each profile's *first* read block is probed (capped at
//!   [`PROBE_REGISTER_COUNT`] registers) so a full sweep stays fast.
//! - A device that answers with all-zero or all-`0xFFFF` registers is
//!   treated as degenerate (no live device / wrong map), not as a match:
//!   a virtual Modbus server zero-fills unmapped addresses, and a real
//!   device never reports 0 V / 0 % SOC across its whole realtime block.
//! - An exception response means a live device answered in this
//!   framing (no candidate for that profile, but the framing is
//!   identified); a connect failure short-circuits the whole host
//!   instead of probing every profile against a dead endpoint
//!   (audit 2.4).
//! - The engine never touches config. `POST /api/v1/detection/confirm`
//!   in `opensolar-api` is the only step that writes a device.

use crate::ProfileRegistry;
use anyhow::Result;
use opensolar_core::{DeviceKind, DeviceProfile, RegisterSpace, TransportConfig};
use opensolar_hal::{
    discover_serial_ports, is_modbus_connect_error, is_modbus_exception, read_registers,
    with_modbus_circuit_bypassed, BusArbitrator,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::task::JoinSet;

mod probe;
mod scan;
mod scoring;
mod types;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use opensolar_hal::{serve_modbus_tcp, RegisterBank};
#[allow(unused_imports)]
pub use probe::*;
#[allow(unused_imports)]
pub use scan::*;
#[allow(unused_imports)]
pub use scoring::*;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use std::time::Duration;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tokio::net::TcpListener;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tokio::sync::RwLock as AsyncRwLock;
#[allow(unused_imports)]
pub use types::*;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tests::*;

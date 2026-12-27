use crate::state::SharedState;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use opensolar_core::{config::REDACTED_SECRET, ApplianceConfig, HdmiMode, PluginsConfig};
use opensolar_plugins::{
    dispatch_ev_control, fetch_spot_tariff_schedule, poll_ev_charger, poll_smart_meter,
    EvControlCommand,
};
use opensolar_sys::{
    apply_hdmi_mode, detect_wifi_status, get_ota_state, hotspot_password_is_default,
    provision_wifi, read_hdmi_status, rollback_ota_version, HdmiStatus, OtaReleaseManifest,
    OtaState, WifiProvisionRequest, WifiProvisioningStatus, MLDSA87_PUBLIC_KEY_HEX_CHARS,
};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::Arc;

mod system;
mod passwords;
mod ota;
mod firmware;
mod plugins;
mod ota_key;
mod tariffs;
mod watchdog;
#[allow(unused_imports)]
pub use system::*;
#[allow(unused_imports)]
pub use passwords::*;
#[allow(unused_imports)]
pub use ota::*;
#[allow(unused_imports)]
pub use firmware::*;
#[allow(unused_imports)]
pub use plugins::*;
#[allow(unused_imports)]
pub use ota_key::*;
#[allow(unused_imports)]
pub use tariffs::*;
#[allow(unused_imports)]
pub use watchdog::*;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tests::*;

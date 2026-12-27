#[cfg(test)]
pub(crate) use crate::auth::EdgeAuthManager;
use crate::state::{ConfigCell, SharedState};
use crate::system::read_system_metrics;
use chrono::Utc;
use futures_util::future::join_all;
use opensolar_automation::AutomationEngine;
use opensolar_core::{
    active_tou_rate, AppConfig, BatteryBankMetrics, BatteryPackMetrics, DailyEnergyTotals,
    DeviceConfig, DeviceKind, DeviceSettingState, EnergyIntegrator, InverterMetrics, SiteSnapshot,
    TotalsMetrics,
};
use opensolar_drivers::{
    poll_battery_bms_with_bus, poll_inverter_with_bus, ProfileRegistry, WritePipeline,
};
use opensolar_hal::BusArbitrator;
use opensolar_offgrid::{
    AgsController, HardwareGuardEngine, LocalAlertManager, OffGridLoadManager, VirtualCanBmsEngine,
};
use opensolar_storage::{HistoryPoint, Storage};
#[cfg(test)]
pub(crate) use opensolar_sys::TailscaleLoginManager;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch, RwLock};

mod devices;
mod flush;
mod fuse;
mod settings_cache;
mod spawn;
#[allow(unused_imports)]
pub use devices::*;
#[allow(unused_imports)]
pub use flush::*;
#[allow(unused_imports)]
pub use fuse::*;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use opensolar_core::TransportConfig;
#[allow(unused_imports)]
pub use settings_cache::*;
#[allow(unused_imports)]
pub use spawn::*;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tokio::net::TcpListener;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tests::*;

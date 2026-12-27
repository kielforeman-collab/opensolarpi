use chrono::Utc;
use opensolar_core::{
    AppConfig, DataType, DeviceConfig, DeviceProfile, DeviceSettingState, RegisterSpace,
    SettingBinding, WriteRequest, WriteResult, WriteSource, WriteStatus,
};
use opensolar_hal::{is_modbus_exception, read_registers, write_holding_registers, BusArbitrator};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

mod types;
mod pipeline;
mod settings_codec;
#[allow(unused_imports)]
pub use types::*;
#[allow(unused_imports)]
pub use pipeline::*;
#[allow(unused_imports)]
pub use settings_codec::*;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use crate::ProfileRegistry;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use opensolar_core::TransportConfig;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use opensolar_hal::{serve_modbus_tcp, RegisterBank};
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tokio::net::TcpListener;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tokio::sync::RwLock;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tests::*;

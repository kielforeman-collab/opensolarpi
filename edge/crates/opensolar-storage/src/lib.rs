use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use opensolar_core::{
    AppConfig, AutomationAuditRecord, AutomationRule, DailyEnergyTotals, DeviceConfig,
    SiteSnapshot, WriteResult, WriteSource, WriteStatus,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
mod actor;
mod retention;
use actor::{ReadPool, WriterActor, READ_POOL_SIZE};

mod types;
mod store;
mod config_kv;
mod history;
mod totals;
mod verification;
mod audit;
mod automation_store;
mod async_api;
mod parse;
#[allow(unused_imports)]
pub use types::*;
#[allow(unused_imports)]
pub use store::*;
#[allow(unused_imports)]
pub use config_kv::*;
#[allow(unused_imports)]
pub use history::*;
#[allow(unused_imports)]
pub use totals::*;
#[allow(unused_imports)]
pub use verification::*;
#[allow(unused_imports)]
pub use audit::*;
#[allow(unused_imports)]
pub use automation_store::*;
#[allow(unused_imports)]
pub use async_api::*;
#[allow(unused_imports)]
pub use parse::*;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use opensolar_core::{
    BatteryBankMetrics, CompareOp, LogicOp, RuleAction, RuleCondition, SystemMetrics,
    TotalsMetrics,
};
#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tests::*;

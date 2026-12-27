pub mod ags;
pub mod autonomy;
pub mod backup;
pub mod can_bms;
pub mod hardware_guard;
pub mod homestead;
pub mod load_manager;
pub mod local_alerts;
pub mod shunt_parallel;

pub use ags::*;
pub use autonomy::*;
pub use backup::*;
pub use can_bms::*;
pub use hardware_guard::*;
pub use homestead::*;
pub use load_manager::*;
pub use local_alerts::*;
pub use shunt_parallel::*;

use std::sync::Arc;
use std::time::Duration;

/// Phase 1.2: the process-wide shared client (core). Callers MUST
/// apply [`LAN_TIMEOUT`] per request — the old crate client baked
/// in a 2 s total timeout, and LAN relay/sensor calls must never
/// become unbounded on the shared pool.
pub const LAN_TIMEOUT: Duration = Duration::from_secs(2);

pub fn shared_http_client() -> Arc<reqwest::Client> {
    opensolar_core::shared_http_client()
}

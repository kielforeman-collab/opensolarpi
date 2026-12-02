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

use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Shared HTTP client reused across LAN relay actuations, homestead sensor polls,
/// and local Meshtastic LoRa dispatches (avoids rebuilding TLS/connection pools per call).
pub fn shared_http_client() -> Arc<reqwest::Client> {
    static CLIENT: OnceLock<Arc<reqwest::Client>> = OnceLock::new();
    Arc::clone(CLIENT.get_or_init(|| {
        Arc::new(
            reqwest::Client::builder()
                .timeout(Duration::from_secs(2))
                .pool_idle_timeout(Duration::from_secs(30))
                .build()
                .expect("Failed initializing shared off-grid HTTP client"),
        )
    }))
}

use serde::{Deserialize, Serialize};

mod app;
mod redact;
mod device;
mod mqtt_remote;
mod tariff_forecast;
mod appliance;
mod plugins;
mod offgrid;
mod ags_can;
mod load_shed;
mod homestead;
mod validate;
#[allow(unused_imports)]
pub use app::*;
#[allow(unused_imports)]
pub use redact::*;
#[allow(unused_imports)]
pub use device::*;
#[allow(unused_imports)]
pub use mqtt_remote::*;
#[allow(unused_imports)]
pub use tariff_forecast::*;
#[allow(unused_imports)]
pub use appliance::*;
#[allow(unused_imports)]
pub use plugins::*;
#[allow(unused_imports)]
pub use offgrid::*;
#[allow(unused_imports)]
pub use ags_can::*;
#[allow(unused_imports)]
pub use load_shed::*;
#[allow(unused_imports)]
pub use homestead::*;
#[allow(unused_imports)]
pub use validate::*;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tests::*;

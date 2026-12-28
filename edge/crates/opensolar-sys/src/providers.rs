//! Tailscale / Headscale mesh-VPN provider helpers (moved from the deleted
//! `opensolar-tunnel` crate, Phase 1c; core -> sys in Phase 2.1, audit
//! 3.2.1 — this is OS/process integration, not core domain logic).
//! Tailscale is the primary remote
//! method; the Cloudflare half of the old `providers.rs` was deleted with
//! the relay.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, BufReader};

mod connect;
mod login;
mod status;
#[allow(unused_imports)]
pub use connect::*;
#[allow(unused_imports)]
pub use login::*;
#[allow(unused_imports)]
pub use status::*;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tests::*;

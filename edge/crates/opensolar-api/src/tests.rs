//! API integration tests by domain (Phase 2.1: split from the
//! 3,133-line tests.rs). Helpers live in `helpers` and are
//! re-exported here for the domain modules.

use super::*;
use crate::auth::SESSION_COOKIE_NAME;
use axum::http::StatusCode;
use futures_util::SinkExt;
use futures_util::StreamExt;
use opensolar_core::{AlertChannelConfig, DeviceConfig, DeviceSettingState, TransportConfig};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{header as ws_header, HeaderValue};
use tokio_tungstenite::tungstenite::{Error as WsError, Message as ClientWsMsg};
use uuid::Uuid;

mod helpers;
mod auth1;
mod auth2;
mod auth3;
mod config;
mod offgrid;
mod ota;
mod metrics;
mod detection;
mod voice;
#[allow(unused_imports)]
pub(crate) use helpers::*;
#[allow(unused_imports)]
pub(crate) use auth1::*;
#[allow(unused_imports)]
pub(crate) use auth2::*;
#[allow(unused_imports)]
pub(crate) use auth3::*;
#[allow(unused_imports)]
pub(crate) use config::*;
#[allow(unused_imports)]
pub(crate) use offgrid::*;
#[allow(unused_imports)]
pub(crate) use ota::*;
#[allow(unused_imports)]
pub(crate) use metrics::*;
#[allow(unused_imports)]
pub(crate) use detection::*;
#[allow(unused_imports)]
pub(crate) use voice::*;

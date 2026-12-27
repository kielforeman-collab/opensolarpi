use crate::poller::SharedState;
use anyhow::{anyhow, Context, Result};
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::body::Body;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::header::{self, HeaderName, HeaderValue};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::engine::general_purpose::STANDARD as B64;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use base64::Engine;
use chacha20poly1305::aead::Aead;
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use chrono::{Duration as ChronoDuration, Utc};
use hmac::{Hmac, Mac};
use opensolar_core::DeviceIdentity;
use opensolar_storage::Storage;
use qrcode::render::svg;
use qrcode::QrCode;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, Instant};
use tokio::sync::RwLock;
use tower_http::cors::{AllowOrigin, CorsLayer};
use uuid::Uuid;

mod crypto;
mod network;
mod rate_limit;
mod client_ip;
mod manager;
mod google_config;
mod devices;
mod sessions;
mod manager_impl1;
mod manager_impl2;
mod manager_impl3;
mod passwords;
mod totp;
mod tailnet;
mod middleware;
mod cors;
mod handlers;
mod google;
mod totp_handlers;
#[allow(unused_imports)]
pub use crypto::*;
#[allow(unused_imports)]
pub use network::*;
#[allow(unused_imports)]
pub use rate_limit::*;
#[allow(unused_imports)]
pub use client_ip::*;
#[allow(unused_imports)]
pub use manager::*;
#[allow(unused_imports)]
pub use google_config::*;
#[allow(unused_imports)]
pub use devices::*;
#[allow(unused_imports)]
pub use sessions::*;
#[allow(unused_imports)]
pub use manager_impl1::*;
#[allow(unused_imports)]
pub use manager_impl2::*;
#[allow(unused_imports)]
pub use manager_impl3::*;
#[allow(unused_imports)]
pub use passwords::*;
#[allow(unused_imports)]
pub use totp::*;
#[allow(unused_imports)]
pub use tailnet::*;
#[allow(unused_imports)]
pub use middleware::*;
#[allow(unused_imports)]
pub use cors::*;
#[allow(unused_imports)]
pub use handlers::*;
#[allow(unused_imports)]
pub use google::*;
#[allow(unused_imports)]
pub use totp_handlers::*;
#[cfg(test)]
mod tests1;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tests1::*;
#[cfg(test)]
mod tests2;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tests2::*;
#[cfg(test)]
mod tests3;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tests3::*;

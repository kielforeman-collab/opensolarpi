use crate::crc::{append_crc16, verify_crc16};
use anyhow::{anyhow, bail, Context, Result};
use opensolar_core::{RegisterSpace, TransportConfig};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, RwLock};
use tokio::time::timeout;
use tokio_serial::{ClearBuffer, SerialPort, SerialPortBuilderExt, SerialStream};

mod pool;
mod errors;
mod circuit;
mod transport;
mod execute;
mod read_write;
mod scan;
mod server;
pub use pool::*;
pub use errors::*;
pub use circuit::*;
pub use transport::*;
pub use execute::*;
pub use read_write::*;
pub use scan::*;
pub use server::*;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use std::sync::atomic::AtomicUsize;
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

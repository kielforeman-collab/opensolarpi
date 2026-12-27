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

mod circuit;
mod errors;
mod execute;
mod pool;
mod read_write;
mod scan;
mod server;
mod transport;
#[allow(unused_imports)]
pub use circuit::*;
#[allow(unused_imports)]
pub use errors::*;
#[allow(unused_imports)]
pub use execute::*;
#[allow(unused_imports)]
pub use pool::*;
#[allow(unused_imports)]
pub use read_write::*;
#[allow(unused_imports)]
pub use scan::*;
#[allow(unused_imports)]
pub use server::*;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use std::sync::atomic::AtomicUsize;
#[allow(unused_imports)]
pub use transport::*;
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

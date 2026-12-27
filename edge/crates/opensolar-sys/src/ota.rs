use anyhow::{anyhow, Context, Result};
use base64::Engine;
use chrono::{DateTime, Utc};
use flate2::read::GzDecoder;
use futures_util::StreamExt;
use ml_dsa::{
    Generate, KeyExport, KeyInit, Keypair, MlDsa87, Signature, SignatureEncoding, Signer,
    SigningKey, Verifier, VerifyingKey,
};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read, Write as _};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tar::{Archive, EntryType};

mod apply;
mod check;
mod extract;
mod fetch;
mod meta;
mod rollback;
mod signing;
mod types;
mod verify_slot;
mod watchdog;
#[allow(unused_imports)]
pub use apply::*;
#[allow(unused_imports)]
pub use check::*;
#[allow(unused_imports)]
pub use extract::*;
#[allow(unused_imports)]
pub use fetch::*;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use flate2::write::GzEncoder;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use flate2::Compression;
#[allow(unused_imports)]
pub use meta::*;
#[allow(unused_imports)]
pub use rollback::*;
#[allow(unused_imports)]
pub use signing::*;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use std::io::Write;
#[allow(unused_imports)]
pub use types::*;
#[allow(unused_imports)]
pub use verify_slot::*;
#[allow(unused_imports)]
pub use watchdog::*;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use tests::*;

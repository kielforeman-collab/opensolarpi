//! Sidecar daemon: start a bundled daemon when none answers, so the app
//! works standalone on a machine with no daemon running (e.g. a Windows
//! PC at work).
//!
//! Rules:
//! - Never spawn a second daemon when one already answers on the
//!   configured URL — just connect to it. This matters on the laptop,
//!   where the warp-core daemon already runs on 8080.
//! - Only auto-spawn for a localhost URL. A remote URL that does not
//!   answer is reported unreachable, never "fixed" with a local daemon.
//! - The spawned daemon runs in demo mode (`--seed-demo-history`) and,
//!   when a bundled `opensolar-sim` sits next to it, the simulator is
//!   started first: it answers the daemon's Modbus TCP polls on
//!   127.0.0.1:15020/15021/15022, which is what makes the live snapshot
//!   show real simulated power instead of zeros. (Seeded history alone
//!   only fills the history charts; without the simulator the live
//!   totals stay at 0.) Its database lives next to the daemon binary.
//!   The daemon is passed `--sim-rig` so a fresh bundled-demo database
//!   seeds Kiel's localhost sim rig instead of the empty first-run
//!   device list — that flag is the explicit opt-in for the sim rig
//!   (Phase 2 #12); a daemon started any other way defaults to no
//!   devices and the setup wizard.
//! - When the app started the daemon (and simulator), it kills them on
//!   exit. When it connected to an existing daemon, it leaves it alone.

use crate::api::Api;
use crate::Msg;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DaemonState {
    /// A daemon already answers on the configured URL.
    Existing,
    /// The app started its own daemon next to the executable.
    Local,
    /// Nothing answers and no daemon could be started.
    Unreachable,
    /// Still probing / starting.
    Starting,
}

impl DaemonState {
    pub fn label(self) -> &'static str {
        match self {
            DaemonState::Existing => "EXISTING",
            DaemonState::Local => "LOCAL (APP)",
            DaemonState::Unreachable => "UNREACHABLE",
            DaemonState::Starting => "STARTING",
        }
    }
}

/// Handle to processes the app may have started. Shared with the manager
/// thread; dropping the last handle kills the children (if any).
#[derive(Clone)]
pub struct DaemonHandle {
    children: Arc<Mutex<Vec<Child>>>,
}

impl DaemonHandle {
    pub fn none() -> Self {
        DaemonHandle {
            children: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Kill the spawned daemon (and simulator), if this app started them.
    /// A no-op when connected to an existing daemon.
    pub fn kill(&self) {
        if let Ok(mut slot) = self.children.lock() {
            for mut c in slot.drain(..) {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

impl Drop for DaemonHandle {
    fn drop(&mut self) {
        // Only the last handle kills: Arc strong count is 1 here exactly
        // when no other clone (e.g. the manager thread) still holds it.
        if Arc::strong_count(&self.children) == 1 {
            self.kill();
        }
    }
}

fn host_of(base: &str) -> String {
    let after_scheme = base.split("://").nth(1).unwrap_or(base);
    let hostport = after_scheme.split('/').next().unwrap_or(after_scheme);
    hostport
        .strip_prefix('[')
        .and_then(|h| h.split(']').next())
        .unwrap_or_else(|| hostport.split(':').next().unwrap_or(hostport))
        .to_ascii_lowercase()
}

fn port_of(base: &str) -> u16 {
    let after_scheme = base.split("://").nth(1).unwrap_or(base);
    let hostport = after_scheme.split('/').next().unwrap_or(after_scheme);
    hostport
        .rsplit(':')
        .next()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(8080)
}

fn is_localhost(base: &str) -> bool {
    matches!(host_of(base).as_str(), "localhost" | "127.0.0.1" | "::1")
}

/// The daemon binary bundled next to this executable, if present.
fn sibling_daemon() -> Option<PathBuf> {
    sibling_binary(if cfg!(windows) {
        "opensolarpi.exe"
    } else {
        "opensolarpi"
    })
}

/// The simulator binary bundled next to this executable, if present.
fn sibling_simulator() -> Option<PathBuf> {
    sibling_binary(if cfg!(windows) {
        "opensolar-sim.exe"
    } else {
        "opensolar-sim"
    })
}

fn sibling_binary(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let path = dir.join(name);
    if path.is_file() {
        Some(path)
    } else {
        None
    }
}

/// Probe the daemon, spawning a bundled one if needed. Runs on a
/// background thread; results arrive as `Msg::Daemon`. Returns a handle
/// the app keeps so it can kill a daemon it started on exit.
pub fn manage(base: String, api: Api, tx: Sender<Msg>) -> DaemonHandle {
    let handle = DaemonHandle::none();
    let child_slot = handle.children.clone();
    std::thread::spawn(move || {
        let _ = tx.send(Msg::Daemon(DaemonState::Starting));
        // 1. Something already answers? Just use it.
        if api.health().is_ok() {
            let _ = tx.send(Msg::Daemon(DaemonState::Existing));
            return;
        }
        // 2. Only auto-spawn for a localhost URL.
        if !is_localhost(&base) {
            let _ = tx.send(Msg::Daemon(DaemonState::Unreachable));
            return;
        }
        let Some(bin) = sibling_daemon() else {
            let _ = tx.send(Msg::Daemon(DaemonState::Unreachable));
            return;
        };
        // 3a. Start the simulator first, when bundled: it is what makes
        // the live snapshot show simulated power instead of zeros.
        if let Some(sim) = sibling_simulator() {
            if let Ok(sim_child) = Command::new(&sim)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                if let Ok(mut slot) = child_slot.lock() {
                    slot.push(sim_child);
                }
                // Give the sim a moment to bind its Modbus ports.
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        // 3b. Spawn the bundled daemon in demo mode, next to the exe.
        // --sim-rig is the explicit opt-in for the localhost simulator
        // rig (Phase 2 #12): without it a fresh database would seed an
        // empty device list and the bundled simulator would have nothing
        // to poll, so the live snapshot would stay at zero.
        let port = port_of(&base);
        let data_dir = bin
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join("data");
        let db_path = data_dir.join("opensolarpi.db");
        let mut daemon_cmd = Command::new(&bin);
        daemon_cmd.arg("--seed-demo-history").arg("--sim-rig");
        // Demo inverter selection: forward the pick (CLI/env) to the
        // bundled demo daemon. Fresh demo DB seeding only.
        if let Ok(inv) = std::env::var("OPENSOLAR_DEMO_INVERTER") {
            if !inv.trim().is_empty() {
                daemon_cmd.arg("--sim-inverter").arg(inv.trim());
            }
        }
        let spawned = daemon_cmd
            .arg("--bind")
            .arg(format!("127.0.0.1:{port}"))
            .arg("--db-path")
            .arg(&db_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let child = match spawned {
            Ok(c) => c,
            Err(_) => {
                kill_all(&child_slot);
                let _ = tx.send(Msg::Daemon(DaemonState::Unreachable));
                return;
            }
        };
        // The slot owns the children from here on; kill() takes them back.
        if let Ok(mut slot) = child_slot.lock() {
            slot.push(child);
        }
        // 4. Wait for it to answer.
        for _ in 0..60 {
            if api.health().is_ok() {
                let _ = tx.send(Msg::Daemon(DaemonState::Local));
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        // 5. Never came up: stop everything we started.
        kill_all(&child_slot);
        let _ = tx.send(Msg::Daemon(DaemonState::Unreachable));
    });
    handle
}

fn kill_all(slot: &Arc<Mutex<Vec<Child>>>) {
    if let Ok(mut children) = slot.lock() {
        for mut c in children.drain(..) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

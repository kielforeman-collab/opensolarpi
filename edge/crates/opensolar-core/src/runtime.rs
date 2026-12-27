//! Phase 1.2 (audit 2.1/2.3): shared runtime helpers so blocking work
//! and per-call HTTP clients stop landing on Tokio workers.
//!
//! - [`shared_http_client`]: ONE process-wide `reqwest::Client`
//!   (connection pool + rustls roots built once). Callers set their
//!   own per-request `.timeout(...)`; the client itself only bounds
//!   connect time so a dead LAN peer cannot hang a request forever.
//! - [`run_blocking`]: `spawn_blocking` with the join error folded
//!   into `anyhow`, for subprocess / sysfs / filesystem work.
//! - [`atomic_write_file`]: tmp-file + fsync + rename + dir fsync,
//!   so a power cut mid-write leaves either the old or the new file,
//!   never a torn one (OTA state, config-adjacent JSON).

use anyhow::{Context, Result};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// The one shared HTTP client for the whole daemon (audit 2.3: eleven
/// per-call `reqwest::Client` constructions rebuilt rustls roots and
/// threw away TLS session/connection pools). Per-request timeouts
/// stay at the call site via `RequestBuilder::timeout`.
pub fn shared_http_client() -> Arc<reqwest::Client> {
    static CLIENT: OnceLock<Arc<reqwest::Client>> = OnceLock::new();
    Arc::clone(CLIENT.get_or_init(|| {
        Arc::new(
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .pool_idle_timeout(Duration::from_secs(60))
                .build()
                .expect("failed initializing shared HTTP client"),
        )
    }))
}

/// Run a blocking closure on Tokio's blocking pool, never on an
/// async worker (audit 2.1). Join failures (panic in the closure)
/// surface as errors instead of unwinding the caller.
pub async fn run_blocking<T, F>(f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| anyhow::anyhow!("blocking task failed: {e}"))?
}

/// Run a subprocess to completion with a hard deadline, collecting
/// stdout/stderr. A wedged CLI (e.g. `tailscale status` against a
/// dead tailscaled socket) must never hang a blocking-pool thread —
/// and through it a request — forever: on timeout the child is
/// killed and reaped and `ErrorKind::TimedOut` is returned.
pub fn run_command_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut out_pipe = child.stdout.take().expect("stdout piped");
    let mut err_pipe = child.stderr.take().expect("stderr piped");
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out_pipe.read_to_end(&mut buf);
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err_pipe.read_to_end(&mut buf);
        buf
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_thread.join();
                let _ = err_thread.join();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("{program} timed out after {timeout:?}"),
                ));
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    Ok(std::process::Output {
        status,
        stdout: out_thread.join().unwrap_or_default(),
        stderr: err_thread.join().unwrap_or_default(),
    })
}

/// Atomically replace `path` with `bytes`: write to a unique sibling
/// temp file, fsync it, rename over the target, then fsync the
/// directory so the rename itself survives a power cut. On Unix the
/// temp file is created `0600` when `private` is set, else `0644`
/// (umask permitting). A crash leaves at worst a stray `.tmp-*`
/// sibling, never a half-written target.
pub fn atomic_write_file(path: &Path, bytes: &[u8], private: bool) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let tmp = parent.join(format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let write_tmp = || -> Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(if private { 0o600 } else { 0o644 });
        }
        let mut f = opts
            .open(&tmp)
            .with_context(|| format!("creating {}", tmp.display()))?;
        f.write_all(bytes)
            .with_context(|| format!("writing {}", tmp.display()))?;
        f.sync_all()
            .with_context(|| format!("fsync {}", tmp.display()))?;
        Ok(())
    };
    if let Err(e) = write_tmp() {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path)
        .with_context(|| format!("renaming {} -> {}", tmp.display(), path.display()))?;
    // Fsync the directory so the rename is durable across power loss.
    #[cfg(unix)]
    {
        if let Ok(dir) = std::fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_command_timeout_kills_wedged_child() {
        let started = std::time::Instant::now();
        let err = run_command_timeout("sleep", &["30"], Duration::from_millis(200))
            .expect_err("wedged child must time out");
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(5));
        let out = run_command_timeout("true", &[], Duration::from_secs(5)).unwrap();
        assert!(out.status.success());
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("osp_atomic_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ota-state.json");
        atomic_write_file(&path, b"{\"v\":1}", false).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"v\":1}");
        atomic_write_file(&path, b"{\"v\":2}", false).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"v\":2}");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn run_blocking_runs_off_worker_and_propagates_errors() {
        let v = run_blocking(|| Ok::<_, anyhow::Error>(41 + 1))
            .await
            .unwrap();
        assert_eq!(v, 42);
        let err = run_blocking(|| Err::<(), _>(anyhow::anyhow!("boom")))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("boom"));
    }
}

//! Phase 1.1 (audit 2.2): single writer actor + WAL read pool.
//!
//! All writes serialize on one dedicated thread owning the write
//! connection, fed by a bounded channel (backpressure, no unbounded
//! queue growth on a stalled SD card). Reads check out one of a small
//! pool of `query_only` connections; WAL lets them run concurrently
//! with the writer (including `VACUUM INTO` backups) instead of
//! queueing behind every flush on one `Mutex<Connection>`.
//!
//! No `lock().unwrap()` anywhere: a poisoned pool mutex is recovered
//! via `into_inner()`, and a panicking write job is caught, reported
//! to its caller as an error, and does not kill the actor.

use anyhow::{anyhow, Result};
use rusqlite::Connection;
use std::any::Any;
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// Bounded writer queue: enough for a burst of config/audit writes
/// plus telemetry flushes, small enough that a stalled card surfaces
/// as backpressure instead of RAM growth.
pub(crate) const WRITER_QUEUE_CAP: usize = 64;
/// Reader connections. Pi-class: a handful is plenty for history /
/// settings / audit reads; each carries its own statement cache.
pub(crate) const READ_POOL_SIZE: usize = 4;
pub(crate) const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Cap WAL file growth between checkpoints (SD wear + space).
pub(crate) const JOURNAL_SIZE_LIMIT_BYTES: i64 = 8 * 1024 * 1024;

type WriteJob = Box<dyn FnOnce(&mut Connection) -> Result<Box<dyn Any + Send>> + Send>;
type Reply = mpsc::SyncSender<Result<Box<dyn Any + Send>>>;

pub(crate) fn configure(conn: &Connection, read_only: bool) -> Result<()> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.execute_batch(&format!(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -4000;
         PRAGMA journal_size_limit = {JOURNAL_SIZE_LIMIT_BYTES};"
    ))?;
    if read_only {
        conn.execute_batch("PRAGMA query_only = ON;")?;
    }
    Ok(())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) struct WriterActor {
    tx: Option<mpsc::SyncSender<(WriteJob, Reply)>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl WriterActor {
    pub(crate) fn spawn(mut conn: Connection) -> Self {
        let (tx, rx) = mpsc::sync_channel::<(
            WriteJob,
            mpsc::SyncSender<Result<Box<dyn Any + Send>>>,
        )>(WRITER_QUEUE_CAP);
        let handle = std::thread::Builder::new()
            .name("osp-storage-writer".into())
            .spawn(move || {
                while let Ok((job, reply)) = rx.recv() {
                    // A panicking job must not kill the only writer.
                    let out =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&mut conn)))
                            .unwrap_or_else(|_| Err(anyhow!("storage write job panicked")));
                    let _ = reply.send(out);
                }
            })
            .expect("spawn storage writer thread");
        Self {
            tx: Some(tx),
            handle: Some(handle),
        }
    }

    pub(crate) fn run<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        let job: WriteJob =
            Box::new(move |conn| f(conn).map(|v| Box::new(v) as Box<dyn Any + Send>));
        self.tx
            .as_ref()
            .ok_or_else(|| anyhow!("storage writer is shut down"))?
            .send((job, reply_tx))
            .map_err(|_| anyhow!("storage writer thread is gone"))?;
        let boxed = reply_rx
            .recv()
            .map_err(|_| anyhow!("storage writer dropped the reply"))??;
        boxed
            .downcast::<T>()
            .map(|v| *v)
            .map_err(|_| anyhow!("storage writer reply type mismatch"))
    }
}

impl Drop for WriterActor {
    fn drop(&mut self) {
        // Close the queue first so the actor drains and exits, then join.
        self.tx.take();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub(crate) struct ReadPool {
    idle: Arc<(Mutex<Vec<Connection>>, Condvar)>,
}

pub(crate) struct ReadGuard {
    conn: Option<Connection>,
    idle: Arc<(Mutex<Vec<Connection>>, Condvar)>,
}

impl ReadPool {
    pub(crate) fn open<F>(mut open_conn: F, size: usize) -> Result<Self>
    where
        F: FnMut() -> Result<Connection>,
    {
        let mut conns = Vec::with_capacity(size);
        for _ in 0..size {
            let conn = open_conn()?;
            configure(&conn, true)?;
            conns.push(conn);
        }
        Ok(Self {
            idle: Arc::new((Mutex::new(conns), Condvar::new())),
        })
    }

    pub(crate) fn checkout(&self) -> ReadGuard {
        let (mutex, cvar) = &*self.idle;
        let mut idle = lock(mutex);
        loop {
            if let Some(conn) = idle.pop() {
                return ReadGuard {
                    conn: Some(conn),
                    idle: Arc::clone(&self.idle),
                };
            }
            idle = cvar.wait(idle).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl std::ops::Deref for ReadGuard {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.conn.as_ref().expect("read guard connection present")
    }
}

impl Drop for ReadGuard {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            let (mutex, cvar) = &*self.idle;
            lock(mutex).push(conn);
            cvar.notify_one();
        }
    }
}

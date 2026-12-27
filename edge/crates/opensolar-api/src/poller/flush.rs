#[allow(unused_imports)]
use super::*;

/// Phase 1.1 (audit 2.2): telemetry flush decoupled from the poller.
///
/// The poller only buffers snapshots in RAM and `try_send`s a batch to
/// a dedicated flusher task when the configured flush interval has
/// elapsed — it never awaits SQLite, so an SD-card stall cannot stall
/// the 1-2s poll tick. The interval is respected as configured: the
/// old `pending >= 30` shortcut flushed every ~60s at a 2s poll (and
/// every 15s at 500ms) regardless of a longer configured interval.
/// If the bounded flusher queue is full (stall in progress), the
/// batch is re-queued into the buffer and retried next tick; the
/// buffer is capped, dropping oldest snapshots rather than growing
/// without bound during a long stall.
pub(super) const MAX_PENDING_SNAPSHOTS: usize = 3600; // ~2h at a 2s poll
pub(super) const FLUSH_QUEUE_CAP: usize = 4;

pub(crate) struct FlushBuffer {
    pub(super) pending: Vec<SiteSnapshot>,
    pub(super) last_flush: Instant,
    pub(super) dropped: u64,
}
impl FlushBuffer {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            pending: Vec::with_capacity(64),
            last_flush: now,
            dropped: 0,
        }
    }

    /// Buffer one snapshot; returns the batch to flush iff the
    /// configured interval has elapsed (count alone never flushes).
    pub(crate) fn push(
        &mut self,
        snap: SiteSnapshot,
        now: Instant,
        flush_interval: Duration,
    ) -> Option<Vec<SiteSnapshot>> {
        self.pending.push(snap);
        self.trim();
        if now.duration_since(self.last_flush) >= flush_interval && !self.pending.is_empty() {
            self.last_flush = now;
            Some(std::mem::take(&mut self.pending))
        } else {
            None
        }
    }

    /// Flusher queue was full: put the batch back (ahead of newer
    /// snapshots) and make the next tick retry immediately.
    pub(crate) fn requeue(
        &mut self,
        mut batch: Vec<SiteSnapshot>,
        now: Instant,
        flush_interval: Duration,
    ) {
        batch.append(&mut self.pending);
        self.pending = batch;
        self.trim();
        self.last_flush = now.checked_sub(flush_interval).unwrap_or(now);
    }

    /// Phase 1.2 shutdown: take everything still buffered.
    pub(crate) fn take_pending(&mut self) -> Vec<SiteSnapshot> {
        std::mem::take(&mut self.pending)
    }

    pub(super) fn trim(&mut self) {
        if self.pending.len() > MAX_PENDING_SNAPSHOTS {
            let excess = self.pending.len() - MAX_PENDING_SNAPSHOTS;
            self.pending.drain(..excess);
            self.dropped += excess as u64;
            tracing::warn!(
                "Telemetry flush buffer full (SD stall?); dropped {excess} oldest snapshots ({} total)",
                self.dropped
            );
        }
    }
}
pub(crate) enum FlushJob {
    Snapshots {
        batch: Vec<SiteSnapshot>,
        today: DailyEnergyTotals,
    },
    CompletedDay(DailyEnergyTotals),
}
/// Dedicated flusher task: the only place the poller's telemetry
/// writes are awaited, off the poll tick entirely.
pub(super) fn spawn_flush_worker<F, Fut>(
    handler: F,
) -> (mpsc::Sender<FlushJob>, tokio::task::JoinHandle<()>)
where
    F: FnMut(FlushJob) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let (tx, mut rx) = mpsc::channel::<FlushJob>(FLUSH_QUEUE_CAP);
    let handle = tokio::spawn(async move {
        let mut handler = handler;
        while let Some(job) = rx.recv().await {
            handler(job).await;
        }
    });
    (tx, handle)
}
pub(super) fn spawn_snapshot_flusher(
    storage: Arc<Storage>,
) -> (mpsc::Sender<FlushJob>, tokio::task::JoinHandle<()>) {
    spawn_flush_worker(move |job| {
        let storage = Arc::clone(&storage);
        async move {
            let result = tokio::task::spawn_blocking(move || match job {
                FlushJob::Snapshots { batch, today } => {
                    let r1 = storage.flush_snapshots(&batch);
                    let r2 = storage.upsert_daily_totals(&today);
                    (r1.map(|_| ()), r2)
                }
                FlushJob::CompletedDay(day) => (Ok(()), storage.upsert_daily_totals(&day)),
            })
            .await;
            match result {
                Ok((Err(e), _)) => {
                    tracing::error!("Failed flushing telemetry batch to SQLite: {e}")
                }
                Ok((_, Err(e))) => {
                    tracing::error!("Failed updating daily energy totals: {e}")
                }
                Err(e) => tracing::error!("Storage flush blocking task panicked: {e}"),
                Ok((Ok(()), Ok(()))) => {}
            }
        }
    })
}

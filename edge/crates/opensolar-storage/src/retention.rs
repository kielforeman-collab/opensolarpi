//! Phase 1.1 (audit 2.2): watermark/granularity telemetry retention.
//!
//! Previously every daily run re-aggregated, deleted and re-inserted
//! *all* history older than the cutoff as soon as one new day crossed
//! it — O(years) SD writes per day. Now a persisted watermark records
//! how far downsampling has progressed; each run processes only
//! `[watermark, cutoff)` in day-sized transaction chunks (watermark
//! advances inside the same transaction, so a power cut mid-run
//! resumes where it stopped), i.e. O(new day) in steady state.
//!
//! The cutoff is aligned down to a 5-minute bucket so a bucket that
//! straddles the cutoff is never averaged from a partial set of raw
//! points and then frozen. Space reclaim uses `incremental_vacuum`
//! (bounded pages per run) instead of a full `VACUUM` rewrite; a
//! legacy database without `auto_vacuum=INCREMENTAL` gets exactly one
//! full `VACUUM` to migrate, then incremental thereafter.

use crate::{HistoryPoint, RetentionReport, Storage};
use anyhow::Result;
use rusqlite::{params, Connection};

const BUCKET_S: i64 = 300;
const CHUNK_S: i64 = 86_400; // one day of newly-expired raw data per transaction
const WATERMARK_KEY: &str = "telemetry_retention_watermark_ts";
/// Pages reclaimed per retention run (~4 MiB at 4 KiB pages): bounds
/// SD write burst; the freelist drains over successive daily runs.
const INCREMENTAL_VACUUM_PAGES: i64 = 1000;

fn load_watermark(conn: &Connection, cutoff_bucket: i64) -> Result<i64> {
    let stored: Option<String> = conn
        .prepare_cached("SELECT value FROM kv_config WHERE key = ?1")?
        .query_row(params![WATERMARK_KEY], |r| r.get(0))
        .ok();
    if let Some(v) = stored.and_then(|s| s.parse::<i64>().ok()) {
        return Ok(v.min(cutoff_bucket));
    }
    // Legacy DB (no watermark yet): infer where already-downsampled
    // history ends and dense raw data begins, so upgrading does not
    // rewrite years of 5-minute buckets. Downsampled rows are
    // bucket-aligned and sparse (>= BUCKET_S apart); raw rows are
    // dense. The watermark is the bucket start of the first dense
    // run below the cutoff, or the cutoff itself if there is none.
    let first_dense: Option<i64> = conn
        .prepare_cached(
            "SELECT MIN(ts) FROM (
                 SELECT ts, LEAD(ts) OVER (ORDER BY ts) AS next_ts
                 FROM telemetry_points WHERE ts < ?1
             ) WHERE next_ts IS NOT NULL AND next_ts - ts < ?2",
        )?
        .query_row(params![cutoff_bucket, BUCKET_S], |r| r.get(0))
        .ok()
        .flatten();
    Ok(match first_dense {
        Some(ts) => (ts.div_euclid(BUCKET_S)) * BUCKET_S,
        None => cutoff_bucket,
    })
}

fn store_watermark(conn: &Connection, ts: i64) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO kv_config (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )?
    .execute(params![
        WATERMARK_KEY,
        ts.to_string(),
        chrono::Utc::now().to_rfc3339()
    ])?;
    Ok(())
}

/// Downsample one `[start, end)` chunk; returns (rows deleted, buckets inserted).
fn downsample_chunk(conn: &mut Connection, start: i64, end: i64) -> Result<(usize, usize)> {
    let tx = conn.transaction()?;
    let mut buckets: Vec<HistoryPoint> = Vec::new();
    {
        let mut stmt = tx.prepare_cached(
            "SELECT (ts / ?3) * ?3 AS bucket,
                    AVG(pv_w), AVG(grid_w), AVG(load_w), AVG(battery_w),
                    AVG(soc_pct), AVG(battery_v), AVG(load_l1_w), AVG(load_l2_w),
                    MAX(cell_delta_mv)
             FROM telemetry_points
             WHERE ts >= ?1 AND ts < ?2
             GROUP BY bucket
             ORDER BY bucket ASC",
        )?;
        let mut rows = stmt.query(params![start, end, BUCKET_S])?;
        while let Some(r) = rows.next()? {
            buckets.push(HistoryPoint {
                ts: r.get(0)?,
                pv_w: r.get(1)?,
                grid_w: r.get(2)?,
                load_w: r.get(3)?,
                battery_w: r.get(4)?,
                soc_pct: r.get(5)?,
                battery_v: r.get(6)?,
                load_l1_w: r.get(7)?,
                load_l2_w: r.get(8)?,
                cell_delta_mv: r.get(9)?,
            });
        }
    }
    // Skip the delete/re-insert entirely when the chunk is already
    // exactly its buckets (aligned, one row per bucket): no SD writes.
    let existing: i64 = tx
        .prepare_cached("SELECT COUNT(*) FROM telemetry_points WHERE ts >= ?1 AND ts < ?2")?
        .query_row(params![start, end], |r| r.get(0))?;
    let (deleted, inserted) = if existing as usize == buckets.len()
        && buckets.iter().all(|b| b.ts % BUCKET_S == 0)
        && {
            // count alone could hide unaligned rows; verify alignment
            let unaligned: i64 = tx
                .prepare_cached(
                    "SELECT COUNT(*) FROM telemetry_points
                     WHERE ts >= ?1 AND ts < ?2 AND ts % ?3 != 0",
                )?
                .query_row(params![start, end, BUCKET_S], |r| r.get(0))?;
            unaligned == 0
        } {
        (0, 0)
    } else {
        let deleted = tx.execute(
            "DELETE FROM telemetry_points WHERE ts >= ?1 AND ts < ?2",
            params![start, end],
        )?;
        {
            let mut ins = tx.prepare_cached(
                "INSERT OR REPLACE INTO telemetry_points
                 (ts, pv_w, grid_w, load_w, battery_w, soc_pct, battery_v, load_l1_w, load_l2_w, cell_delta_mv)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for b in &buckets {
                ins.execute(params![
                    b.ts,
                    b.pv_w,
                    b.grid_w,
                    b.load_w,
                    b.battery_w,
                    b.soc_pct,
                    b.battery_v,
                    b.load_l1_w,
                    b.load_l2_w,
                    b.cell_delta_mv,
                ])?;
            }
        }
        (deleted, buckets.len())
    };
    store_watermark(&tx, end)?;
    tx.commit()?;
    Ok((deleted, inserted))
}

impl Storage {
    /// Downsample raw telemetry older than `raw_keep_days` into
    /// 5-minute buckets, processing only the window since the last
    /// run's watermark (see module docs). `run_vacuum` additionally
    /// reclaims freelist pages incrementally.
    pub fn run_telemetry_retention(
        &self,
        now_ts: i64,
        raw_keep_days: i64,
        run_vacuum: bool,
    ) -> Result<RetentionReport> {
        let keep_days = raw_keep_days.max(1);
        let cutoff_ts = now_ts.saturating_sub(keep_days * 86_400);
        let cutoff_bucket = cutoff_ts.div_euclid(BUCKET_S) * BUCKET_S;
        self.write(move |conn| {
            let mut start = load_watermark(conn, cutoff_bucket)?;
            let mut raw_deleted = 0usize;
            let mut downsampled_inserted = 0usize;
            while start < cutoff_bucket {
                // Jump empty gaps (audit-verification §3.4): stepping
                // day-by-day from a watermark near epoch 0 (Pi booted
                // without RTC/NTP, dense rows at ts~100) executed
                // ~20,500 empty transactions before reaching real
                // data. MIN(ts) seeks straight to the next row; no
                // row below the cutoff means only the watermark
                // needs storing.
                let next_ts: Option<i64> = conn
                    .prepare_cached(
                        "SELECT MIN(ts) FROM telemetry_points
                         WHERE ts >= ?1 AND ts < ?2",
                    )?
                    .query_row(params![start, cutoff_bucket], |r| r.get(0))
                    .ok()
                    .flatten();
                let Some(next_ts) = next_ts else {
                    store_watermark(conn, cutoff_bucket)?;
                    break;
                };
                // Start at the bucket containing the next row (never
                // before `start`, which is bucket-aligned in every
                // path that sets it).
                start = start.max(next_ts.div_euclid(BUCKET_S) * BUCKET_S);
                let end = (start + CHUNK_S).min(cutoff_bucket);
                let (d, i) = downsample_chunk(conn, start, end)?;
                raw_deleted += d;
                downsampled_inserted += i;
                start = end;
            }
            let mut vacuumed = false;
            // Vacuum when this run freed pages OR earlier runs left a
            // freelist behind: gating on raw_deleted alone meant a
            // weekly vacuum day with zero expired rows deferred
            // reclaim another week (§3.4). A clean DB (freelist 0,
            // nothing deleted) still skips the checkpoint entirely.
            let freelist_pages: i64 = if run_vacuum && raw_deleted == 0 {
                conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?
            } else {
                0
            };
            if run_vacuum && (raw_deleted > 0 || freelist_pages > 0) {
                let auto_vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
                if auto_vacuum == 2 {
                    conn.execute_batch(&format!(
                        "PRAGMA wal_checkpoint(TRUNCATE);
                         PRAGMA incremental_vacuum({INCREMENTAL_VACUUM_PAGES});"
                    ))?;
                } else {
                    // One-time migration of a legacy DB to incremental
                    // auto-vacuum; full VACUUM is required to apply it.
                    conn.execute_batch(
                        "PRAGMA auto_vacuum = INCREMENTAL;
                         PRAGMA wal_checkpoint(TRUNCATE);
                         VACUUM;",
                    )?;
                }
                vacuumed = true;
            }
            Ok(RetentionReport {
                cutoff_ts,
                raw_deleted,
                downsampled_inserted,
                vacuumed,
            })
        })
    }
}

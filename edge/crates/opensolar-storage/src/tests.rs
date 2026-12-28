#[allow(unused_imports)]
use super::*;

#[test]
pub(super) fn sqlite_wal_flush_and_query_roundtrip() {
    let tmp = std::env::temp_dir().join(format!("osp_test_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let db = Storage::open(&tmp).unwrap();

    let now = Utc::now();
    let snap = SiteSnapshot {
        site_id: "home".into(),
        site_name: "Test".into(),
        timestamp: now,
        stale: false,
        age_seconds: 0.0,
        totals: TotalsMetrics {
            pv_power_w: 6420.0,
            grid_power_w: -1200.0,
            load_power_w: 3100.0,
            battery_power_w: 2120.0,
            battery_soc_pct: 78.5,
            battery_voltage_v: 53.2,
            ..Default::default()
        },
        inverters: vec![],
        battery_bank: BatteryBankMetrics::default(),
        system: SystemMetrics::default(),
        active_tou_tier: Some("Off-Peak".into()),
        active_tou_rate_usd: Some(0.16),
    };

    assert_eq!(db.flush_snapshots(&[snap]).unwrap(), 1);
    let hist = db
        .query_history(now.timestamp() - 60, now.timestamp() + 60, 1)
        .unwrap();
    assert_eq!(hist.len(), 1);
    assert!((hist[0].pv_w - 6420.0).abs() < 1e-3);

    let csv = db
        .export_history_csv(now.timestamp() - 60, now.timestamp() + 60, 1)
        .unwrap();
    assert!(csv.contains("6420.0"));

    // Verify Phase 2 write audit + automation rule persistence
    let wr = WriteResult {
        id: "wr-1".into(),
        timestamp: now,
        device_id: "inverter_1".into(),
        setting_key: "work_mode".into(),
        address: 13824,
        previous_value: Some(0.0),
        requested_value: 1.0,
        verified_value: Some(1.0),
        status: WriteStatus::Applied,
        message: "ok".into(),
        source: WriteSource::Ui,
        latency_ms: 42,
    };
    db.record_write_audit(&wr).unwrap();
    let audits = db.recent_write_audits(10).unwrap();
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].status, WriteStatus::Applied);
    let counts = db.today_eeprom_write_counts().unwrap();
    assert_eq!(counts.len(), 1);
    assert_eq!(counts[0].2, 1);

    let rule = AutomationRule {
        id: "r1".into(),
        name: "Low SOC Alert".into(),
        description: "Alert below 20%".into(),
        enabled: true,
        priority: 5,
        logic: LogicOp::And,
        conditions: vec![RuleCondition::BatterySoc {
            op: CompareOp::Lt,
            value: 20.0,
            hysteresis: 2.0,
        }],
        actions: vec![RuleAction::SendAlert {
            severity: "warning".into(),
            title: "Low Battery".into(),
            message: "SOC < 20%".into(),
            notify_on_clear: true,
        }],
        min_dwell_s: 15,
        cooldown_s: 300,
        dry_run: true,
    };
    db.upsert_automation_rule(&rule).unwrap();
    assert_eq!(db.load_automation_rules().unwrap().len(), 1);
    db.record_automation_audit("r1", "Low SOC Alert", "dry_run", "would fire")
        .unwrap();
    assert_eq!(db.recent_automation_audits(5).unwrap().len(), 1);
    assert!(db.delete_automation_rule("r1").unwrap());
    assert!(db.load_automation_rules().unwrap().is_empty());

    let _ = std::fs::remove_file(&tmp);
}
#[test]
pub(super) fn telemetry_retention_downsamples_old_rows_and_preserves_recent_raw_points() {
    let tmp = std::env::temp_dir().join(format!("osp_retention_test_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let db = Storage::open(&tmp).unwrap();

    let now_ts: i64 = 1_750_000_000;
    let old_bucket_a = ((now_ts - 35 * 86_400) / 300) * 300;
    let old_bucket_b = old_bucket_a + 300;
    let recent_base = now_ts - 3600;

    let make_snap = |ts: i64, pv_w: f64, cell_delta_mv: u16| SiteSnapshot {
        site_id: "home".into(),
        site_name: "Test".into(),
        timestamp: DateTime::<Utc>::from_timestamp(ts, 0).unwrap(),
        stale: false,
        age_seconds: 0.0,
        totals: TotalsMetrics {
            pv_power_w: pv_w,
            load_power_w: 1000.0,
            battery_soc_pct: 75.0,
            battery_voltage_v: 52.8,
            ..Default::default()
        },
        inverters: vec![],
        battery_bank: BatteryBankMetrics {
            cell_delta_mv: Some(cell_delta_mv),
            ..Default::default()
        },
        system: SystemMetrics::default(),
        active_tou_tier: None,
        active_tou_rate_usd: None,
    };

    let mut batch = Vec::new();
    // 10 high-frequency raw points in old bucket A (avg pv = 1000..1900 -> 1450, max delta = 39)
    for i in 0..10 {
        batch.push(make_snap(
            old_bucket_a + i * 2,
            1000.0 + (i as f64) * 100.0,
            30 + i as u16,
        ));
    }
    // 10 high-frequency raw points in old bucket B (pv = 2000)
    for i in 0..10 {
        batch.push(make_snap(old_bucket_b + i * 2, 2000.0, 18));
    }
    // 5 recent high-frequency raw points (must stay untouched)
    for i in 0..5 {
        batch.push(make_snap(recent_base + i * 2, 3500.0, 12));
    }
    db.flush_snapshots(&batch).unwrap();

    let rep = db.run_telemetry_retention(now_ts, 30, true).unwrap();
    assert_eq!(rep.raw_deleted, 20);
    assert_eq!(rep.downsampled_inserted, 2);
    assert!(rep.vacuumed);

    let old_pts = db
        .query_history(old_bucket_a - 10, old_bucket_b + 300, 1)
        .unwrap();
    assert_eq!(
        old_pts.len(),
        2,
        "Old raw rows must be collapsed into 2 five-minute buckets"
    );
    assert_eq!(old_pts[0].ts, old_bucket_a);
    assert!((old_pts[0].pv_w - 1450.0).abs() < 1e-6);
    assert!((old_pts[0].cell_delta_mv - 39.0).abs() < 1e-6);
    assert_eq!(old_pts[1].ts, old_bucket_b);
    assert!((old_pts[1].pv_w - 2000.0).abs() < 1e-6);

    let recent_pts = db.query_history(recent_base - 10, now_ts, 1).unwrap();
    assert_eq!(
        recent_pts.len(),
        5,
        "Recent (<30d) raw 2s points must be preserved"
    );

    // Second run is a no-op (no unnecessary SD-card rewrite)
    let rep2 = db.run_telemetry_retention(now_ts, 30, true).unwrap();
    assert_eq!(rep2.raw_deleted, 0);
    assert_eq!(rep2.downsampled_inserted, 0);
    assert!(!rep2.vacuumed);

    let _ = std::fs::remove_file(&tmp);
}
#[test]
pub(super) fn resolve_alert_flips_resolved_once_and_404s_unknown_id() {
    let tmp = std::env::temp_dir().join(format!("osp_test_alerts_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let db = Storage::open(&tmp).unwrap();

    db.record_alert("warning", "Low SOC", "Battery below 20%")
        .unwrap();
    db.record_alert("info", "Test", "Just a test").unwrap();
    let events = db.recent_alerts(10).unwrap();
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|e| !e.resolved));
    let first_id = events[0].id;

    // First resolve flips it; second is a no-op, not an error.
    assert!(db.resolve_alert(first_id).unwrap());
    assert!(!db.resolve_alert(first_id).unwrap());

    let events = db.recent_alerts(10).unwrap();
    let first = events.iter().find(|e| e.id == first_id).unwrap();
    assert!(first.resolved);
    assert!(events
        .iter()
        .filter(|e| e.id != first_id)
        .all(|e| !e.resolved));

    assert!(db.resolve_alert(first_id + 1000).is_err());

    let _ = std::fs::remove_file(&tmp);
}
pub(super) fn test_verification_record(device_id: &str) -> ProfileVerificationRecord {
    ProfileVerificationRecord {
        device_id: device_id.into(),
        profile_id: "ruixu_rx12k_saj_h2".into(),
        transport_fingerprint: serde_json::to_string(
            &DeviceConfig {
                id: device_id.into(),
                name: "RX-12K".into(),
                profile_id: "ruixu_rx12k_saj_h2".into(),
                enabled: true,
                allow_writes: false,
                transport: opensolar_core::TransportConfig::ModbusTcp {
                    host: "127.0.0.1".into(),
                    port: 15020,
                    unit_id: 1,
                },
            }
            .transport,
        )
        .unwrap(),
        scan_id: "scan-1".into(),
        confidence: 0.93,
        evidence: vec!["holding@16384: 12/12 sane".into()],
        verified_at: "2026-12-07T00:00:00Z".into(),
        method: "live-scan".into(),
        profile_content_hash: "testhash".into(),
    }
}
#[test]
pub(super) fn profile_verification_roundtrips_and_matches_only_current_device() {
    let tmp = std::env::temp_dir().join(format!("osp_test_verify_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let db = Storage::open(&tmp).unwrap();

    let dev = DeviceConfig {
        id: "detected-ruixu_rx12k_saj_h2".into(),
        name: "RX-12K".into(),
        profile_id: "ruixu_rx12k_saj_h2".into(),
        enabled: true,
        allow_writes: false,
        transport: opensolar_core::TransportConfig::ModbusTcp {
            host: "127.0.0.1".into(),
            port: 15020,
            unit_id: 1,
        },
    };
    assert!(!db.device_map_verified(&dev, "testhash"));

    let rec = test_verification_record(&dev.id);
    db.record_profile_verification(&rec).unwrap();
    assert!(db.device_map_verified(&dev, "testhash"));
    assert_eq!(db.list_profile_verifications().unwrap().len(), 1);

    // Same device, different transport (port moved) -> no longer verified.
    let mut moved = dev.clone();
    moved.transport = opensolar_core::TransportConfig::ModbusTcp {
        host: "127.0.0.1".into(),
        port: 15021,
        unit_id: 1,
    };
    assert!(!db.device_map_verified(&moved, "testhash"));

    // Same transport, different profile -> no longer verified.
    let mut swapped = dev.clone();
    swapped.profile_id = "eg4_12000xp_luxpower".into();
    assert!(!db.device_map_verified(&swapped, "testhash"));

    // A re-scan replaces the row (INSERT OR REPLACE).
    let mut rec2 = rec.clone();
    rec2.confidence = 0.97;
    rec2.scan_id = "scan-2".into();
    db.record_profile_verification(&rec2).unwrap();
    assert_eq!(db.list_profile_verifications().unwrap().len(), 1);
    assert_eq!(
        db.profile_verification(&dev.id)
            .unwrap()
            .unwrap()
            .confidence,
        0.97
    );
    assert!(db.profile_verification("no-such-device").unwrap().is_none());

    let _ = std::fs::remove_file(&tmp);
}
pub(super) fn temp_db(tag: &str) -> std::path::PathBuf {
    let tmp = std::env::temp_dir().join(format!(
        "osp_{tag}_{}_{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_file(&tmp);
    tmp
}
#[test]
pub(super) fn phase11_pragmas_indexes_and_writer_survives_panic() {
    let tmp = temp_db("pragmas");
    let db = Storage::open(&tmp).unwrap();
    let (busy, journal_limit, auto_vacuum, audit_idx, auto_idx) = db
        .read(|conn| {
            let pragma = |name: &str| -> Result<i64> {
                Ok(conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))?)
            };
            let idx = |name: &str| -> Result<i64> {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name=?1",
                    params![name],
                    |r| r.get(0),
                )?)
            };
            Ok((
                pragma("busy_timeout")?,
                pragma("journal_size_limit")?,
                pragma("auto_vacuum")?,
                idx("idx_write_audit_date_status")?,
                idx("idx_automation_audit_ts")?,
            ))
        })
        .unwrap();
    assert_eq!(busy, 5000);
    assert_eq!(journal_limit, 8 * 1024 * 1024);
    assert_eq!(auto_vacuum, 2, "INCREMENTAL auto-vacuum");
    assert_eq!(audit_idx, 1);
    assert_eq!(auto_idx, 1);

    // A panicking write job is an error for its caller, not a dead
    // writer / poisoned lock for everyone after it.
    let panicked: Result<()> = db.write(|_| panic!("simulated write panic"));
    assert!(panicked.is_err());
    db.save_kv("after_panic", "ok").unwrap();
    let mem = Storage::open(Path::new(":memory:")).unwrap();
    mem.save_kv("k", "v").unwrap();
    assert_eq!(mem.load_kv("k").unwrap().as_deref(), Some("v"));
    assert_eq!(db.load_kv("after_panic").unwrap().as_deref(), Some("ok"));
    let _ = std::fs::remove_file(&tmp);
}
#[test]
pub(super) fn retention_two_year_history_rewrites_only_the_new_day() {
    let tmp = temp_db("retention2y");
    let db = Storage::open(&tmp).unwrap();
    // Day-aligned timeline: cutoff at `cutoff`, one newly-expired
    // raw day just below it, two years of 5-min buckets below that.
    let cutoff: i64 = 1_749_945_600; // divisible by 86400 and 300
    assert_eq!(cutoff % 86_400, 0);
    let new_day_start = cutoff - 86_400;
    let history_start = new_day_start - 730 * 86_400;
    let now_ts = cutoff + 30 * 86_400;
    db.write(move |conn| {
        let tx = conn.transaction()?;
        {
            let mut ins = tx.prepare_cached(
                "INSERT INTO telemetry_points VALUES (?1,?2,0,1000,0,75,52.8,0,0,10)",
            )?;
            let mut ts = history_start;
            while ts < new_day_start {
                ins.execute(params![ts, 1000.0])?;
                ts += 300;
            }
            // Newly-expired raw day at 30s spacing, distinct value.
            let mut ts = new_day_start;
            while ts < cutoff {
                ins.execute(params![ts, 2000.0])?;
                ts += 30;
            }
            // Recent raw points above the cutoff stay untouched.
            for i in 0..5 {
                ins.execute(params![cutoff + i * 2, 3500.0])?;
            }
        }
        tx.commit()?;
        Ok(())
    })
    .unwrap();

    let rep = db.run_telemetry_retention(now_ts, 30, true).unwrap();
    assert_eq!(rep.raw_deleted, 2880, "only the new raw day is deleted");
    assert_eq!(
        rep.downsampled_inserted, 288,
        "only its 288 buckets inserted"
    );
    assert!(rep.vacuumed);

    let (history_rows, history_pv, new_rows, recent_rows) = db
        .read(|conn| {
            let count = |lo: i64, hi: i64| -> Result<i64> {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM telemetry_points WHERE ts>=?1 AND ts<?2",
                    params![lo, hi],
                    |r| r.get(0),
                )?)
            };
            Ok((
                count(history_start, new_day_start)?,
                conn.query_row(
                    "SELECT AVG(pv_w) FROM telemetry_points WHERE ts<?1",
                    params![new_day_start],
                    |r| r.get::<_, f64>(0),
                )?,
                count(new_day_start, cutoff)?,
                count(cutoff, cutoff + 86_400)?,
            ))
        })
        .unwrap();
    assert_eq!(history_rows, 730 * 288, "2y of buckets untouched");
    assert!((history_pv - 1000.0).abs() < 1e-9);
    assert_eq!(new_rows, 288);
    assert_eq!(recent_rows, 5);

    // Next day: another raw day crosses; again only that day moves.
    db.write(move |conn| {
        let tx = conn.transaction()?;
        {
            let mut ins = tx.prepare_cached(
                "INSERT OR REPLACE INTO telemetry_points VALUES (?1,3000,0,1000,0,75,52.8,0,0,10)",
            )?;
            let mut ts = cutoff;
            while ts < cutoff + 86_400 {
                ins.execute(params![ts])?;
                ts += 30;
            }
        }
        tx.commit()?;
        Ok(())
    })
    .unwrap();
    let rep2 = db
        .run_telemetry_retention(now_ts + 86_400, 30, true)
        .unwrap();
    // 2880 grid points + 4 unaligned recent points from day one.
    assert_eq!(rep2.raw_deleted, 2884);
    assert_eq!(rep2.downsampled_inserted, 288);
    let _ = std::fs::remove_file(&tmp);
}
#[test]
pub(super) fn wal_readers_run_during_writer_transaction_and_backup() {
    let tmp = temp_db("walreader");
    let backup = temp_db("walbackup");
    let db = std::sync::Arc::new(Storage::open(&tmp).unwrap());
    db.save_kv("seed", "1").unwrap();

    // Writer holds an open transaction (simulated SD stall mid-flush);
    // WAL readers must still answer promptly with pre-tx data.
    let writer_db = std::sync::Arc::clone(&db);
    let writer = std::thread::spawn(move || {
        writer_db.write(|conn| {
            let tx = conn.transaction()?;
            tx.execute("INSERT INTO kv_config VALUES ('in_tx','x','now')", [])?;
            std::thread::sleep(std::time::Duration::from_millis(400));
            tx.commit()?;
            Ok(())
        })
    });
    std::thread::sleep(std::time::Duration::from_millis(50));
    let t0 = std::time::Instant::now();
    assert_eq!(db.load_kv("seed").unwrap().as_deref(), Some("1"));
    assert!(db.load_kv("in_tx").unwrap().is_none());
    assert!(
        t0.elapsed() < std::time::Duration::from_millis(200),
        "reader blocked behind writer tx: {:?}",
        t0.elapsed()
    );
    writer.join().unwrap().unwrap();
    assert_eq!(db.load_kv("in_tx").unwrap().as_deref(), Some("x"));

    // Readers also keep working while VACUUM INTO backup runs.
    let backup_db = std::sync::Arc::clone(&db);
    let backup_path = backup.clone();
    let backup_thread = std::thread::spawn(move || backup_db.backup_to_file(&backup_path));
    for _ in 0..20 {
        assert_eq!(db.load_kv("seed").unwrap().as_deref(), Some("1"));
    }
    backup_thread.join().unwrap().unwrap();
    let restored = Storage::open(&backup).unwrap();
    assert_eq!(restored.load_kv("seed").unwrap().as_deref(), Some("1"));
    drop(restored);
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::remove_file(&backup);
}
#[test]
pub(super) fn retention_vacuum_migrates_legacy_db_to_incremental_auto_vacuum() {
    let tmp = temp_db("legacyvac");
    // Legacy DB: a table exists before Storage::open, so the
    // auto_vacuum pragma at open cannot take effect.
    {
        let conn = Connection::open(&tmp).unwrap();
        conn.execute_batch("CREATE TABLE legacy_marker (x INTEGER);")
            .unwrap();
    }
    let db = Storage::open(&tmp).unwrap();
    let before: i64 = db
        .read(|c| Ok(c.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(before, 0);
    let now_ts: i64 = 1_750_000_000;
    let old = ((now_ts - 35 * 86_400) / 300) * 300;
    db.write(move |conn| {
        let tx = conn.transaction()?;
        {
            let mut ins = tx.prepare_cached(
                "INSERT INTO telemetry_points VALUES (?1,1000,0,1000,0,75,52.8,0,0,10)",
            )?;
            for i in 0..10 {
                ins.execute(params![old + i * 2])?;
            }
        }
        tx.commit()?;
        Ok(())
    })
    .unwrap();
    let rep = db.run_telemetry_retention(now_ts, 30, true).unwrap();
    assert!(rep.vacuumed);
    // Via the writer: pooled readers opened pre-migration may
    // still report the header value they started with.
    let after: i64 = db
        .write(|c| Ok(c.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(after, 2, "one full VACUUM migrates to INCREMENTAL");
    let _ = std::fs::remove_file(&tmp);
}

#[test]
pub(super) fn retention_epoch0_rows_do_not_storm_empty_day_transactions() {
    // Audit-verification §3.4: a Pi booted without RTC/NTP writes
    // dense rows near epoch 0; the watermark starts at 0 and the
    // old loop stepped one transaction per empty day (~20,500) to
    // reach the cutoff. The MIN(ts) gap jump must collapse the two
    // epoch rows into bucket 0 and finish in one chunk.
    let tmp = std::env::temp_dir().join(format!("osp_retention_epoch0_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let db = Storage::open(&tmp).unwrap();
    db.write(move |conn| {
        let tx = conn.transaction()?;
        {
            let mut ins = tx.prepare_cached(
                "INSERT INTO telemetry_points VALUES (?1,1000,0,1000,0,75,52.8,0,0,10)",
            )?;
            ins.execute(params![100])?;
            ins.execute(params![102])?;
        }
        tx.commit()?;
        Ok(())
    })
    .unwrap();
    let now_ts: i64 = 1_750_000_000;
    let rep = db.run_telemetry_retention(now_ts, 30, true).unwrap();
    assert_eq!(rep.raw_deleted, 2);
    assert_eq!(rep.downsampled_inserted, 1);
    let pts = db.query_history(0, 300, 1).unwrap();
    assert_eq!(pts.len(), 1);
    assert_eq!(pts[0].ts, 0);
    // Watermark reached the cutoff: a second run is a no-op.
    let rep2 = db.run_telemetry_retention(now_ts, 30, true).unwrap();
    assert_eq!(rep2.raw_deleted, 0);
    assert_eq!(rep2.downsampled_inserted, 0);
    let _ = std::fs::remove_file(&tmp);
}

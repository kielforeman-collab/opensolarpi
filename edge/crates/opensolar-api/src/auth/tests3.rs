#[allow(unused_imports)]
use super::*;

/// Phase 0.1 (audit 1.2): a parallel burst of paired-device
/// requests must never 401 or trip the rate limiter, even while a
/// last-seen persistence write is in flight.
#[tokio::test]
pub(super) async fn paired_device_parallel_burst_no_lockout() {
    let dir = std::env::temp_dir().join(format!("osp_burst_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let storage = Arc::new(Storage::open(&dir.join("test.db")).unwrap());
    let mgr = Arc::new(EdgeAuthManager::load_or_init(&dir, &storage).unwrap());
    let (_info, token) = mgr
        .mint_paired_device(&storage, "Burst Phone", None)
        .await
        .unwrap();

    // Hold the persist lock so the debounced write stays in flight
    // for the whole burst (the old write-lock-across-save shape).
    let persist_guard = mgr.paired_persist_lock.lock().await;
    let persist_task = mgr
        .note_device_token_use(Arc::clone(&storage), &token)
        .expect("first use must spawn debounced persistence");

    let keys = ["ip:192.168.1.50", "edge:device-token"];
    let mut tasks = Vec::new();
    for _ in 0..64 {
        let mgr = Arc::clone(&mgr);
        let storage = Arc::clone(&storage);
        let token = token.clone();
        tasks.push(tokio::spawn(async move {
            // Mirror require_edge_auth's device-token path.
            assert!(mgr.rate_limiter.check(&keys).is_ok());
            assert!(mgr.verify_device_token(&token));
            mgr.rate_limiter.record_success(&keys);
            let _ = mgr.note_device_token_use(storage, &token);
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    assert!(
        mgr.rate_limiter.check(&keys).is_ok(),
        "owner burst must not be rate-limited"
    );
    // last_seen is stamped atomically, visible before persistence.
    let listed = mgr.list_paired_devices().await;
    assert!(listed[0].last_used_at.is_some());

    drop(persist_guard);
    persist_task.await.unwrap();
    // Debounce: a further use within the hour spawns no new write.
    assert!(mgr
        .note_device_token_use(Arc::clone(&storage), &token)
        .is_none());
    let raw_kv = storage.load_kv(PAIRED_DEVICES_KV_KEY).unwrap().unwrap();
    let records: Vec<PairedDevice> = serde_json::from_str(&raw_kv).unwrap();
    assert!(records[0].last_used_at.is_some());
    assert!(mgr.verify_device_token(&token));

    let _ = std::fs::remove_dir_all(&dir);
}
/// Phase 0.1 (audit 1.9): rate-limiter buckets, google_pending and
/// the whois cache are all capped/TTL-pruned under flood, and an
/// active lockout survives bucket eviction.
#[test]
pub(super) fn bounded_maps_survive_flood() {
    // Rate limiter: lock the global key, then flood distinct IPs.
    let rl = AuthRateLimiter::default();
    // 15 failures = backoff capped at 900s, so the lock cannot
    // legitimately expire while the flood below runs.
    for _ in 0..15 {
        rl.record_failure(&["ip:203.0.113.1", "edge:device-token"]);
    }
    assert!(rl.check(&["edge:device-token"]).is_err());
    for i in 0..(RATE_LIMIT_MAX_BUCKETS + 2000) {
        let ip_key = format!("ip:198.51.{}.{}", i / 256, i % 256);
        rl.record_failure(&[ip_key.as_str()]);
    }
    assert!(
        rl.bucket_count() <= RATE_LIMIT_MAX_BUCKETS,
        "buckets must stay capped, got {}",
        rl.bucket_count()
    );
    assert!(
        rl.check(&["edge:device-token"]).is_err(),
        "flood must not evict the active global lockout"
    );

    // Attempt window (Google start): max per window, then refused.
    let rl = AuthRateLimiter::default();
    for _ in 0..GOOGLE_START_MAX_PER_MIN {
        assert!(rl
            .check_attempt(
                &["ip-google:192.168.1.50", "edge:google-start"],
                GOOGLE_START_MAX_PER_MIN,
                StdDuration::from_secs(60),
            )
            .is_ok());
    }
    assert!(rl
        .check_attempt(
            &["ip-google:192.168.1.50", "edge:google-start"],
            GOOGLE_START_MAX_PER_MIN,
            StdDuration::from_secs(60),
        )
        .is_err());
    // A different IP is still bounded by the global key.
    assert!(rl
        .check_attempt(
            &["ip-google:192.168.1.51", "edge:google-start"],
            GOOGLE_START_MAX_PER_MIN,
            StdDuration::from_secs(60),
        )
        .is_err());

    // google_pending: cap refuses new flows, TTL prune frees room.
    let mut pending: HashMap<String, (String, String, String, i64)> = HashMap::new();
    let now = 1_700_000_000i64;
    for i in 0..(GOOGLE_PENDING_MAX + 100) {
        let inserted = google_pending_insert(
            &mut pending,
            format!("state-{i}"),
            (
                "n".into(),
                "v".into(),
                "r".into(),
                now + GOOGLE_PENDING_TTL_SECS,
            ),
            now,
        );
        assert_eq!(inserted, i < GOOGLE_PENDING_MAX);
    }
    assert_eq!(pending.len(), GOOGLE_PENDING_MAX);
    assert!(google_pending_insert(
        &mut pending,
        "state-after-ttl".into(),
        (
            "n".into(),
            "v".into(),
            "r".into(),
            now + 2 * GOOGLE_PENDING_TTL_SECS,
        ),
        now + GOOGLE_PENDING_TTL_SECS + 1,
    ));
    assert_eq!(pending.len(), 1, "expired flows must be pruned");

    // whois cache: cap + TTL prune.
    let mut cache: HashMap<IpAddr, (Instant, bool)> = HashMap::new();
    let t0 = Instant::now();
    for i in 0..(WHOIS_CACHE_MAX + 500) {
        let ip: IpAddr = format!("100.64.{}.{}", i / 256, i % 256).parse().unwrap();
        whois_cache_insert(&mut cache, ip, false, t0);
    }
    assert!(
        cache.len() <= WHOIS_CACHE_MAX,
        "whois cache must stay capped, got {}",
        cache.len()
    );
    let ip: IpAddr = "100.64.9.9".parse().unwrap();
    whois_cache_insert(
        &mut cache,
        ip,
        true,
        t0 + WHOIS_CACHE_TTL + StdDuration::from_secs(1),
    );
    assert_eq!(cache.len(), 1, "expired verdicts must be pruned");
    assert!(cache[&ip].1);
}
#[tokio::test]
pub(super) async fn login_burst_argon2_concurrency_capped_at_two() {
    // Phase 1.2: a burst of concurrent password verifications
    // queues on the semaphore — never more than 2 KDFs (and
    // their ~19 MiB allocations) at once, all still complete
    // with correct verdicts, and permits return afterwards.
    let phc = hash_password_async("correct horse battery staple".into())
        .await
        .unwrap();
    let mut handles = Vec::new();
    for i in 0..8 {
        let phc = phc.clone();
        handles.push(tokio::spawn(async move {
            if i % 2 == 0 {
                verify_password_async("correct horse battery staple".into(), phc).await
            } else {
                verify_password_async("wrong password".into(), phc).await
            }
        }));
    }
    for (i, h) in handles.into_iter().enumerate() {
        assert_eq!(h.await.unwrap(), i % 2 == 0, "verdict {i}");
    }
    assert!(
        argon2_peak_concurrency() <= 2,
        "peak KDF concurrency {} exceeded semaphore",
        argon2_peak_concurrency()
    );
    // Other tests share the process-wide semaphore; permits must
    // return once the whole burst (and any neighbours) finish.
    // Neighbouring login tests queue on the same 2 permits, so on a
    // slow/loaded runner they can hold them well past a few seconds
    // (Phase 2.1: the old 5s budget flaked twice in the full suite
    // while passing standalone and on main). A leaked permit never
    // returns, so a generous deadline still catches the real bug.
    for _ in 0..600 {
        if argon2_permits_available() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(argon2_permits_available(), 2, "permits must be returned");
}

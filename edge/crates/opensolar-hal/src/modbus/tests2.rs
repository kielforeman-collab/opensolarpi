#[allow(unused_imports)]
use super::*;

/// A read timeout on a reused socket is not replayed: one
/// request, ~one timeout, socket dropped for the next poll.
#[tokio::test]
pub(super) async fn timeout_on_reused_socket_is_not_replayed() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(AtomicUsize::new(0));
    let requests_srv = Arc::clone(&requests);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let requests = Arc::clone(&requests_srv);
            tokio::spawn(async move {
                let mut mbap = [0u8; 7];
                while socket.read_exact(&mut mbap).await.is_ok() {
                    let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                    let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                    let mut pdu = vec![0u8; length - 1];
                    if socket.read_exact(&mut pdu).await.is_err() {
                        break;
                    }
                    requests.fetch_add(1, Ordering::SeqCst);
                    let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                    if start == 999 {
                        continue; // never reply: client must time out once
                    }
                    let resp_pdu = vec![0x03, 0x02, 0x09, 0x65];
                    let mut frame = Vec::with_capacity(9);
                    frame.extend_from_slice(&tx_id.to_be_bytes());
                    frame.extend_from_slice(&0u16.to_be_bytes());
                    frame.extend_from_slice(&5u16.to_be_bytes());
                    frame.push(mbap[6]);
                    frame.extend_from_slice(&resp_pdu);
                    if socket.write_all(&frame).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let transport = TransportConfig::ModbusTcp {
        host: "127.0.0.1".into(),
        port,
        unit_id: 1,
    };
    // Warm the pooled socket.
    let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 100, 1, 500, 0)
        .await
        .unwrap();
    assert_eq!(regs, vec![2405]);
    let before = requests.load(Ordering::SeqCst);
    let t0 = Instant::now();
    let err = read_registers(&transport, RegisterSpace::Holding, 999, 1, 300, 0)
        .await
        .unwrap_err();
    assert!(!is_modbus_exception(&err));
    assert_eq!(
        requests.load(Ordering::SeqCst) - before,
        1,
        "timed-out read must not be replayed on a fresh socket"
    );
    assert!(
        t0.elapsed() < Duration::from_millis(550),
        "one 300ms timeout, not two: {:?}",
        t0.elapsed()
    );
}
/// Scan collision: while another holder owns the bus lock, a
/// scan on the same bus sends nothing; after release it runs,
/// chunking 200 registers into 125+75.
#[tokio::test]
pub(super) async fn scan_waits_for_bus_arbitrator_and_chunks() {
    let bank = Arc::new(RwLock::new(RegisterBank::default()));
    {
        let mut b = bank.write().await;
        for i in 0..200u16 {
            b.holding.insert(1000 + i, i);
        }
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(AtomicUsize::new(0));
    let requests_srv = Arc::clone(&requests);
    let srv_bank = Arc::clone(&bank);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let requests = Arc::clone(&requests_srv);
            let bank = Arc::clone(&srv_bank);
            tokio::spawn(async move {
                let mut mbap = [0u8; 7];
                while socket.read_exact(&mut mbap).await.is_ok() {
                    let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                    let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                    let mut pdu = vec![0u8; length - 1];
                    if socket.read_exact(&mut pdu).await.is_err() {
                        break;
                    }
                    requests.fetch_add(1, Ordering::SeqCst);
                    let resp_pdu = handle_server_pdu(&pdu, &bank).await;
                    let resp_len = (resp_pdu.len() + 1) as u16;
                    let mut frame = Vec::with_capacity(7 + resp_pdu.len());
                    frame.extend_from_slice(&tx_id.to_be_bytes());
                    frame.extend_from_slice(&0u16.to_be_bytes());
                    frame.extend_from_slice(&resp_len.to_be_bytes());
                    frame.push(mbap[6]);
                    frame.extend_from_slice(&resp_pdu);
                    if socket.write_all(&frame).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let transport = TransportConfig::ModbusTcp {
        host: "127.0.0.1".into(),
        port,
        unit_id: 1,
    };
    let arb = BusArbitrator::new();
    let held = arb.lock_bus(&transport).await;
    let scan_arb = arb.clone();
    let scan_transport = transport.clone();
    let scan = tokio::spawn(async move {
        scan_registers_on_bus(
            &scan_transport,
            RegisterSpace::Holding,
            1000,
            200,
            1000,
            &scan_arb,
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        requests.load(Ordering::SeqCst),
        0,
        "scan must not touch the bus while the arbitrator is held"
    );
    drop(held);
    let res = scan.await.unwrap().unwrap();
    assert_eq!(res.registers.len(), 200);
    assert_eq!(res.registers.get(&1199), Some(&199));
    assert_eq!(
        requests.load(Ordering::SeqCst),
        2,
        "200 registers chunk into 125+75 transactions"
    );
}

/// Circuit keys are per-unit: an offline unit 2 must not trip the
/// breaker for a healthy unit 1 on the same endpoint (multi-drop
/// RS485 / RTU-over-TCP bridge collision).
#[test]
pub(super) fn circuit_keys_isolate_unit_ids() {
    assert_ne!(
        tcp_circuit_key("10.0.0.1:502", 1),
        tcp_circuit_key("10.0.0.1:502", 2)
    );
    assert_ne!(
        rtu_tcp_circuit_key("10.0.0.1:502", 1),
        rtu_tcp_circuit_key("10.0.0.1:502", 2)
    );
    assert_ne!(
        serial_circuit_key("/dev/ttyUSB0", 9600, 1),
        serial_circuit_key("/dev/ttyUSB0", 9600, 2)
    );
    // Same unit, different framing/baud: still distinct circuits.
    assert_ne!(
        tcp_circuit_key("10.0.0.1:502", 1),
        rtu_tcp_circuit_key("10.0.0.1:502", 1)
    );
    assert_ne!(
        serial_circuit_key("/dev/ttyUSB0", 9600, 1),
        serial_circuit_key("/dev/ttyUSB0", 19200, 1)
    );
}

/// Behavioural multi-drop check: unit 2 silent (timeouts open its
/// circuit), unit 1 on the same endpoint keeps answering.
#[tokio::test]
pub(super) async fn offline_unit_does_not_trip_breaker_for_healthy_unit() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut mbap = [0u8; 7];
                while socket.read_exact(&mut mbap).await.is_ok() {
                    let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                    if !(2..=260).contains(&length) {
                        break;
                    }
                    let mut pdu = vec![0u8; length - 1];
                    if socket.read_exact(&mut pdu).await.is_err() {
                        break;
                    }
                    if mbap[6] != 1 {
                        continue; // unit 2 is offline: silence
                    }
                    let resp_pdu = vec![0x03, 0x02, 0x09, 0x65];
                    let mut frame = Vec::with_capacity(9);
                    frame.extend_from_slice(&mbap[0..2]);
                    frame.extend_from_slice(&0u16.to_be_bytes());
                    frame.extend_from_slice(&5u16.to_be_bytes());
                    frame.push(mbap[6]);
                    frame.extend_from_slice(&resp_pdu);
                    if socket.write_all(&frame).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let unit = |unit_id: u8| TransportConfig::ModbusTcp {
        host: "127.0.0.1".into(),
        port,
        unit_id,
    };
    // >threshold silent timeouts on unit 2 opens *its* circuit.
    let mut last_err = None;
    for _ in 0..CIRCUIT_FAILURE_THRESHOLD + 1 {
        last_err = read_registers(&unit(2), RegisterSpace::Holding, 100, 1, 200, 0)
            .await
            .err();
    }
    assert!(
        is_modbus_circuit_open(&last_err.unwrap()),
        "unit 2 circuit must open after repeated timeouts"
    );
    // Healthy unit 1 on the same endpoint is unaffected.
    let (regs, _) = read_registers(&unit(1), RegisterSpace::Holding, 100, 1, 500, 0)
        .await
        .expect("unit 1 must not be knocked offline by unit 2");
    assert_eq!(regs, vec![2405]);
}

/// Discovery bypass: probes neither fail fast on an open circuit
/// nor record failures against the polling breaker.
#[tokio::test]
pub(super) async fn circuit_bypass_neither_trips_nor_records() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepts = Arc::new(AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                break;
            };
            accepts_srv.fetch_add(1, Ordering::SeqCst);
            drop(socket);
        }
    });
    let transport = TransportConfig::ModbusTcp {
        host: "127.0.0.1".into(),
        port,
        unit_id: 7,
    };
    for _ in 0..CIRCUIT_FAILURE_THRESHOLD + 2 {
        let err = with_modbus_circuit_bypassed(read_registers(
            &transport,
            RegisterSpace::Holding,
            100,
            1,
            300,
            0,
        ))
        .await
        .unwrap_err();
        assert!(
            !is_modbus_circuit_open(&err),
            "bypassed probe must never see circuit-open: {err}"
        );
    }
    assert_eq!(
        accepts.load(Ordering::SeqCst),
        (CIRCUIT_FAILURE_THRESHOLD + 2) as usize,
        "every bypassed probe really attempted a connection"
    );
    // Failures under bypass were not recorded: a normal poll still
    // attempts (and fails on transport, not circuit-open).
    let err = read_registers(&transport, RegisterSpace::Holding, 100, 1, 300, 0)
        .await
        .unwrap_err();
    assert!(
        !is_modbus_circuit_open(&err),
        "bypassed failures must not open the polling circuit: {err}"
    );
}

/// Pool eviction: at cap, idle entries (even ones holding an open
/// socket) are evicted LRU-first; busy entries are never evicted.
#[test]
pub(super) fn pool_evicts_idle_entries_lru_first() {
    static TEST_POOL: ConnPool<u8> = OnceLock::new();
    let base = Instant::now();
    let at = |secs: u64| base + Duration::from_secs(secs);
    for i in 0..MAX_MODBUS_POOL_ENTRIES {
        // Drop the returned Arc: entry is idle (map-only), like a
        // pooled socket nobody is currently using.
        drop(pool_slot_at(&TEST_POOL, &format!("k{i}"), at(i as u64)));
    }
    // Touch k0 so k1 becomes least-recently-used; hold k2 busy.
    drop(pool_slot_at(&TEST_POOL, "k0", at(1000)));
    let busy = pool_slot_at(&TEST_POOL, "k2", at(1001));
    drop(pool_slot_at(&TEST_POOL, "new1", at(1002)));
    {
        let map = TEST_POOL.get().unwrap().lock().unwrap();
        assert_eq!(map.len(), MAX_MODBUS_POOL_ENTRIES);
        assert!(map.contains_key("k0"), "recently used entry kept");
        assert!(!map.contains_key("k1"), "LRU idle entry evicted");
        assert!(map.contains_key("k2"), "busy entry never evicted");
        assert!(map.contains_key("new1"));
    }
    drop(busy);
    // Next insertion evicts the new LRU idle entry (k3), proving
    // eviction keeps making room instead of falling through to
    // unpooled slots forever.
    drop(pool_slot_at(&TEST_POOL, "new2", at(1003)));
    let map = TEST_POOL.get().unwrap().lock().unwrap();
    assert_eq!(map.len(), MAX_MODBUS_POOL_ENTRIES);
    assert!(!map.contains_key("k3"), "next LRU idle entry evicted");
    assert!(map.contains_key("k2"));
    assert!(map.contains_key("new2"));
}

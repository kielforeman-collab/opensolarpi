#[allow(unused_imports)]
use super::*;

#[tokio::test]
pub(super) async fn modbus_tcp_roundtrip_client_and_server() {
    let bank = Arc::new(RwLock::new(RegisterBank::default()));
    {
        let mut b = bank.write().await;
        b.input.insert(100, 2405); // 240.5 V
        b.input.insert(101, 6000); // 60.00 Hz
        b.holding.insert(200, 82); // 82% SOC
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let bind = format!("127.0.0.1:{port}");
    let srv_bank = Arc::clone(&bank);
    tokio::spawn(async move {
        let _ = serve_modbus_tcp(&bind, srv_bank).await;
    });
    tokio::time::sleep(Duration::from_millis(50)).await;

    let transport = TransportConfig::ModbusTcp {
        host: "127.0.0.1".into(),
        port,
        unit_id: 1,
    };
    let (in_regs, _) = read_registers(&transport, RegisterSpace::Input, 100, 2, 1000, 0)
        .await
        .unwrap();
    assert_eq!(in_regs, vec![2405, 6000]);

    let (hold_regs, _) = read_registers(&transport, RegisterSpace::Holding, 200, 1, 1000, 0)
        .await
        .unwrap();
    assert_eq!(hold_regs, vec![82]);

    // FC 0x06 single write + readback
    write_holding_register(&transport, 200, 95, 1000, 0)
        .await
        .unwrap();
    let (verify1, _) = read_registers(&transport, RegisterSpace::Holding, 200, 1, 1000, 0)
        .await
        .unwrap();
    assert_eq!(verify1, vec![95]);

    // FC 0x10 multi-register write + readback
    write_holding_registers(&transport, 300, &[0x0001, 0x2345], 1000, 0)
        .await
        .unwrap();
    let (verify2, _) = read_registers(&transport, RegisterSpace::Holding, 300, 2, 1000, 0)
        .await
        .unwrap();
    assert_eq!(verify2, vec![0x0001, 0x2345]);
}
#[tokio::test]
pub(super) async fn modbus_tcp_reuses_persistent_connection_and_reconnects_on_drop() {
    let bank = Arc::new(RwLock::new(RegisterBank::default()));
    bank.write().await.holding.insert(10, 4242);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepts = Arc::new(AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);
    let srv_bank = Arc::clone(&bank);

    // First connection serves 3 requests then closes; second serves indefinitely.
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let conn_num = accepts_srv.fetch_add(1, Ordering::SeqCst) + 1;
            let bank = Arc::clone(&srv_bank);
            tokio::spawn(async move {
                let mut served = 0usize;
                let mut mbap = [0u8; 7];
                while socket.read_exact(&mut mbap).await.is_ok() {
                    let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                    let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                    let unit_id = mbap[6];
                    let mut pdu = vec![0u8; length - 1];
                    if socket.read_exact(&mut pdu).await.is_err() {
                        break;
                    }
                    let resp_pdu = handle_server_pdu(&pdu, &bank).await;
                    let resp_len = (resp_pdu.len() + 1) as u16;
                    let mut frame = Vec::with_capacity(7 + resp_pdu.len());
                    frame.extend_from_slice(&tx_id.to_be_bytes());
                    frame.extend_from_slice(&0u16.to_be_bytes());
                    frame.extend_from_slice(&resp_len.to_be_bytes());
                    frame.push(unit_id);
                    frame.extend_from_slice(&resp_pdu);
                    if socket.write_all(&frame).await.is_err() {
                        break;
                    }
                    served += 1;
                    if conn_num == 1 && served >= 3 {
                        // Force-close after 3rd response to exercise automatic reconnect
                        let _ = socket.shutdown().await;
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

    // 3 reads must reuse a single persistent TCP connection
    for _ in 0..3 {
        let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 10, 1, 1000, 0)
            .await
            .unwrap();
        assert_eq!(regs, vec![4242]);
    }
    assert_eq!(
        accepts.load(Ordering::SeqCst),
        1,
        "3 sequential Modbus TCP reads must reuse 1 persistent TCP connection"
    );

    // Give server a moment to close socket 1, then next read must transparently reconnect once
    tokio::time::sleep(Duration::from_millis(30)).await;
    let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 10, 1, 1000, 0)
        .await
        .unwrap();
    assert_eq!(regs, vec![4242]);
    assert_eq!(
        accepts.load(Ordering::SeqCst),
        2,
        "Dropped persistent connection must reconnect transparently on next read"
    );
}
#[test]
pub(super) fn next_tx_id_skips_zero_on_wraparound() {
    MODBUS_TX_ID.store(u16::MAX, Ordering::SeqCst);
    let ids: Vec<u16> = (0..5).map(|_| next_tx_id()).collect();
    assert!(
        ids.iter().all(|&id| id != 0),
        "next_tx_id must never return 0 across u16::MAX wraparound, got {ids:?}"
    );
}
#[tokio::test]
pub(super) async fn modbus_tcp_write_does_not_replay_after_response_drop() {
    let bank = Arc::new(RwLock::new(RegisterBank::default()));
    bank.write().await.holding.insert(10, 100);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let writes_received = Arc::new(AtomicUsize::new(0));
    let writes_srv = Arc::clone(&writes_received);
    let srv_bank = Arc::clone(&bank);

    // Server handles reads normally (warming the persistent TCP pool), then on a write
    // PDU (FC 0x06) commits the write and drops the socket without sending a reply.
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let writes = Arc::clone(&writes_srv);
            let bank = Arc::clone(&srv_bank);
            tokio::spawn(async move {
                let mut mbap = [0u8; 7];
                while socket.read_exact(&mut mbap).await.is_ok() {
                    let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                    let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                    let unit_id = mbap[6];
                    let mut pdu = vec![0u8; length - 1];
                    if socket.read_exact(&mut pdu).await.is_err() {
                        break;
                    }
                    if pdu[0] == 0x06 || pdu[0] == 0x10 {
                        writes.fetch_add(1, Ordering::SeqCst);
                        let _ = handle_server_pdu(&pdu, &bank).await;
                        // Drop socket without replying — simulates inverter committing write
                        // before a network hiccup/timeout.
                        let _ = socket.shutdown().await;
                        break;
                    }
                    let resp_pdu = handle_server_pdu(&pdu, &bank).await;
                    let resp_len = (resp_pdu.len() + 1) as u16;
                    let mut frame = Vec::with_capacity(7 + resp_pdu.len());
                    frame.extend_from_slice(&tx_id.to_be_bytes());
                    frame.extend_from_slice(&0u16.to_be_bytes());
                    frame.extend_from_slice(&resp_len.to_be_bytes());
                    frame.push(unit_id);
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

    // Warm persistent TCP socket so `reused == true` on the write call
    let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 10, 1, 500, 0)
        .await
        .unwrap();
    assert_eq!(regs, vec![100]);

    // Write fails because server closed without replying — MUST NOT replay a second time!
    let err = write_holding_register(&transport, 10, 200, 500, 0).await;
    assert!(err.is_err());
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(
        writes_received.load(Ordering::SeqCst),
        1,
        "Modbus write must NOT be replayed after socket drop/timeout"
    );
}
// ---- Item #23: RTU exception frames + unit-ID validation ----

#[test]
pub(super) fn modbus_exception_names_cover_common_codes() {
    assert_eq!(modbus_exception_name(0x01), "Illegal Function");
    assert_eq!(modbus_exception_name(0x02), "Illegal Data Address");
    assert_eq!(modbus_exception_name(0x03), "Illegal Data Value");
    assert_eq!(modbus_exception_name(0x04), "Server Device Failure");
    assert_eq!(
        modbus_exception_name(0x0B),
        "Gateway Target Device Failed to Respond"
    );
    assert_eq!(modbus_exception_name(0x7F), "Unknown exception");

    let err = modbus_exception_error(0x03, 0x02).to_string();
    assert!(
        err.contains("0x02"),
        "error names the exception code: {err}"
    );
    assert!(
        err.contains("Illegal Data Address"),
        "error names the cause: {err}"
    );
    assert!(
        err.contains("0x03"),
        "error names the requested function: {err}"
    );
    assert!(
        err.contains("register map"),
        "error hints at the likely fix: {err}"
    );
}
pub(super) fn rtu_frame(unit: u8, pdu: &[u8]) -> Vec<u8> {
    let mut frame = vec![unit];
    frame.extend_from_slice(pdu);
    append_crc16(&mut frame);
    frame
}
#[tokio::test]
pub(super) async fn rtu_frame_valid_response_passes_through() {
    let (mut client, mut device) = tokio::io::duplex(1024);
    let frame = rtu_frame(1, &[0x03, 0x02, 0x09, 0x65]); // 2405 = 240.5 V
    device.write_all(&frame).await.unwrap();
    let (pdu, raw) = read_rtu_frame(&mut client, 1, 4, Duration::from_millis(500), "test")
        .await
        .unwrap();
    assert_eq!(pdu, vec![0x03, 0x02, 0x09, 0x65]);
    assert_eq!(raw, frame);
}
#[tokio::test]
pub(super) async fn rtu_frame_exception_surfaces_named_error() {
    let (mut client, mut device) = tokio::io::duplex(1024);
    let frame = rtu_frame(1, &[0x83, 0x02]); // FC 0x03 + 0x80, Illegal Data Address
    device.write_all(&frame).await.unwrap();
    let err = read_rtu_frame(&mut client, 1, 4, Duration::from_millis(500), "test")
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("Illegal Data Address"), "named cause: {msg}");
    assert!(msg.contains("0x02"), "exception code: {msg}");
}
#[tokio::test]
pub(super) async fn rtu_frame_exception_with_bad_crc_is_rejected() {
    let (mut client, mut device) = tokio::io::duplex(1024);
    let mut frame = rtu_frame(1, &[0x83, 0x02]);
    let last = frame.len() - 1;
    frame[last] ^= 0xFF; // corrupt CRC
    device.write_all(&frame).await.unwrap();
    let err = read_rtu_frame(&mut client, 1, 4, Duration::from_millis(500), "test")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("CRC mismatch"), "{}", err);
}
#[tokio::test]
pub(super) async fn rtu_frame_wrong_unit_id_is_rejected() {
    let (mut client, mut device) = tokio::io::duplex(1024);
    // Valid frame, but from unit 7 while unit 1 was requested.
    let frame = rtu_frame(7, &[0x03, 0x02, 0x09, 0x65]);
    device.write_all(&frame).await.unwrap();
    let err = read_rtu_frame(&mut client, 1, 4, Duration::from_millis(500), "test")
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("wrong unit ID 7"),
        "names the responder: {msg}"
    );
    assert!(
        msg.contains("expected unit 1"),
        "names the expectation: {msg}"
    );
}
/// Fake RTU-over-TCP device: reads each 8-byte request and replies with `respond(req)`.
pub(super) async fn spawn_rtu_over_tcp_server<F>(respond: F) -> u16
where
    F: Fn(&[u8]) -> Vec<u8> + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let respond = Arc::new(respond);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let respond = Arc::clone(&respond);
            tokio::spawn(async move {
                let mut req = [0u8; 8];
                while socket.read_exact(&mut req).await.is_ok() {
                    let resp = respond(&req);
                    if socket.write_all(&resp).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    port
}
pub(super) fn rtu_transport(port: u16) -> TransportConfig {
    TransportConfig::RtuOverTcp {
        host: "127.0.0.1".into(),
        port,
        unit_id: 1,
    }
}
#[tokio::test]
pub(super) async fn rtu_over_tcp_exception_frame_returns_named_error_not_timeout() {
    let port = spawn_rtu_over_tcp_server(|_req| rtu_frame(1, &[0x83, 0x02])).await;
    let t0 = Instant::now();
    let err = read_registers(&rtu_transport(port), RegisterSpace::Input, 100, 1, 1000, 0)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("Illegal Data Address"), "named cause: {msg}");
    assert!(
        t0.elapsed() < Duration::from_millis(900),
        "exception frame must fail fast, not wait out the 1000 ms read timeout (took {:?})",
        t0.elapsed()
    );
}
#[tokio::test]
pub(super) async fn rtu_over_tcp_wrong_unit_id_is_rejected() {
    let port = spawn_rtu_over_tcp_server(|_req| rtu_frame(7, &[0x03, 0x02, 0x09, 0x65])).await;
    let err = read_registers(&rtu_transport(port), RegisterSpace::Input, 100, 1, 1000, 0)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("wrong unit ID 7"),
        "names the responder: {msg}"
    );
    assert!(
        msg.contains("expected unit 1"),
        "names the expectation: {msg}"
    );
}
#[tokio::test]
pub(super) async fn rtu_over_tcp_valid_frame_passes_through() {
    let port =
        spawn_rtu_over_tcp_server(|_req| rtu_frame(1, &[0x03, 0x04, 0x09, 0x65, 0x17, 0x70]))
            .await;
    let (regs, _) = read_registers(
        &rtu_transport(port),
        RegisterSpace::Holding,
        100,
        2,
        1000,
        0,
    )
    .await
    .unwrap();
    assert_eq!(regs, vec![2405, 6000]);
}
#[tokio::test]
pub(super) async fn rtu_over_tcp_write_exception_returns_named_error() {
    let port = spawn_rtu_over_tcp_server(|_req| rtu_frame(1, &[0x86, 0x03])).await;
    let err = write_holding_register(&rtu_transport(port), 200, 95, 1000, 0)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("Illegal Data Value"), "named cause: {msg}");
    assert!(msg.contains("0x03"), "exception code: {msg}");
}
#[tokio::test]
pub(super) async fn modbus_tcp_wrong_unit_id_is_rejected() {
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
                    let tx_id = u16::from_be_bytes([mbap[0], mbap[1]]);
                    let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                    let mut pdu = vec![0u8; length - 1];
                    if socket.read_exact(&mut pdu).await.is_err() {
                        break;
                    }
                    // Valid PDU, but the MBAP unit ID (9) is not the requested unit (1).
                    let resp_pdu = vec![0x03, 0x02, 0x09, 0x65];
                    let resp_len = (resp_pdu.len() + 1) as u16;
                    let mut frame = Vec::with_capacity(7 + resp_pdu.len());
                    frame.extend_from_slice(&tx_id.to_be_bytes());
                    frame.extend_from_slice(&0u16.to_be_bytes());
                    frame.extend_from_slice(&resp_len.to_be_bytes());
                    frame.push(9);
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
    let err = read_registers(&transport, RegisterSpace::Input, 100, 1, 1000, 0)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("wrong unit ID 9"),
        "names the responder: {msg}"
    );
    assert!(
        msg.contains("expected unit 1"),
        "names the expectation: {msg}"
    );
}
#[test]
pub(super) fn modbus_pool_is_capped_and_evicts_idle() {
    static TEST_POOL: ConnPool<u8> = OnceLock::new();
    for i in 0..(MAX_MODBUS_POOL_ENTRIES + 20) {
        let _ = pool_slot(&TEST_POOL, &format!("tcp:10.0.0.{i}:502"));
    }
    let len = TEST_POOL.get().unwrap().lock().unwrap().len();
    assert!(len <= MAX_MODBUS_POOL_ENTRIES, "pool len {len}");
    // Same key returns the same slot.
    let a = pool_slot(&TEST_POOL, "tcp:10.0.0.1:502");
    let b = pool_slot(&TEST_POOL, "tcp:10.0.0.1:502");
    assert!(Arc::ptr_eq(&a, &b));
}
// ---- Phase 1.3 (audit 2.4): exception vs transport, backoff ----

#[test]
pub(super) fn circuit_cooldown_escalates_and_caps() {
    assert_eq!(circuit_cooldown(0), Duration::ZERO);
    assert_eq!(circuit_cooldown(2), Duration::ZERO);
    assert_eq!(circuit_cooldown(3), Duration::from_secs(1));
    assert_eq!(circuit_cooldown(4), Duration::from_secs(2));
    assert_eq!(circuit_cooldown(5), Duration::from_secs(4));
    assert_eq!(circuit_cooldown(100), CIRCUIT_MAX_COOLDOWN);
    let exc = modbus_exception_error(0x03, 0x02);
    assert!(is_modbus_exception(&exc));
    assert!(!is_modbus_connect_error(&exc));
    assert!(!should_retry_stale(true, true, &exc));
}
/// Simulator exception must keep the pooled socket: the next read
/// succeeds on the *same* connection (accepts stays 1) instead
/// of drop+reconnect+replay.
#[tokio::test]
pub(super) async fn rtu_exception_keeps_socket_and_next_read_succeeds() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepts = Arc::new(AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            accepts_srv.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut req = [0u8; 8];
                while socket.read_exact(&mut req).await.is_ok() {
                    let start = u16::from_be_bytes([req[2], req[3]]);
                    let resp = if start == 999 {
                        rtu_frame(1, &[0x83, 0x02]) // Illegal Data Address
                    } else {
                        rtu_frame(1, &[0x03, 0x02, 0x09, 0x65])
                    };
                    if socket.write_all(&resp).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let transport = rtu_transport(port);
    let err = read_registers(&transport, RegisterSpace::Holding, 999, 1, 1000, 0)
        .await
        .unwrap_err();
    assert!(is_modbus_exception(&err), "typed exception: {err}");
    let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 100, 1, 1000, 0)
        .await
        .unwrap();
    assert_eq!(regs, vec![2405]);
    assert_eq!(
        accepts.load(Ordering::SeqCst),
        1,
        "exception must not drop the healthy pooled socket"
    );
}
#[tokio::test]
pub(super) async fn tcp_exception_keeps_socket() {
    let bank = Arc::new(RwLock::new(RegisterBank::default()));
    bank.write().await.holding.insert(100, 2405);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepts = Arc::new(AtomicUsize::new(0));
    let accepts_srv = Arc::clone(&accepts);
    let srv_bank = Arc::clone(&bank);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            accepts_srv.fetch_add(1, Ordering::SeqCst);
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
                    let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                    let resp_pdu = if start == 999 {
                        vec![0x83, 0x02]
                    } else {
                        handle_server_pdu(&pdu, &bank).await
                    };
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
    let err = read_registers(&transport, RegisterSpace::Holding, 999, 1, 1000, 0)
        .await
        .unwrap_err();
    assert!(is_modbus_exception(&err), "typed exception: {err}");
    let (regs, _) = read_registers(&transport, RegisterSpace::Holding, 100, 1, 1000, 0)
        .await
        .unwrap();
    assert_eq!(regs, vec![2405]);
    assert_eq!(accepts.load(Ordering::SeqCst), 1);
}
/// Reconnect storm bound: a device that accepts then drops every
/// connection gets at most CIRCUIT_FAILURE_THRESHOLD attempts,
/// then reads fail fast as circuit-open without new connects.
#[tokio::test]
pub(super) async fn reconnect_storm_is_bounded_by_circuit_breaker() {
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
            drop(socket); // accept then immediately drop
        }
    });
    let transport = TransportConfig::ModbusTcp {
        host: "127.0.0.1".into(),
        port,
        unit_id: 1,
    };
    let t0 = Instant::now();
    let mut circuit_open_seen = 0;
    for _ in 0..10 {
        let err = read_registers(&transport, RegisterSpace::Holding, 100, 1, 300, 0)
            .await
            .unwrap_err();
        if is_modbus_circuit_open(&err) {
            circuit_open_seen += 1;
        }
    }
    assert!(
        accepts.load(Ordering::SeqCst) <= CIRCUIT_FAILURE_THRESHOLD as usize,
        "10 polls against a dropping device must not mean 10 reconnects, got {}",
        accepts.load(Ordering::SeqCst)
    );
    assert!(
        circuit_open_seen >= 7,
        "later polls fail fast: {circuit_open_seen}"
    );
    assert!(
        t0.elapsed() < Duration::from_secs(5),
        "fail-fast, took {:?}",
        t0.elapsed()
    );
}

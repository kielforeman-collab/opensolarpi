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

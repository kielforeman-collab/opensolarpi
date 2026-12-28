#[allow(unused_imports)]
use super::*;

pub(super) fn rx12k_regs() -> Vec<u16> {
    // The RX-12K's first read block (grid, 0x4031-0x4045) as a live
    // unit reports it: R/S/T phase voltages ~120 V, currents ~12 A,
    // frequencies 60.01 Hz, powers ~1.5 kW. The detection probe
    // reads this block (21 registers @16433), so these are the
    // values that score the candidate. The 0x4000 head (mode,
    // faults, temps) is NOT probed — it carries almost no
    // identification signal.
    vec![
        1210, // 16433 grid_voltage_l1 = 121.0 V
        1230, // 16434 grid_current_r = 12.30 A
        6001, // 16435 grid_frequency = 60.01 Hz
        0,    // 16436 grid_dc_component_r
        1500, // 16437 grid_power_l1 = 1500 W
        1500, // 16438 grid_apparent_power_r = 1500 VA
        100,  // 16439 grid_power_factor_r
        1205, // 16440 grid_voltage_l2 = 120.5 V
        1150, // 16441 grid_current_s = 11.50 A
        6001, // 16442 grid_frequency_s = 60.01 Hz
        0,    // 16443 grid_dc_component_s
        1400, // 16444 grid_power_l2 = 1400 W
        1400, // 16445 grid_apparent_power_s = 1400 VA
        100,  // 16446 grid_power_factor_s
        1215, // 16447 grid_voltage_t = 121.5 V
        1100, // 16448 grid_current_t = 11.00 A
        6001, // 16449 grid_frequency_t = 60.01 Hz
        0,    // 16450 grid_dc_component_t
        1350, // 16451 grid_power_t = 1350 W
        1350, // 16452 grid_apparent_power_t = 1350 VA
        100,  // 16453 grid_power_factor_t
    ]
}
#[test]
pub(super) fn scores_sane_rx12k_window_high() {
    let reg = ProfileRegistry::load(None).unwrap();
    let prof = reg.get("ruixu_rx12k_saj_h2").unwrap();
    // 18 of the 21 grid readings decode to plausible values, so
    // the sane bonus caps at +0.35: 0.40 + 0.35 = 0.75. No enum
    // metric sits in the probed grid block (device_mode lives in
    // the 0x4000 head), so there is no +0.10 on top.
    let (conf, evidence) =
        score_profile_match(prof, RegisterSpace::Holding, 16433, &rx12k_regs(), 87);
    assert!(
        conf >= 0.70,
        "sane RX-12K grid window must score >= 0.70, got {conf:.2}"
    );
    assert!(
        evidence.iter().any(|e| e.contains("grid_frequency")),
        "evidence must name sane metrics: {evidence:?}"
    );
    assert!(
        evidence[0].contains("holding@16433"),
        "first evidence line must name the probed block: {}",
        evidence[0]
    );
}
#[test]
pub(super) fn all_zero_window_is_degenerate_and_scores_below_threshold() {
    let reg = ProfileRegistry::load(None).unwrap();
    let prof = reg.get("ruixu_rx12k_saj_h2").unwrap();
    let (conf, evidence) =
        score_profile_match(prof, RegisterSpace::Holding, 16384, &[0u16; 32], 12);
    assert!(
        conf < MIN_CANDIDATE_CONFIDENCE,
        "all-zero window must score below the candidate threshold, got {conf:.2}"
    );
    assert!(evidence
        .iter()
        .any(|e| e.contains("all 32 registers read 0")));
}
#[test]
pub(super) fn all_ffff_window_is_degenerate_and_scores_below_threshold() {
    let reg = ProfileRegistry::load(None).unwrap();
    let prof = reg.get("ruixu_rx12k_saj_h2").unwrap();
    let (conf, _) = score_profile_match(prof, RegisterSpace::Holding, 16384, &[0xFFFFu16; 32], 12);
    assert!(
        conf < MIN_CANDIDATE_CONFIDENCE,
        "all-0xFFFF window must score below the candidate threshold, got {conf:.2}"
    );
}
#[test]
pub(super) fn known_enum_value_scores_higher_than_unknown_enum_value() {
    let reg = ProfileRegistry::load(None).unwrap();
    let prof = reg.get("ruixu_rx12k_saj_h2").unwrap();
    // The 0x4000 head window (32 regs @16384): device_mode at
    // offset 4 plus two sane temps. An enum match counts as both
    // a known value (+0.10) and a sane reading (+0.05), so the
    // marginal value is +0.15 here — the old +0.10 assertion only
    // held because the old dense window saturated the sane cap.
    let mut head = vec![0u16; 32];
    head[4] = 2; // device_mode = Running (known)
    head[16] = 412; // inverter_temp = 41.2 C
    head[17] = 250; // environment_temp = 25.0 C
    let known = head.clone();
    let mut unknown = head.clone();
    unknown[4] = 99; // device_mode = 99 (not in enum_map)
    let (conf_known, evidence) =
        score_profile_match(prof, RegisterSpace::Holding, 16384, &known, 50);
    let (conf_unknown, _) = score_profile_match(prof, RegisterSpace::Holding, 16384, &unknown, 50);
    assert!(
        conf_known > conf_unknown,
        "known enum value must outscore unknown one: {conf_known:.2} vs {conf_unknown:.2}"
    );
    assert!(
        (conf_known - conf_unknown - 0.15).abs() < 1e-9,
        "enum match must be worth +0.10 known-value plus +0.05 sane, got diff {:.2}",
        conf_known - conf_unknown
    );
    assert!(
        evidence.iter().any(|e| e.contains("Running")),
        "known enum value device_mode=2 must appear in evidence: {evidence:?}"
    );
}
#[test]
pub(super) fn implausible_soc_is_flagged_and_lowers_confidence() {
    let reg = ProfileRegistry::load(None).unwrap();
    let prof = reg.get("ruixu_rx12k_saj_h2").unwrap();
    // Corrupt the R-phase frequency in the probed grid window:
    // 16435 raw 9000 decodes to 90.00 Hz, outside 45..65.
    let sane = rx12k_regs();
    let mut insane = rx12k_regs();
    insane[2] = 9000; // grid_frequency = 90.00 Hz
    let (conf_sane, _) = score_profile_match(prof, RegisterSpace::Holding, 16433, &sane, 50);
    let (conf_insane, evidence) =
        score_profile_match(prof, RegisterSpace::Holding, 16433, &insane, 50);
    assert!(
        conf_insane < conf_sane,
        "implausible frequency must lower confidence: {conf_insane:.2} vs {conf_sane:.2}"
    );
    assert!(
        evidence
            .iter()
            .any(|e| e.contains("grid_frequency") && e.contains("out of plausible range")),
        "evidence must flag the out-of-range metric: {evidence:?}"
    );
}
#[test]
pub(super) fn u32be_meter_metric_decodes_and_scores() {
    let reg = ProfileRegistry::load(None).unwrap();
    let prof = reg.get("shelly_pro_3em_modbus").unwrap();
    // Shelly input block @31013: grid_power_l1 i32_be @31013,
    // grid_voltage_l1 @31020 (0.1), grid_frequency @31025 (0.01).
    let mut regs = vec![0u16; 32];
    regs[0] = 0; // grid_power_l1 high word
    regs[1] = 1500; // grid_power_l1 = 1500 W
    regs[7] = 1210; // grid_voltage_l1 = 121.0 V
    regs[12] = 6000; // grid_frequency = 60.00 Hz
    let (conf, evidence) = score_profile_match(prof, RegisterSpace::Input, 31013, &regs, 40);
    assert!(
        conf >= 0.50,
        "sane Shelly window must score >= 0.50, got {conf:.2}"
    );
    assert!(evidence.iter().any(|e| e.contains("grid_power_l1")));
    assert!(evidence.iter().any(|e| e.contains("grid_frequency")));
}
#[test]
pub(super) fn candidate_transport_config_roundtrips_for_tcp_and_serial() {
    let tcp = DetectionCandidate {
        port: "192.168.1.50:502".into(),
        transport: DetectionTransport::ModbusTcp,
        profile_id: "eg4_12000xp_luxpower".into(),
        kind: DetectionKind::Inverter,
        baud: 19200,
        unit_id: 1,
        confidence: 0.9,
        evidence: vec![],
    };
    assert!(matches!(
        tcp.transport_config().unwrap(),
        TransportConfig::ModbusTcp { host, port: 502, unit_id: 1 } if host == "192.168.1.50"
    ));
    let serial = DetectionCandidate {
        port: "/dev/ttyUSB0".into(),
        transport: DetectionTransport::ModbusRtu,
        profile_id: "ruixu_rx12k_saj_h2".into(),
        kind: DetectionKind::Inverter,
        baud: 9600,
        unit_id: 1,
        confidence: 0.9,
        evidence: vec![],
    };
    assert!(matches!(
        serial.transport_config().unwrap(),
        TransportConfig::ModbusRtu { port, baud_rate: 9600, unit_id: 1 } if port == "/dev/ttyUSB0"
    ));
}
/// Virtual RX-12K + EG4 12000XP on one Modbus TCP server, probed by the
/// real engine: both profiles must surface as ranked candidates and a
/// dead host must yield none.
#[tokio::test]
pub(super) async fn engine_finds_rx12k_and_eg4_on_virtual_modbus_tcp() {
    let bank = Arc::new(AsyncRwLock::new(RegisterBank::default()));
    {
        let mut b = bank.write().await;
        // RX-12K first read block (grid @16433) as a live unit
        // reports it — see rx12k_regs().
        for (i, v) in rx12k_regs().into_iter().enumerate() {
            b.holding.insert(16433 + i as u16, v);
        }
        // EG4 12000XP input block @0: battery 51.2 V, SOC 74% packed,
        // PV 402.0 V / 4800 W, grid 121.3/121.0 V.
        b.input.insert(0, 2); // device_mode
        b.input.insert(1, 4020); // pv_voltage_1
        b.input.insert(4, 512); // battery_voltage
        b.input.insert(5, (100u16 << 8) | 74); // SOC/SOH packed
        b.input.insert(7, 4800); // pv_power_1
        b.input.insert(10, 1500); // battery_charge_power
        b.input.insert(12, 1213); // grid_voltage_l1
        b.input.insert(13, 1210); // grid_voltage_l2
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

    let reg = ProfileRegistry::load(None).unwrap();
    let opts = DetectionScanOptions {
        serial_ports: Some(vec![]),
        tcp_hosts: Some(vec![("127.0.0.1".into(), port)]),
        tcp_modes: Some(vec![DetectionTransport::ModbusTcp]),
        ..Default::default()
    };
    let candidates = run_detection_scan(&reg, &opts, None).await;

    let rx = candidates
        .iter()
        .find(|c| c.profile_id == "ruixu_rx12k_saj_h2")
        .expect("RX-12K must be detected on the virtual server");
    assert!(rx.confidence >= 0.70, "RX-12K confidence {}", rx.confidence);
    assert_eq!(rx.kind, DetectionKind::Inverter);
    assert_eq!(rx.transport, DetectionTransport::ModbusTcp);
    assert_eq!(rx.port, format!("127.0.0.1:{port}"));
    assert_eq!(rx.baud, 9600);
    assert_eq!(rx.unit_id, 1);
    assert!(!rx.evidence.is_empty());

    let eg4 = candidates
        .iter()
        .find(|c| c.profile_id == "eg4_12000xp_luxpower")
        .expect("EG4 12000XP must be detected on the virtual server");
    assert!(eg4.confidence >= 0.50, "EG4 confidence {}", eg4.confidence);

    // Sorted by confidence descending.
    for w in candidates.windows(2) {
        assert!(w[0].confidence >= w[1].confidence);
    }

    // A dead host (nothing listening) yields no candidates at all.
    let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);
    let dead_opts = DetectionScanOptions {
        serial_ports: Some(vec![]),
        tcp_hosts: Some(vec![("127.0.0.1".into(), dead_port)]),
        tcp_modes: Some(vec![DetectionTransport::ModbusTcp]),
        timeout_ms: Some(200),
        ..Default::default()
    };
    let dead = run_detection_scan(&reg, &dead_opts, None).await;
    assert!(
        dead.is_empty(),
        "dead TCP host must yield zero candidates, got {dead:?}"
    );
}
/// Audit 2.4: an unreachable TCP host short-circuits after the
/// first connect failure instead of probing every profile in
/// both framings (25-37.5s per dead IP before).
#[tokio::test]
pub(super) async fn unreachable_host_short_circuits_detection() {
    let reg = ProfileRegistry::load(None).unwrap();
    let opts = DetectionScanOptions {
        serial_ports: Some(vec![]),
        // Non-routable: connect either times out (300ms probe
        // timeout) or fails immediately — either way exactly
        // one attempt must abort the host.
        tcp_hosts: Some(vec![("10.255.255.1".into(), 502)]),
        timeout_ms: Some(300),
        ..Default::default()
    };
    let t0 = std::time::Instant::now();
    let candidates = run_detection_scan(&reg, &opts, None).await;
    assert!(candidates.is_empty());
    assert!(
        t0.elapsed() < Duration::from_secs(5),
        "dead host must short-circuit, took {:?}",
        t0.elapsed()
    );
}
/// A device answering every probe with a Modbus exception has
/// identified its framing: the other framing is not probed, so
/// requests == profiles-with-read-blocks, not double.
#[tokio::test]
pub(super) async fn exception_responses_identify_framing_and_skip_other_mode() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let reg = ProfileRegistry::load(None).unwrap();
    let expected = reg
        .list()
        .iter()
        .filter(|p| !p.read_blocks.is_empty())
        .count();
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
                    let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                    if !(2..=260).contains(&length) {
                        break;
                    }
                    let mut pdu = vec![0u8; length - 1];
                    if socket.read_exact(&mut pdu).await.is_err() {
                        break;
                    }
                    requests.fetch_add(1, Ordering::SeqCst);
                    let resp = vec![pdu[0] | 0x80, 0x02];
                    let mut frame = Vec::new();
                    frame.extend_from_slice(&mbap[0..2]);
                    frame.extend_from_slice(&0u16.to_be_bytes());
                    frame.extend_from_slice(&3u16.to_be_bytes());
                    frame.push(mbap[6]);
                    frame.extend_from_slice(&resp);
                    if socket.write_all(&frame).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let opts = DetectionScanOptions {
        serial_ports: Some(vec![]),
        tcp_hosts: Some(vec![("127.0.0.1".into(), port)]),
        timeout_ms: Some(500),
        ..Default::default()
    };
    let candidates = run_detection_scan(&reg, &opts, None).await;
    assert!(candidates.is_empty(), "exceptions are not candidates");
    assert_eq!(
        requests.load(Ordering::SeqCst),
        expected,
        "one framing probed once per profile; other framing skipped"
    );
}
/// Regression (audit-verification §2.2): a Waveshare-style
/// RTU-over-TCP bridge silently ignores MBAP framing. The sweep
/// probes ModbusTcp first, so >3 MBAP probes time out — that must
/// not abort the host (circuit-open mapped to Unreachable did)
/// before RtuOverTcp is ever attempted.
#[tokio::test]
pub(super) async fn rtu_over_tcp_discovered_after_silent_mbap_timeouts() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mbap_silenced = Arc::new(AtomicUsize::new(0));
    let mbap_srv = Arc::clone(&mbap_silenced);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mbap_silenced = Arc::clone(&mbap_srv);
            tokio::spawn(async move {
                // One request per write on loopback: MBAP read
                // requests are 12 bytes, RTU read requests 8.
                let mut buf = [0u8; 64];
                while let Ok(n) = socket.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let req = &buf[..n];
                    let is_rtu = n == 8 && opensolar_hal::verify_crc16(req);
                    if !is_rtu {
                        // MBAP garbage on an RTU bus: the device
                        // never answers (bad CRC/unit on the wire).
                        mbap_silenced.fetch_add(1, Ordering::SeqCst);
                        continue;
                    }
                    let (unit, fc) = (req[0], req[1]);
                    let start = u16::from_be_bytes([req[2], req[3]]);
                    let count = u16::from_be_bytes([req[4], req[5]]) as usize;
                    let regs: Vec<u16> = if start == 16433 {
                        let mut v = rx12k_regs();
                        v.resize(count, 0);
                        v.truncate(count);
                        v
                    } else {
                        vec![0; count]
                    };
                    let mut frame = vec![unit, fc, (count * 2) as u8];
                    for r in regs {
                        frame.extend_from_slice(&r.to_be_bytes());
                    }
                    opensolar_hal::append_crc16(&mut frame);
                    if socket.write_all(&frame).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    let reg = ProfileRegistry::load(None).unwrap();
    let opts = DetectionScanOptions {
        serial_ports: Some(vec![]),
        tcp_hosts: Some(vec![("127.0.0.1".into(), port)]),
        // Default tcp_modes: ModbusTcp first, then RtuOverTcp.
        unit_ids: Some(vec![1]),
        timeout_ms: Some(200),
        ..Default::default()
    };
    let candidates = run_detection_scan(&reg, &opts, None).await;
    assert!(
        mbap_silenced.load(Ordering::SeqCst) > 3,
        "test must actually exercise >3 silent MBAP timeouts, got {}",
        mbap_silenced.load(Ordering::SeqCst)
    );
    let rx = candidates
        .iter()
        .find(|c| c.profile_id == "ruixu_rx12k_saj_h2")
        .expect("RTU-over-TCP device must be discovered after MBAP timeouts");
    assert_eq!(rx.transport, DetectionTransport::RtuOverTcp);
    assert!(rx.confidence >= 0.70, "RX-12K confidence {}", rx.confidence);
}

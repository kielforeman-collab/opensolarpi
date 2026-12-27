//! Tests split from `first_run.rs` (Phase 2.2) — moved verbatim.

use super::*;

#[test]
fn payload_shape_matches_contract() {
    let p = build_onboarding_payload(
        "opensolar.local",
        "192.168.1.42",
        "osp-home",
        "ed25519:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        "OSP-AB12-CD34",
        1790000000,
        8080,
    );
    // Plain web link; authority is the LAN IP when known.
    assert!(p.starts_with("http://192.168.1.42:8080/setup?v=1&"));
    // Canonical param order (daemon OnboardingPayload::to_uri):
    // v, host, site, pub, claim, exp, then &ip=.
    assert!(p.starts_with(
        "http://192.168.1.42:8080/setup?v=1&host=opensolar.local&site=osp-home&pub=ed25519%3A"
    ));
    assert!(p.ends_with("&ip=192.168.1.42"));
    for kv in [
        "host=opensolar.local",
        "ip=192.168.1.42",
        "site=osp-home",
        "claim=OSP-AB12-CD34",
        "exp=1790000000",
    ] {
        assert!(p.contains(kv), "payload missing {kv}: {p}");
    }
    // The ed25519 public key is URL-encoded (':' and '=' must not
    // appear raw in a query value).
    assert!(p.contains("pub=ed25519%3A"));
    assert!(!p.contains("pub=ed25519:"));
    assert!(p.contains("%3D"));
}

#[test]
fn lan_hint_split() {
    assert_eq!(
        split_lan_hint("http://192.168.1.42:8080"),
        ("192.168.1.42".to_string(), "192.168.1.42".to_string(), 8080)
    );
    assert_eq!(
        split_lan_hint("http://opensolar.local:8080"),
        ("opensolar.local".to_string(), String::new(), 8080)
    );
    assert_eq!(
        split_lan_hint("http://192.168.1.42:18081"),
        (
            "192.168.1.42".to_string(),
            "192.168.1.42".to_string(),
            18081
        )
    );
    let p2 = build_onboarding_payload(
        "opensolar.local",
        "192.168.1.42",
        "osp-home",
        "ed25519:AAAA",
        "OSP-AB12-CD34",
        1790000000,
        18081,
    );
    assert!(p2.starts_with("http://192.168.1.42:18081/setup?"), "{p2}");
    assert!(p2.ends_with("&port=18081"), "{p2}");
    assert_eq!(
        split_lan_hint("opensolar.local"),
        ("opensolar.local".to_string(), String::new(), 8080)
    );
}

#[test]
fn phase_transitions() {
    let waiting = SetupPoll {
        reachable: true,
        ..Default::default()
    };
    assert_eq!(waiting.phase(), OnboardPhase::Waiting);
    let connected = SetupPoll {
        reachable: true,
        phone_connected: true,
        ..Default::default()
    };
    assert_eq!(connected.phase(), OnboardPhase::PhoneConnected);
    let done = SetupPoll {
        reachable: true,
        claimed: true,
        phone_connected: true,
        ..Default::default()
    };
    assert_eq!(done.phase(), OnboardPhase::Done);
    // Claimed wins over phone-connected.
    assert_eq!(done.phase(), OnboardPhase::Done);
}

#[test]
fn tailscale_state_mapping() {
    // Real daemon shape: {phase (snake_case), login_url?,
    // tailnet?, dns_name?, ip_addresses?, detail, error_kind?}
    let v = serde_json::json!({
        "phase": "connected",
        "ip_addresses": ["100.64.0.5"],
        "dns_name": "osp-home.tailnet.ts.net",
        "tailnet": "kiel@example.com",
        "detail": "Running",
    });
    assert_eq!(ts_state_from_str("waiting_login", &v), TsState::Waiting);
    assert_eq!(
        ts_state_from_str("waiting_approval", &v),
        TsState::WaitingApproval
    );
    assert_eq!(
        ts_state_from_str("connected", &v),
        TsState::Connected {
            tailnet_ip: "100.64.0.5".to_string(),
            magic_dns: "osp-home.tailnet.ts.net".to_string(),
            tailnet: "kiel@example.com".to_string(),
        }
    );
    assert_eq!(ts_state_from_str("expired", &v), TsState::Expired);
    assert_eq!(ts_state_from_str("idle", &v), TsState::Unknown);
    assert_eq!(ts_state_from_str("starting", &v), TsState::Unknown);
    assert_eq!(ts_state_from_str("bogus", &v), TsState::Unknown);
    // Failed splits on error_kind.
    let net = serde_json::json!({"error_kind": "network", "detail": "no route"});
    assert_eq!(ts_state_from_str("failed", &net), TsState::NoInternet);
    let appr = serde_json::json!({"error_kind": "needs_approval", "detail": "x"});
    assert_eq!(ts_state_from_str("failed", &appr), TsState::WaitingApproval);
    let lock = serde_json::json!({
        "error_kind": "tailnet_lock",
        "detail": "Tailnet Lock: needs signing from a trusted node.",
    });
    assert_eq!(
        ts_state_from_str("failed", &lock),
        TsState::Failed {
            detail: "Tailnet Lock: needs signing from a trusted node.".to_string(),
        }
    );
}

#[test]
fn demo_state_is_complete_for_screenshots() {
    let fr = FirstRun::new(true, true);
    assert!(fr.active);
    assert!(fr.setup.payload.is_some());
    assert_eq!(fr.setup.claim_code.as_deref(), Some("OSP-AB12-CD34"));
    assert_eq!(fr.ts, TsState::Waiting);
    assert!(fr.ts_url.is_some());
    assert_eq!(fr.phase(), OnboardPhase::Waiting);
}
#[test]
fn legacy_osp_uri_normalizes_to_web_link() {
    let legacy = "osp://onboard?v=1&host=opensolar.local&site=osp-home&pub=ed25519%3AAAA&claim=OSP-AB12-CD34&exp=1790000000&ip=192.168.1.42";
    assert_eq!(
        normalize_onboarding_uri(legacy),
        "http://192.168.1.42:8080/setup?v=1&host=opensolar.local&site=osp-home&pub=ed25519%3AAAA&claim=OSP-AB12-CD34&exp=1790000000&ip=192.168.1.42"
    );
    let web = "http://192.168.1.42:8080/setup?v=1&claim=X&exp=1";
    assert_eq!(normalize_onboarding_uri(web), web);
}

#[test]
fn exp_only_change_is_same_payload() {
    let a = "http://192.168.1.42:8080/setup?v=1&claim=OSP-AB12-CD34&exp=1790000000&ip=192.168.1.42";
    let b = "http://192.168.1.42:8080/setup?v=1&claim=OSP-AB12-CD34&exp=1790000001&ip=192.168.1.42";
    let c = "http://192.168.1.42:8080/setup?v=1&claim=OSP-ZZ99-YY88&exp=1790000600&ip=192.168.1.42";
    assert!(same_payload_except_exp(a, b));
    assert!(!same_payload_except_exp(a, c));
}

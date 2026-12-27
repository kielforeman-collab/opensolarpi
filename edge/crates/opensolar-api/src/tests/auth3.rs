#[allow(unused_imports)]
use super::*;

/// Claim-source gate: loopback/RFC1918 pass `is_local_request`;
/// public peers never claim. Tailnet (100.64/10 CGNAT) peers are
/// not "local" but may claim while unclaimed via
/// `claim_source_allowed` (whois-gated when an owner login is
/// configured). End-to-end loopback claim is covered by
/// `setup_claim_flow_single_use_and_device_token`.
#[test]
pub(super) fn setup_claim_guard_rejects_non_lan_peers() {
    use std::net::{IpAddr, SocketAddr};
    let dir = std::env::temp_dir().join(format!("osp_claim_lan_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let headers = axum::http::HeaderMap::new();
    let peer = |ip: &str| SocketAddr::new(ip.parse::<IpAddr>().unwrap(), 12345);
    assert!(state.auth.is_local_request(peer("127.0.0.1"), &headers));
    assert!(state.auth.is_local_request(peer("192.168.1.42"), &headers));
    assert!(state.auth.is_local_request(peer("10.0.0.5"), &headers));
    assert!(!state.auth.is_local_request(peer("203.0.113.5"), &headers));
    // Tailnet CGNAT is not RFC1918-local, but claim-eligible while
    // unclaimed (claim code still required); public is not.
    assert!(!state.auth.is_local_request(peer("100.64.0.7"), &headers));
    assert_eq!(
        state.auth.claim_peer_ip(peer("100.64.0.7"), &headers),
        Some("100.64.0.7".parse().unwrap())
    );
    assert!(crate::auth::EdgeAuthManager::is_tailnet_ip(
        "100.64.0.7".parse().unwrap()
    ));
    assert!(crate::auth::EdgeAuthManager::claim_source_allowed(
        false, true, false, None
    ));
    // Proxy headers from an untrusted peer hide the real caller:
    // claim_peer_ip fails closed even for a CGNAT peer.
    let mut proxied = axum::http::HeaderMap::new();
    proxied.insert("x-forwarded-for", HeaderValue::from_static("100.64.0.7"));
    assert_eq!(state.auth.claim_peer_ip(peer("100.64.0.7"), &proxied), None);
    let _ = std::fs::remove_dir_all(&dir);
}
/// Phase 1b #2/#6: the interactive login endpoints answer with a
/// well-formed status payload. This host has no usable `tailscale`
/// binary (the stub here rejects `--version`), so start fails cleanly
/// as not-installed instead of hanging — the real login flow needs a
/// Pi with Tailscale installed and a real account.
#[tokio::test]
pub(super) async fn tailscale_login_status_without_binary() {
    let dir = std::env::temp_dir().join(format!("osp_tslogin_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    let status: serde_json::Value = client
        .get(format!(
            "http://{addr}/api/v1/remote/tailscale/login/status"
        ))
        .header("Authorization", format!("Bearer {session_tok}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // No usable binary here: either idle (status read) …
    assert!(matches!(
        status["phase"].as_str(),
        Some("idle") | Some("failed")
    ));

    let start: serde_json::Value = client
        .post(format!("http://{addr}/api/v1/remote/tailscale/login/start"))
        .header("Authorization", format!("Bearer {session_tok}"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // …and start reports not-installed rather than spawning anything.
    // (On a host with a real tailscale binary this would be
    // starting/waiting_login instead.)
    if start["phase"] == "failed" {
        assert_eq!(start["error_kind"], "not_installed");
    } else {
        assert!(matches!(
            start["phase"].as_str(),
            Some("starting") | Some("waiting_login") | Some("connected")
        ));
    }

    let _ = std::fs::remove_dir_all(&dir);
}

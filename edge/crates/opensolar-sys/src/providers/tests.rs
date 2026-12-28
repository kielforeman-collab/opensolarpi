#[allow(unused_imports)]
use super::*;

#[test]
pub(super) fn login_url_extraction() {
    assert_eq!(
        extract_login_url("To sign in, visit https://login.tailscale.com/a/abc123XYZ-_"),
        Some("https://login.tailscale.com/a/abc123XYZ-_".into())
    );
    assert_eq!(extract_login_url("Success."), None);
    assert_eq!(
        extract_login_url("visit https://login.tailscale.com/a/abc."),
        Some("https://login.tailscale.com/a/abc".into())
    );
    assert_eq!(extract_login_url("https://login.tailscale.com/a/"), None);
}
#[test]
pub(super) fn tailscale_error_classification() {
    assert_eq!(
        classify_tailscale_error("tailnet lock is enabled for this tailnet"),
        "tailnet_lock"
    );
    assert_eq!(
        classify_tailscale_error("device is awaiting approval by a tailnet admin"),
        "needs_approval"
    );
    assert_eq!(
        classify_tailscale_error("failed to connect to local tailscaled: permission denied"),
        "permission"
    );
    assert_eq!(
        classify_tailscale_error("network is unreachable"),
        "network"
    );
    assert_eq!(classify_tailscale_error("some other failure"), "other");
}
#[test]
pub(super) fn status_json_parses_key_expiry_and_tailnet() {
    let val = serde_json::json!({
        "BackendState": "Running",
        "TailscaleIPs": ["100.64.0.7"],
        "Self": {
            "DNSName": "opensolarpi.tail123.ts.net.",
            "KeyExpiry": "2027-06-04T12:00:00Z"
        },
        "CurrentTailnet": { "Name": "user@gmail.com", "MagicDNSSuffix": "tail123.ts.net" }
    });
    let st = parse_tailscale_status_json(&val);
    assert!(st.running);
    assert_eq!(st.dns_name.as_deref(), Some("opensolarpi.tail123.ts.net"));
    assert_eq!(st.tailnet.as_deref(), Some("user@gmail.com"));
    assert_eq!(st.key_expiry.as_deref(), Some("2027-06-04T12:00:00Z"));
    assert!(st.key_expires_in_days.unwrap() > 100);
    assert!(!st.key_expiry_warning);
    assert_eq!(
        st.disable_key_expiry_url.as_deref(),
        Some(TAILSCALE_DISABLE_KEY_EXPIRY_URL)
    );
}
#[test]
pub(super) fn status_json_no_expiry_means_no_warning() {
    let val = serde_json::json!({
        "BackendState": "Running",
        "TailscaleIPs": ["100.64.0.7"],
        "Self": { "DNSName": "pi.ts.net.", "KeyExpiry": null },
        "CurrentTailnet": { "Name": "user@gmail.com" }
    });
    let st = parse_tailscale_status_json(&val);
    assert!(st.key_expiry.is_none());
    assert!(st.key_expires_in_days.is_none());
    assert!(!st.key_expiry_warning);
}
#[test]
pub(super) fn status_json_expiring_soon_warns() {
    let soon = (Utc::now() + chrono::Duration::days(5)).to_rfc3339();
    let val = serde_json::json!({
        "BackendState": "Running",
        "TailscaleIPs": ["100.64.0.7"],
        "Self": { "DNSName": "pi.ts.net.", "KeyExpiry": soon },
        "CurrentTailnet": { "Name": "user@gmail.com" }
    });
    let st = parse_tailscale_status_json(&val);
    assert_eq!(st.key_expires_in_days, Some(5));
    assert!(st.key_expiry_warning);
}
/// The two login tests each spawn a mock `up` child and wait on it
/// from separate tokio runtimes (one per #[tokio::test], run in
/// parallel by the harness). Tokio's SIGCHLD driver is process-global,
/// so parallel runtimes can steal each other's child-exit wakeup and
/// hang `wait()` indefinitely (observed on CI: one of the pair hung
/// in 3 of 4 runs while passing locally). Serialize them.
#[cfg(unix)]
static LOGIN_TEST_SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Mock `tailscale`: `version` succeeds, `up` records its pid and
/// sleeps like a login awaiting approval. Returns (manager, pid file).
#[cfg(unix)]
pub(super) fn mock_login_manager(tag: &str) -> (Arc<TailscaleLoginManager>, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("osp-ts-mock-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pids = dir.join("pids");
    let _ = std::fs::remove_file(&pids);
    let script = dir.join("tailscale");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = up ]; then\n\
               echo $$ >> {pids}\n\
               echo 'To sign in, visit https://login.tailscale.com/a/abc123'\n\
               exec sleep 60\n\
             fi\n\
             echo 1.0.0\n",
            pids = pids.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (
        Arc::new(TailscaleLoginManager::with_program(
            script.to_string_lossy().into_owned(),
        )),
        pids,
    )
}
#[cfg(unix)]
pub(super) fn mock_pids(pids: &std::path::Path) -> Vec<i32> {
    std::fs::read_to_string(pids)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().parse().ok())
        .collect()
}
/// Poll until the mock `up` child has recorded its pid. start()
/// returns as soon as the child is spawned; the script writes
/// the pid file asynchronously, so counting immediately races
/// (deterministic failure on loaded CI runners).
#[cfg(unix)]
pub(super) async fn wait_mock_pids(pids: &std::path::Path, want: usize) -> Vec<i32> {
    for _ in 0..100 {
        let got = mock_pids(pids);
        if got.len() >= want {
            return got;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    mock_pids(pids)
}
/// Regression (1.1): a second start() while a login is in progress
/// must return the existing session, not deadlock on the session
/// lock (status() under the guard) and not spawn a duplicate `up`.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
pub(super) async fn double_start_returns_existing_session_without_duplicate_child() {
    // Bounded + checkpointed: this pair hangs on CI runners while
    // passing locally (Phase 3.1/3.2); the log must show where.
    eprintln!("double_start: waiting for serial lock");
    let _serial =
        tokio::time::timeout(std::time::Duration::from_secs(60), LOGIN_TEST_SERIAL.lock())
            .await
            .expect("serial lock must not deadlock");
    eprintln!("double_start: serial lock held, starting");
    let (mgr, pids) = mock_login_manager("double");
    let first = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        mgr.start("pi", None, false),
    )
    .await
    .expect("first start must not deadlock");
    assert!(matches!(
        first.phase,
        TailscaleLoginPhase::Starting | TailscaleLoginPhase::WaitingLogin
    ));
    let second = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        mgr.start("pi", None, false),
    )
    .await
    .expect("double start must not deadlock");
    assert!(matches!(
        second.phase,
        TailscaleLoginPhase::Starting | TailscaleLoginPhase::WaitingLogin
    ));
    assert_eq!(
        wait_mock_pids(&pids, 1).await.len(),
        1,
        "exactly one `up` child"
    );
    tokio::time::timeout(std::time::Duration::from_secs(10), mgr.cancel())
        .await
        .expect("cancel must not deadlock");
}
/// Regression (1.1): cancel() must actually kill the `up` child.
/// The watchdog used to take the child out of the slot, so cancel
/// found `None` and the login process ran on.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
pub(super) async fn cancel_kills_login_child() {
    eprintln!("cancel_kills: waiting for serial lock");
    let _serial =
        tokio::time::timeout(std::time::Duration::from_secs(60), LOGIN_TEST_SERIAL.lock())
            .await
            .expect("serial lock must not deadlock");
    eprintln!("cancel_kills: serial lock held, starting");
    let (mgr, pids) = mock_login_manager("cancel");
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        mgr.start("pi", None, false),
    )
    .await
    .expect("start must not deadlock");
    eprintln!("cancel_kills: start returned");
    let pid = wait_mock_pids(&pids, 1).await[0];
    eprintln!("cancel_kills: mock pid {pid}");
    // Alive before cancel (signal 0 probe).
    assert!(Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .unwrap()
        .success());
    tokio::time::timeout(std::time::Duration::from_secs(10), mgr.cancel())
        .await
        .expect("cancel must not deadlock");
    eprintln!("cancel_kills: cancel returned");
    assert!(mgr.child.lock().await.is_none());
    assert_eq!(mgr.status().phase, TailscaleLoginPhase::Cancelled);
    // Dead after cancel: poll briefly for reaping.
    let mut dead = false;
    for _ in 0..50 {
        if !Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .unwrap()
            .success()
        {
            dead = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(dead, "cancel() must kill the login child (pid {pid})");
}

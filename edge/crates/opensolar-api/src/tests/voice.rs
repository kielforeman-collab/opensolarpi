#[allow(unused_imports)]
use super::*;

#[tokio::test]
pub(super) async fn voice_routes_are_auth_gated() {
    let dir = std::env::temp_dir().join(format!("osp_voice_auth_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let client = reqwest::Client::new();

    // GET status without a token → 401.
    let unauth_status = client
        .get(format!("http://{addr}/api/v1/voice/status"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_status.status(), StatusCode::UNAUTHORIZED);

    // POST turn without a token → 401 (never runs the voice binary).
    let unauth_turn = client
        .post(format!("http://{addr}/api/v1/voice/turn"))
        .body(b"RIFF\x00\x00\x00\x00WAVE".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_turn.status(), StatusCode::UNAUTHORIZED);

    // POST text without a token → 401.
    let unauth_text = client
        .post(format!("http://{addr}/api/v1/voice/text"))
        .json(&serde_json::json!({ "text": "what is the battery at" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_text.status(), StatusCode::UNAUTHORIZED);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn voice_status_returns_last_audit_entry() {
    let dir = std::env::temp_dir().join(format!("osp_voice_status_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let log_path = dir.join("voice-audit.jsonl");
    std::fs::write(
        &log_path,
        "{\"ts\":\"2026-12-07T10:00:00Z\",\"transcript\":\"what is the battery at\",\"reply\":\"Battery is at 74 percent.\"}\n",
    )
    .unwrap();
    // Point the status handler at the test log (no other test reads
    // this var).
    std::env::set_var("OPENSOLAR_VOICE_AUDIT_LOG", &log_path);
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    let resp = client
        .get(format!("http://{addr}/api/v1/voice/status"))
        .bearer_auth(&session_tok)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["wake_word"], "hey jarvis");
    assert_eq!(body["offline_only"], true);
    assert_eq!(body["last"]["transcript"], "what is the battery at");
    assert_eq!(body["last"]["reply"], "Battery is at 74 percent.");

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn voice_turn_rejects_non_wav_and_reports_missing_binary() {
    let dir = std::env::temp_dir().join(format!("osp_voice_turn_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    // Non-WAV bytes → 400, before any binary is spawned.
    let bad = client
        .post(format!("http://{addr}/api/v1/voice/turn"))
        .bearer_auth(&session_tok)
        .body(b"not a wav file at all".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    // A RIFF/WAVE header with a voice binary that does not exist →
    // 503 (spawn failure), not a fake turn result.
    std::env::set_var("OPENSOLAR_VOICE_BINARY", "/nonexistent/opensolarpi-voice");
    let missing = client
        .post(format!("http://{addr}/api/v1/voice/turn"))
        .bearer_auth(&session_tok)
        .body(b"RIFF\x00\x00\x00\x00WAVE".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::SERVICE_UNAVAILABLE);

    let _ = std::fs::remove_dir_all(&dir);
}
#[tokio::test]
pub(super) async fn voice_text_rejects_empty_and_reports_missing_binary() {
    let dir = std::env::temp_dir().join(format!("osp_voice_text_{}", Uuid::new_v4()));
    let state = make_test_state(&dir);
    let addr = spawn_test_server(Arc::clone(&state)).await;
    let (session_tok, _) = state.auth.issue_session_token().unwrap();
    let client = reqwest::Client::new();

    // Empty text → 400, before any binary is spawned.
    let empty = client
        .post(format!("http://{addr}/api/v1/voice/text"))
        .bearer_auth(&session_tok)
        .json(&serde_json::json!({ "text": "   " }))
        .send()
        .await
        .unwrap();
    assert_eq!(empty.status(), StatusCode::BAD_REQUEST);

    // A real question with a voice binary that does not exist →
    // 503 (spawn failure), not a fake answer.
    std::env::set_var("OPENSOLAR_VOICE_BINARY", "/nonexistent/opensolarpi-voice");
    let missing = client
        .post(format!("http://{addr}/api/v1/voice/text"))
        .bearer_auth(&session_tok)
        .json(&serde_json::json!({ "text": "what is the battery at" }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::SERVICE_UNAVAILABLE);

    let _ = std::fs::remove_dir_all(&dir);
}

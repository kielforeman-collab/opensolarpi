//! Handlers moved verbatim from `main.rs` (ws).

use crate::control::execute_audited_write;
use crate::state::SharedState;
use axum::extract::ws::Message;
use axum::extract::ws::WebSocket;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::Query;
use axum::extract::State;
use axum::http::header;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::Json;
use chrono::Utc;
use futures_util::SinkExt;
use futures_util::StreamExt;
use opensolar_core::topic_matches;
use opensolar_core::SiteSnapshot;
use opensolar_core::WriteRequest;
use opensolar_core::WriteSource;
use serde::Deserialize;
use serde::Serialize;
use std::sync::Arc;
use tokio::sync::broadcast;

#[derive(Deserialize)]
pub(crate) struct WsQuery {
    topics: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum WsClientCommand {
    SetSetting {
        device_id: String,
        setting_key: String,
        value: f64,
        #[serde(default)]
        dry_run: bool,
    },
}

pub(crate) async fn ws_stream(
    headers: axum::http::HeaderMap,
    ws: WebSocketUpgrade,
    State(state): State<Arc<SharedState>>,
    Query(q): Query<WsQuery>,
) -> Response {
    // Defense-in-depth: require Edge auth headers/cookie BEFORE upgrading.
    // Query `?token=` is intentionally NOT accepted on the Edge API.
    if !state.auth.auth_disabled() && !state.auth.is_request_authenticated(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer realm=\"OpenSolarPi\"")],
            Json(serde_json::json!({
                "error": "Authentication required for WebSocket stream",
                "auth_required": true,
            })),
        )
            .into_response();
    }
    let filter = q.topics.unwrap_or_else(|| "*".into());
    let has_v1_subprotocol = headers
        .get(header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|raw| raw.split(',').any(|p| p.trim() == "opensolar.v1"));
    let ws = if has_v1_subprotocol {
        ws.protocols(["opensolar.v1"])
    } else {
        ws
    };
    ws.on_upgrade(move |socket| handle_ws(socket, state, filter))
        .into_response()
}

#[derive(Serialize)]
pub(crate) struct WsEnvelope<'a> {
    kind: &'a str,
    snapshot: &'a SiteSnapshot,
}

pub(crate) fn format_ws_snapshot(snap: &SiteSnapshot, filter: &str) -> Option<String> {
    // Phase 4 #24: the WebSocket serves the same stale-marked projection
    // as REST — a client that connects while the poller is dead must get
    // `stale: true` with unknown values, not the frozen last-good frame.
    let snap = snap.clone().serve_view(Utc::now());
    let snap = &snap;
    if filter == "*" {
        serde_json::to_string(&WsEnvelope {
            kind: "snapshot",
            snapshot: snap,
        })
        .ok()
    } else {
        let topics: serde_json::Map<String, serde_json::Value> = snap
            .to_topic_map()
            .into_iter()
            .filter(|(k, _)| topic_matches(filter, k))
            .collect();
        serde_json::to_string(&serde_json::json!({
            "kind": "topics",
            "timestamp": snap.timestamp,
            "topics": topics
        }))
        .ok()
    }
}

pub(crate) async fn handle_ws(socket: WebSocket, state: Arc<SharedState>, filter: String) {
    let (mut sender, mut receiver) = socket.split();
    let unfiltered = filter == "*";

    // Send immediate latest snapshot on connect. Unfiltered clients
    // get the poller's pre-serialized shared frame (audit 2.3:
    // serialize once per tick, Arc<str> to every subscriber) unless
    // it is stale, in which case the stale-marked serve_view is
    // formatted fresh so a dead poller never looks live.
    if unfiltered {
        let cached = state.latest_ws.read().await.clone();
        let fresh = cached.filter(|(ts, _)| Utc::now().timestamp() - ts <= 5);
        match fresh {
            Some((_, frame)) => {
                if sender.send(Message::Text(frame)).await.is_err() {
                    return;
                }
            }
            None => {
                if let Some(latest) = state.latest.read().await.clone() {
                    if let Some(text) = format_ws_snapshot(&latest, &filter) {
                        if sender.send(Message::Text(text.into())).await.is_err() {
                            return;
                        }
                    }
                }
            }
        }
    } else if let Some(latest) = state.latest.read().await.clone() {
        if let Some(text) = format_ws_snapshot(&latest, &filter) {
            if sender.send(Message::Text(text.into())).await.is_err() {
                return;
            }
        }
    }

    // Unfiltered: shared pre-serialized frames. Filtered: per-client
    // topic projection from the shared Arc snapshot (only filtered
    // subscribers pay serialization, and only for their topics).
    // Subscribe only to the channel this client actually reads
    // (§3.7#7): the unused receiver still occupied a broadcast
    // slot and accumulated lag.
    let mut frame_rx = unfiltered.then(|| state.ws_tx.subscribe());
    let mut snap_rx = (!unfiltered).then(|| state.tx.subscribe());
    loop {
        tokio::select! {
            frame_res = async { frame_rx.as_mut().expect("unfiltered").recv().await }, if unfiltered => {
                match frame_res {
                    Ok(frame) => {
                        if sender.send(Message::Text(frame)).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            snap_res = async { snap_rx.as_mut().expect("filtered").recv().await }, if !unfiltered => {
                match snap_res {
                    Ok(snap) => {
                        if let Some(text) = format_ws_snapshot(&snap, &filter) {
                            if sender.send(Message::Text(text.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            ws_msg = receiver.next() => {
                match ws_msg {
                    Some(Ok(Message::Text(txt))) => {
                        if let Ok(WsClientCommand::SetSetting { device_id, setting_key, value, dry_run }) =
                            serde_json::from_str::<WsClientCommand>(&txt)
                        {
                            let res = execute_audited_write(&state, WriteRequest {
                                device_id,
                                setting_key,
                                value,
                                source: WriteSource::WebSocket,
                                dry_run,
                                reason: Some("WebSocket control command".into()),
                            }).await;
                            let reply = serde_json::json!({
                                "kind": "write_result",
                                "result": res,
                            });
                            if let Ok(out) = serde_json::to_string(&reply) {
                                if sender.send(Message::Text(out.into())).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    _ => {}
                }
            }
        }
    }
}

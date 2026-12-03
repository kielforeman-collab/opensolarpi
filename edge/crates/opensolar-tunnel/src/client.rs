use crate::identity::DeviceIdentity;
use anyhow::{anyhow, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use opensolar_core::{RemoteMode, SiteLivePill, SiteRole, TunnelFrame};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, RwLock};
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_tungstenite::connect_async;

/// Live tunnel telemetry shared between `opensolar-tunnel` and `opensolar-api`.
#[derive(Debug, Default)]
pub struct TunnelTelemetry {
    pub connected: AtomicBool,
    pub rtt_ms: AtomicU64,
    pub claimed: AtomicBool,
    pub last_error: RwLock<Option<String>>,
    pub assigned_site_id: RwLock<Option<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TunnelStatusSnapshot {
    pub connected: bool,
    pub claimed: bool,
    pub rtt_ms: Option<u64>,
    pub assigned_site_id: Option<String>,
    pub last_error: Option<String>,
}

impl TunnelTelemetry {
    pub async fn snapshot(&self) -> TunnelStatusSnapshot {
        let connected = self.connected.load(Ordering::Relaxed);
        let rtt = self.rtt_ms.load(Ordering::Relaxed);
        TunnelStatusSnapshot {
            connected,
            claimed: self.claimed.load(Ordering::Relaxed),
            rtt_ms: if connected && rtt > 0 { Some(rtt) } else { None },
            assigned_site_id: self.assigned_site_id.read().await.clone(),
            last_error: self.last_error.read().await.clone(),
        }
    }
}

/// Runtime parameters supplied on each connection attempt from the Pi's live config.
#[derive(Debug, Clone)]
pub struct TunnelConnectParams {
    pub mode: RemoteMode,
    pub relay_url: String,
    pub site_id: String,
    pub site_name: String,
    pub claim_code: String,
    pub lan_hint: Option<String>,
    pub ssh_enabled: bool,
    pub ssh_port: u16,
    pub local_api_base: String,
    /// Optional local Edge API token attached ONLY to loopback requests forwarded from the
    /// Ed25519-authenticated Relay tunnel after Pi-side RBAC verification.
    pub local_api_token: Option<String>,
    pub version: String,
}

/// Callback closures provided by `opensolar-api` so `opensolar-tunnel` stays decoupled from `SharedState`.
pub type ConfigSupplier = Arc<dyn Fn() -> futures_util::future::BoxFuture<'static, TunnelConnectParams> + Send + Sync>;
pub type PillSupplier = Arc<dyn Fn() -> futures_util::future::BoxFuture<'static, SiteLivePill> + Send + Sync>;

/// Spawn persistent outbound reverse-tunnel loop with automatic reconnect & live config awareness.
pub fn spawn_reverse_tunnel_client(
    identity: DeviceIdentity,
    telemetry: Arc<TunnelTelemetry>,
    get_params: ConfigSupplier,
    get_pill: PillSupplier,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut backoff_s = 2u64;
        loop {
            let params = get_params().await;
            if params.mode != RemoteMode::OpenRelay || params.relay_url.trim().is_empty() {
                telemetry.connected.store(false, Ordering::Relaxed);
                telemetry.rtt_ms.store(0, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_secs(3)).await;
                backoff_s = 2;
                continue;
            }

            match run_tunnel_session(&identity, &params, &telemetry, &get_params, &get_pill).await {
                Ok(_) => {
                    tracing::info!("Reverse tunnel session closed cleanly");
                    backoff_s = 2;
                }
                Err(e) => {
                    tracing::warn!("Reverse tunnel disconnected: {e} (retrying in {backoff_s}s)");
                    *telemetry.last_error.write().await = Some(e.to_string());
                }
            }

            telemetry.connected.store(false, Ordering::Relaxed);
            telemetry.rtt_ms.store(0, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_secs(backoff_s)).await;
            backoff_s = (backoff_s * 2).min(30);
        }
    })
}

fn normalize_tunnel_ws_url(base: &str) -> String {
    let trimmed = base.trim().trim_end_matches('/');
    let ws = if trimmed.starts_with("wss://") || trimmed.starts_with("ws://") {
        trimmed.to_string()
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        format!("wss://{trimmed}")
    };
    if ws.ends_with("/tunnel/connect") {
        ws
    } else {
        format!("{ws}/tunnel/connect")
    }
}

async fn run_tunnel_session(
    identity: &DeviceIdentity,
    initial: &TunnelConnectParams,
    telemetry: &Arc<TunnelTelemetry>,
    get_params: &ConfigSupplier,
    get_pill: &PillSupplier,
) -> Result<()> {
    let ws_url = normalize_tunnel_ws_url(&initial.relay_url);
    tracing::info!("Connecting outbound reverse tunnel to {ws_url}");
    let (ws_stream, _) = connect_async(&ws_url).await?;
    let (mut ws_sink, mut ws_source) = ws_stream.split();

    // Step 1: Expect AuthChallenge from Relay
    let challenge_nonce = match ws_source.next().await {
        Some(Ok(WsMsg::Text(txt))) => match serde_json::from_str::<TunnelFrame>(&txt)? {
            TunnelFrame::AuthChallenge { nonce } => nonce,
            other => return Err(anyhow!("Expected AuthChallenge, got {other:?}")),
        },
        other => return Err(anyhow!("Tunnel closed before AuthChallenge: {other:?}")),
    };

    // Step 2: Sign challenge nonce with persistent Ed25519 keypair
    let sig_b64 = identity.sign_b64(challenge_nonce.as_bytes());
    let auth_resp = TunnelFrame::AuthResponse {
        site_id: initial.site_id.clone(),
        site_name: initial.site_name.clone(),
        device_public_key: identity.public_key_str.clone(),
        claim_code: initial.claim_code.clone(),
        lan_hint: initial.lan_hint.clone(),
        ssh_enabled: initial.ssh_enabled,
        version: initial.version.clone(),
        signature_b64: sig_b64,
    };
    ws_sink
        .send(WsMsg::Text(serde_json::to_string(&auth_resp)?))
        .await?;

    // Step 3: Expect AuthOk
    match ws_source.next().await {
        Some(Ok(WsMsg::Text(txt))) => match serde_json::from_str::<TunnelFrame>(&txt)? {
            TunnelFrame::AuthOk {
                assigned_site_id,
                claimed,
                ..
            } => {
                telemetry.connected.store(true, Ordering::Relaxed);
                telemetry.claimed.store(claimed, Ordering::Relaxed);
                *telemetry.assigned_site_id.write().await = Some(assigned_site_id.clone());
                *telemetry.last_error.write().await = None;
                tracing::info!(
                    "Reverse tunnel authenticated (site_id={assigned_site_id}, claimed={claimed})"
                );
            }
            TunnelFrame::AuthError { reason } => {
                return Err(anyhow!("Relay rejected authentication: {reason}"));
            }
            other => return Err(anyhow!("Expected AuthOk, got {other:?}")),
        },
        other => return Err(anyhow!("Tunnel closed before AuthOk: {other:?}")),
    }

    // Channel for all multiplexed outbound tunnel frames (HTTP responses, WS frames, TCP chunks, heartbeats)
    let (out_tx, mut out_rx) = mpsc::channel::<TunnelFrame>(256);

    // Writer task forwarding `out_rx` onto the Relay WebSocket
    let writer_task = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            if let Ok(txt) = serde_json::to_string(&frame) {
                if ws_sink.send(WsMsg::Text(txt)).await.is_err() {
                    break;
                }
            }
        }
    });

    // Heartbeat task (10s interval) + detects config mode/relay changes
    let hb_tx = out_tx.clone();
    let hb_get_params = Arc::clone(get_params);
    let hb_get_pill = Arc::clone(get_pill);
    let initial_relay = initial.relay_url.clone();
    let initial_claim = initial.claim_code.clone();
    let initial_ssh = initial.ssh_enabled;
    let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
    let hb_task = tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(10));
        loop {
            tick.tick().await;
            let cur = hb_get_params().await;
            if cur.mode != RemoteMode::OpenRelay
                || cur.relay_url != initial_relay
                || cur.claim_code != initial_claim
                || cur.ssh_enabled != initial_ssh
            {
                let _ = cancel_tx.send(());
                break;
            }
            let pill = hb_get_pill().await;
            let frame = TunnelFrame::Heartbeat {
                ts_ms: Utc::now().timestamp_millis(),
                pill,
            };
            if hb_tx.send(frame).await.is_err() {
                break;
            }
        }
    });

    // Active multiplexed streams
    let ws_streams: Arc<RwLock<HashMap<String, mpsc::Sender<String>>>> =
        Arc::new(RwLock::new(HashMap::new()));
    let tcp_streams: Arc<RwLock<HashMap<String, mpsc::Sender<Vec<u8>>>>> =
        Arc::new(RwLock::new(HashMap::new()));

    let http_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?;
    let local_base = initial.local_api_base.trim_end_matches('/').to_string();
    let local_token = initial.local_api_token.clone();

    loop {
        tokio::select! {
            _ = &mut cancel_rx => {
                tracing::info!("Remote config changed — recycling reverse tunnel session");
                break;
            }
            msg = ws_source.next() => {
                let Some(Ok(ws_msg)) = msg else {
                    break;
                };
                let WsMsg::Text(txt) = ws_msg else {
                    if matches!(ws_msg, WsMsg::Close(_)) {
                        break;
                    }
                    continue;
                };
                let Ok(frame) = serde_json::from_str::<TunnelFrame>(&txt) else {
                    continue;
                };

                match frame {
                    TunnelFrame::HeartbeatAck { ts_ms } => {
                        let rtt = (Utc::now().timestamp_millis() - ts_ms).max(1) as u64;
                        telemetry.rtt_ms.store(rtt, Ordering::Relaxed);
                    }
                    TunnelFrame::HttpRequest {
                        req_id,
                        method,
                        path_and_query,
                        headers,
                        body_b64,
                        actor_role,
                    } => {
                        let tx = out_tx.clone();
                        let client = http_client.clone();
                        let base = local_base.clone();
                        let tok = local_token.clone();
                        tokio::spawn(async move {
                            let resp = proxy_local_http(
                                &client,
                                &base,
                                tok.as_deref(),
                                &req_id,
                                &method,
                                &path_and_query,
                                &headers,
                                &body_b64,
                                actor_role,
                            )
                            .await;
                            let _ = tx.send(resp).await;
                        });
                    }
                    TunnelFrame::WsOpen {
                        stream_id,
                        path_and_query,
                        actor_role,
                    } => {
                        let (in_tx, in_rx) = mpsc::channel::<String>(64);
                        ws_streams.write().await.insert(stream_id.clone(), in_tx);
                        let tx = out_tx.clone();
                        let base = local_base.clone();
                        let tok = local_token.clone();
                        let streams = Arc::clone(&ws_streams);
                        tokio::spawn(async move {
                            open_local_ws_bridge(
                                stream_id,
                                base,
                                tok,
                                path_and_query,
                                actor_role,
                                in_rx,
                                tx,
                                streams,
                            )
                            .await;
                        });
                    }
                    TunnelFrame::WsData { stream_id, text } => {
                        let maybe_tx = ws_streams.read().await.get(&stream_id).cloned();
                        if let Some(stx) = maybe_tx {
                            let _ = stx.send(text).await;
                        }
                    }
                    TunnelFrame::WsClose { stream_id, .. } => {
                        ws_streams.write().await.remove(&stream_id);
                    }
                    TunnelFrame::TcpOpen {
                        stream_id,
                        target_port,
                    } => {
                        let cur = get_params().await;
                        if !cur.ssh_enabled {
                            let _ = out_tx
                                .send(TunnelFrame::TcpClose {
                                    stream_id,
                                    reason: Some("E2EE Remote SSH is disabled on this Pi".into()),
                                })
                                .await;
                            continue;
                        }
                        // Only allow forwarding to the Pi's configured local SSH port (defense in depth)
                        let port = if target_port == 0 {
                            cur.ssh_port
                        } else if target_port == cur.ssh_port {
                            target_port
                        } else {
                            let _ = out_tx
                                .send(TunnelFrame::TcpClose {
                                    stream_id,
                                    reason: Some(format!(
                                        "Port {target_port} denied; only configured SSH port {} allowed",
                                        cur.ssh_port
                                    )),
                                })
                                .await;
                            continue;
                        };
                        let (in_tx, in_rx) = mpsc::channel::<Vec<u8>>(128);
                        tcp_streams.write().await.insert(stream_id.clone(), in_tx);
                        let tx = out_tx.clone();
                        let streams = Arc::clone(&tcp_streams);
                        tokio::spawn(async move {
                            open_local_tcp_bridge(stream_id, port, in_rx, tx, streams).await;
                        });
                    }
                    TunnelFrame::TcpData {
                        stream_id,
                        data_b64,
                    } => {
                        if let Ok(bytes) = B64.decode(&data_b64) {
                            let maybe_tx = tcp_streams.read().await.get(&stream_id).cloned();
                            if let Some(stx) = maybe_tx {
                                let _ = stx.send(bytes).await;
                            }
                        }
                    }
                    TunnelFrame::TcpClose { stream_id, .. } => {
                        tcp_streams.write().await.remove(&stream_id);
                    }
                    _ => {}
                }
            }
        }
    }

    hb_task.abort();
    writer_task.abort();
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn proxy_local_http(
    client: &reqwest::Client,
    local_base: &str,
    local_token: Option<&str>,
    req_id: &str,
    method: &str,
    path_and_query: &str,
    headers: &BTreeMap<String, String>,
    body_b64: &str,
    actor_role: SiteRole,
) -> TunnelFrame {
    // Defense-in-depth RBAC check on the Pi side too: Viewers are strictly read-only
    // AND cannot read admin-only endpoints (/config, /remote/*, /integrations/*, /settings, /sys/*, /diagnostics/*).
    if !actor_role.can_access_proxy_request(method, path_and_query) {
        let err_body = serde_json::json!({
            "error": "Forbidden: Viewer role cannot modify settings or access admin/configuration endpoints"
        })
        .to_string();
        let mut resp_headers = BTreeMap::new();
        resp_headers.insert("content-type".into(), "application/json".into());
        return TunnelFrame::HttpResponse {
            req_id: req_id.to_string(),
            status: 403,
            headers: resp_headers,
            body_b64: B64.encode(err_body.as_bytes()),
        };
    }

    let safe_path = if path_and_query.starts_with('/') {
        path_and_query.to_string()
    } else {
        format!("/{path_and_query}")
    };
    let url = format!("{local_base}{safe_path}");

    let req_method = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut rb = client.request(req_method, &url);
    if let Some(tok) = local_token {
        if !tok.is_empty() {
            rb = rb.header("X-OpenSolar-Token", tok);
        }
    }
    for (k, v) in headers {
        let lower = k.to_ascii_lowercase();
        if matches!(lower.as_str(), "content-type" | "accept") {
            rb = rb.header(k, v);
        }
    }
    if !body_b64.is_empty() {
        if let Ok(bytes) = B64.decode(body_b64) {
            rb = rb.body(bytes);
        }
    }

    match rb.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let mut out_headers = BTreeMap::new();
            for (k, v) in resp.headers() {
                let name = k.as_str().to_ascii_lowercase();
                if matches!(name.as_str(), "content-type" | "content-disposition") {
                    if let Ok(val) = v.to_str() {
                        out_headers.insert(name, val.to_string());
                    }
                }
            }
            let bytes = resp.bytes().await.unwrap_or_default();
            TunnelFrame::HttpResponse {
                req_id: req_id.to_string(),
                status,
                headers: out_headers,
                body_b64: B64.encode(&bytes),
            }
        }
        Err(e) => {
            let err_body = serde_json::json!({"error": format!("Local Pi proxy error: {e}")}).to_string();
            let mut out_headers = BTreeMap::new();
            out_headers.insert("content-type".into(), "application/json".into());
            TunnelFrame::HttpResponse {
                req_id: req_id.to_string(),
                status: 502,
                headers: out_headers,
                body_b64: B64.encode(err_body.as_bytes()),
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn open_local_ws_bridge(
    stream_id: String,
    local_base: String,
    local_token: Option<String>,
    path_and_query: String,
    actor_role: SiteRole,
    mut in_rx: mpsc::Receiver<String>,
    out_tx: mpsc::Sender<TunnelFrame>,
    streams: Arc<RwLock<HashMap<String, mpsc::Sender<String>>>>,
) {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::HeaderValue;

    let ws_base = local_base
        .replacen("https://", "wss://", 1)
        .replacen("http://", "ws://", 1);
    let safe_path = if path_and_query.starts_with('/') {
        path_and_query
    } else {
        format!("/{path_and_query}")
    };
    let url = format!("{ws_base}{safe_path}");

    let Ok(mut req) = url.into_client_request() else {
        streams.write().await.remove(&stream_id);
        return;
    };
    if let Some(tok) = local_token.as_deref().filter(|t| !t.is_empty()) {
        if let Ok(hv) = HeaderValue::from_str(tok) {
            req.headers_mut().insert("x-opensolar-token", hv);
        }
    }

    let Ok((ws, _)) = connect_async(req).await else {
        streams.write().await.remove(&stream_id);
        let _ = out_tx
            .send(TunnelFrame::WsClose {
                stream_id,
                reason: Some("Failed connecting local Pi WebSocket".into()),
            })
            .await;
        return;
    };

    let (mut local_sink, mut local_source) = ws.split();

    let sid_in = stream_id.clone();
    let out_tx_err = out_tx.clone();
    let in_task = tokio::spawn(async move {
        while let Some(text) = in_rx.recv().await {
            if !actor_role.can_control() {
                let denied = serde_json::json!({
                    "kind": "error",
                    "error": "Viewer role cannot issue WebSocket control commands"
                })
                .to_string();
                let _ = out_tx_err
                    .send(TunnelFrame::WsData {
                        stream_id: sid_in.clone(),
                        text: denied,
                    })
                    .await;
                continue;
            }
            if local_sink.send(WsMsg::Text(text)).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = local_source.next().await {
        match msg {
            WsMsg::Text(text) => {
                if out_tx
                    .send(TunnelFrame::WsData {
                        stream_id: stream_id.clone(),
                        text,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
            WsMsg::Close(_) => break,
            _ => {}
        }
    }

    in_task.abort();
    streams.write().await.remove(&stream_id);
    let _ = out_tx
        .send(TunnelFrame::WsClose {
            stream_id,
            reason: None,
        })
        .await;
}

async fn open_local_tcp_bridge(
    stream_id: String,
    target_port: u16,
    mut in_rx: mpsc::Receiver<Vec<u8>>,
    out_tx: mpsc::Sender<TunnelFrame>,
    streams: Arc<RwLock<HashMap<String, mpsc::Sender<Vec<u8>>>>>,
) {
    let addr = format!("127.0.0.1:{target_port}");
    let Ok(tcp) = TcpStream::connect(&addr).await else {
        streams.write().await.remove(&stream_id);
        let _ = out_tx
            .send(TunnelFrame::TcpClose {
                stream_id,
                reason: Some(format!("Failed connecting to local SSH daemon at {addr}")),
            })
            .await;
        return;
    };

    let (mut reader, mut writer) = tcp.into_split();

    let write_task = tokio::spawn(async move {
        while let Some(chunk) = in_rx.recv().await {
            if writer.write_all(&chunk).await.is_err() {
                break;
            }
        }
    });

    let mut buf = vec![0u8; 16384];
    loop {
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if out_tx
                    .send(TunnelFrame::TcpData {
                        stream_id: stream_id.clone(),
                        data_b64: B64.encode(&buf[..n]),
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    }

    write_task.abort();
    streams.write().await.remove(&stream_id);
    let _ = out_tx
        .send(TunnelFrame::TcpClose {
            stream_id,
            reason: None,
        })
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn viewer_cannot_get_admin_endpoints_via_tunnel() {
        let client = reqwest::Client::new();
        let headers = BTreeMap::new();
        for path in [
            "/api/v1/config",
            "/api/v1/remote/status",
            "/api/v1/integrations/mqtt-bridge",
            "/api/v1/settings",
            "/api/v1/sys/status",
            "/api/v1/diagnostics/modbus-scan",
            "/api/v1/metrics/../config",
        ] {
            let frame = proxy_local_http(
                &client,
                "http://127.0.0.1:9",
                Some("local-token"),
                "req-1",
                "GET",
                path,
                &headers,
                "",
                SiteRole::Viewer,
            )
            .await;
            match frame {
                TunnelFrame::HttpResponse { status, .. } => {
                    assert_eq!(status, 403, "Expected 403 for Viewer GET {path}");
                }
                other => panic!("Expected HttpResponse(403), got {other:?}"),
            }
        }
    }
}


#[allow(unused_imports)]
use super::*;

impl EdgeAuthManager {
    /// Immediately revokes a session token's `jti` in memory AND persists the revocation list
    /// to SQLite so logged-out/refreshed tokens stay revoked across Edge restarts.
    pub fn revoke_token(&self, storage: &Storage, token: &str) {
        if let Some(payload) = self.decode_and_verify_session(token) {
            let now_ts = Utc::now().timestamp();
            let snapshot = {
                let mut revoked = self.revoked_jtis.lock().unwrap();
                revoked.retain(|_, &mut exp| exp > now_ts);
                revoked.insert(payload.jti, payload.exp);
                revoked.clone()
            };
            if let Ok(json) = serde_json::to_string(&snapshot) {
                if let Err(e) = storage.save_kv(REVOKED_JTIS_KV_KEY, &json) {
                    tracing::error!("Failed persisting Edge token revocation: {e}");
                }
            }
        }
    }
    /// True when `ip` is in Tailscale's CGNAT range 100.64.0.0/10 —
    /// i.e. the peer arrived over the tailnet (WireGuard-authenticated
    /// by Tailscale), not the LAN or the public internet.
    pub fn is_tailnet_ip(ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(v4) => {
                let o = v4.octets();
                o[0] == 100 && (64..=127).contains(&o[1])
            }
            IpAddr::V6(_) => false,
        }
    }
    /// Whether tailnet-identity auth is configured at all.
    pub fn tailnet_identity_configured(&self) -> bool {
        self.tailnet_owner_login.is_some()
    }
    /// Verifies a tailnet peer is the configured owner: the peer IP must
    /// be in 100.64/10 AND `tailscale whois` must resolve it to
    /// `OPENSOLAR_TAILNET_OWNER_LOGIN`. Being on the tailnet alone is
    /// NOT enough — a shared tailnet's other members must not administer
    /// the device — so without a configured owner login this always
    /// returns false. Verdicts are cached 5 minutes per IP; the CLI call
    /// is blocking, callers run this via `spawn_blocking`.
    pub fn verify_tailnet_owner(&self, peer_ip: IpAddr) -> bool {
        let Some(owner) = self.tailnet_owner_login.as_deref() else {
            return false;
        };
        if !Self::is_tailnet_ip(peer_ip) {
            return false;
        }
        {
            let cache = self.tailnet_whois_cache.lock().unwrap();
            if let Some((at, verdict)) = cache.get(&peer_ip) {
                if at.elapsed() < WHOIS_CACHE_TTL {
                    return *verdict;
                }
            }
        }
        let verdict = tailscale_whois_login(peer_ip)
            .map(|login| login.eq_ignore_ascii_case(owner))
            .unwrap_or(false);
        let mut cache = self.tailnet_whois_cache.lock().unwrap();
        whois_cache_insert(&mut cache, peer_ip, verdict, Instant::now());
        verdict
    }
    pub fn client_ip(&self, peer: SocketAddr, headers: &HeaderMap) -> String {
        resolve_client_ip(peer, headers, &self.trusted_proxies)
    }
    pub fn is_request_authenticated(&self, headers: &HeaderMap) -> bool {
        if let Some(tok) = extract_token_from_headers(headers) {
            return self.verify_session_token(&tok);
        }
        false
    }
}

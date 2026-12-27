#[allow(unused_imports)]
use super::*;

impl EdgeAuthManager {
    pub fn load_or_init(data_dir: &Path, storage: &Storage) -> Result<Self> {
        let keys_dir = data_dir.join("keys");
        std::fs::create_dir_all(&keys_dir)
            .with_context(|| format!("Failed creating keys dir {}", keys_dir.display()))?;

        let env_token = std::env::var("OPENSOLAR_ADMIN_TOKEN")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let bootstrap_pinned_by_env = env_token.is_some();

        let token_file_path = keys_dir.join("admin.token");
        let mut bootstrap_token =
            load_or_create_secret_file(&token_file_path, env_token.as_deref(), "osp_admin_")?;

        let now_ts = Utc::now().timestamp();
        let bootstrap_created_at_ts = match storage
            .load_kv(BOOTSTRAP_CREATED_AT_KV_KEY)?
            .and_then(|s| s.trim().parse::<i64>().ok())
        {
            Some(ts) => ts,
            None => {
                storage.save_kv(BOOTSTRAP_CREATED_AT_KV_KEY, &now_ts.to_string())?;
                now_ts
            }
        };

        let session_secret_path = keys_dir.join("session.secret");
        let session_secret_hex = load_or_create_secret_file(&session_secret_path, None, "")?;
        let session_secret = session_secret_hex.into_bytes();

        let initial_epoch = storage
            .load_kv(TOKEN_EPOCH_KV_KEY)?
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(1);

        let mut persisted_revoked: HashMap<String, i64> = storage
            .load_kv(REVOKED_JTIS_KV_KEY)?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        persisted_revoked.retain(|_, &mut exp| exp > now_ts);

        let mut password_hash = storage.load_kv(ADMIN_HASH_KV_KEY)?;
        if password_hash.is_none() {
            if let Ok(env_pw) = std::env::var("OPENSOLAR_ADMIN_PASSWORD") {
                let trimmed = env_pw.trim();
                if trimmed.len() >= 8 {
                    let hash = hash_password(trimmed)?;
                    storage.save_kv(ADMIN_HASH_KV_KEY, &hash)?;
                    password_hash = Some(hash);
                    tracing::info!(
                        "Initialized Edge API admin password from OPENSOLAR_ADMIN_PASSWORD"
                    );
                } else if !trimmed.is_empty() {
                    tracing::warn!(
                        "Ignoring OPENSOLAR_ADMIN_PASSWORD because it is shorter than 8 characters"
                    );
                }
            }
        }

        let trusted_proxies = parse_trusted_proxies("OPENSOLAR_TRUSTED_PROXIES");

        // TOTP second factor: the secret lives ENCRYPTED in the SQLite KV
        // (Phase 4 #22). The wrapping key is derived from the on-device
        // Ed25519 identity key — the same `<data_dir>/keys/device.key`
        // main.rs already loaded — so no new key file is introduced.
        let identity = DeviceIdentity::load_or_generate(&keys_dir.join("device.key"))?;
        let totp_legacy_wrap_key = identity.derive_wrapping_key(TOTP_WRAP_LABEL);
        // CNSA 2.0: the TOTP wrapping key is now an independent random
        // 256-bit secret (`keys/wrap.key`, mode 0600), NOT derived from
        // the Ed25519 identity key. The identity public key is published
        // in the onboarding QR, and a quantum adversary could recover the
        // Ed25519 private key from it (Shor) — and with it any key derived
        // from it. An independent symmetric secret has no such exposure.
        // The file content is run through SHA-512 (truncated to 256 bits)
        // so any pre-existing file content still yields a full-entropy key.
        let wrap_secret = load_or_create_secret_file(&keys_dir.join("wrap.key"), None, "")?;
        let totp_wrap_key: [u8; 32] = {
            use sha2::Digest;
            let digest = Sha512::digest(wrap_secret.as_bytes());
            digest[..32].try_into().expect("SHA-512 output is 64 bytes")
        };
        // Preferred source: the encrypted KV entry.
        let stored_enc = storage
            .load_kv(TOTP_SECRET_ENC_KV_KEY)?
            .filter(|s| !s.trim().is_empty());
        let mut totp_secret = stored_enc.as_deref().and_then(|enc| {
            match decrypt_totp_secret(&totp_wrap_key, &totp_legacy_wrap_key, enc) {
                Ok(secret) => Some(secret),
                Err(e) => {
                    tracing::warn!("Stored encrypted TOTP secret failed to decrypt: {e}");
                    None
                }
            }
        });
        // CNSA migration: a v1 (XChaCha20-Poly1305, Ed25519-derived key)
        // envelope that decrypted fine is re-wrapped as v2 (AES-256-GCM,
        // independent wrap key) so the legacy key stops mattering.
        if let (Some(enc), Some(secret)) = (&stored_enc, &totp_secret) {
            if enc.starts_with("v1.") {
                match encrypt_totp_secret(&totp_wrap_key, secret)
                    .and_then(|v2| storage.save_kv(TOTP_SECRET_ENC_KV_KEY, &v2))
                {
                    Ok(()) => {
                        tracing::info!("Migrated TOTP secret envelope v1 -> v2 (AES-256-GCM)")
                    }
                    Err(e) => tracing::warn!(
                        "Failed migrating TOTP secret envelope to v2, keeping v1: {e}"
                    ),
                }
            }
        }
        // Legacy migration: a plaintext secret written by an older build is
        // re-wrapped into the encrypted entry and the plaintext entry is
        // cleared — never lose a working TOTP setup over the migration.
        // The plaintext is only cleared AFTER the encrypted value has been
        // persisted successfully; if encryption fails we keep using the
        // plaintext in memory for this run and retry next startup.
        let legacy_secret = storage
            .load_kv(TOTP_SECRET_KV_KEY)?
            .filter(|s| !s.trim().is_empty());
        if totp_secret.is_none() {
            if let Some(plain) = legacy_secret {
                match encrypt_totp_secret(&totp_wrap_key, &plain) {
                    Ok(enc) => match storage.save_kv(TOTP_SECRET_ENC_KV_KEY, &enc) {
                        Ok(()) => {
                            if let Err(e) = storage.save_kv(TOTP_SECRET_KV_KEY, "") {
                                tracing::warn!(
                                    "Migrated TOTP secret to encrypted storage but failed clearing the legacy plaintext entry: {e}"
                                );
                            } else {
                                tracing::info!(
                                    "Migrated legacy plaintext TOTP secret to encrypted storage"
                                );
                            }
                            totp_secret = Some(plain);
                        }
                        Err(e) => {
                            tracing::warn!(
                                "Failed persisting migrated encrypted TOTP secret, keeping plaintext in memory for this run: {e}"
                            );
                            totp_secret = Some(plain);
                        }
                    },
                    Err(e) => {
                        tracing::warn!(
                            "Failed encrypting legacy TOTP secret, keeping plaintext in memory for this run: {e}"
                        );
                        totp_secret = Some(plain);
                    }
                }
            }
        } else if legacy_secret.is_some() {
            // Encrypted value already wins; drop any stale plaintext copy.
            if let Err(e) = storage.save_kv(TOTP_SECRET_KV_KEY, "") {
                tracing::warn!("Failed clearing stale plaintext TOTP secret: {e}");
            }
        }
        let totp_enabled = storage
            .load_kv(TOTP_ENABLED_KV_KEY)?
            .map(|v| v.trim() == "1")
            .unwrap_or(false)
            && totp_secret.is_some();
        if totp_enabled {
            tracing::info!("Edge API TOTP second factor is enabled for the admin");
        }

        // Single-use recovery codes (Phase 4 #22): hashes only.
        let recovery_codes: Vec<RecoveryCodeRecord> = storage
            .load_kv(TOTP_RECOVERY_CODES_KV_KEY)?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();

        // GUI-only first-boot setup from the local network (default on).
        // OPENSOLAR_ALLOW_LAN_SETUP=0 disables it: setup then always needs
        // the bootstrap token.
        // Shared with the non-loopback bind guard in main.rs — the two
        // must never disagree on what counts as truthy (audit 1.4).
        let auth_disabled = auth_disabled_from_env();
        if auth_disabled {
            tracing::warn!(
                "Edge API authentication DISABLED via OPENSOLAR_DISABLE_AUTH — anyone who can reach this daemon has full access"
            );
        }

        let allow_lan_setup = std::env::var("OPENSOLAR_ALLOW_LAN_SETUP")
            .map(|v| {
                !matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "0" | "false" | "no" | "off"
                )
            })
            .unwrap_or(true);

        // Paired phones (Phase 1 #5): restore the hashed device tokens so
        // previously claimed phones keep working across restarts.
        let paired_devices: Vec<PairedDevice> = storage
            .load_kv(PAIRED_DEVICES_KV_KEY)?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();

        let owner_account = match (
            storage.load_kv(OWNER_EMAIL_KV_KEY)?,
            storage.load_kv(OWNER_GOOGLE_SUB_KV_KEY)?,
        ) {
            (Some(email), Some(google_sub))
                if !email.trim().is_empty() && !google_sub.trim().is_empty() =>
            {
                Some(OwnerAccount {
                    email: email.trim().to_ascii_lowercase(),
                    google_sub: google_sub.trim().to_string(),
                })
            }
            _ => None,
        };
        // Google sign-in config: GUI-saved (Settings → Security) wins;
        // OPENSOLAR_GOOGLE_* env vars are the fallback.
        let google_env = GoogleConfig::from_env();
        let google =
            GoogleConfig::load_stored(storage, &totp_wrap_key).or_else(|| google_env.clone());
        if let Some(cfg) = &google {
            tracing::info!(
                "Google sign-in configured via {} ({} redirect URI(s), owner account: {})",
                match cfg.source {
                    GoogleConfigSource::Stored => "Settings",
                    GoogleConfigSource::Env => "environment",
                },
                cfg.redirect_uris.len(),
                owner_account.is_some()
            );
        }

        // Unclaimed-device renewal (never brick setup): if no owner
        // exists yet and the bootstrap token is past its rotation
        // interval, rotate it now — fresh token on disk (panel /
        // filesystem is the recovery path), fresh timestamp. The
        // old copy stops working; setup itself never expires while
        // unclaimed (see `is_bootstrap_active_sync`).
        if !bootstrap_pinned_by_env
            && password_hash.is_none()
            && paired_devices.is_empty()
            && owner_account.is_none()
            && now_ts.saturating_sub(bootstrap_created_at_ts) > BOOTSTRAP_TOKEN_TTL_SECS
        {
            bootstrap_token = generate_secret("osp_admin_");
            write_secret_file_0600(&token_file_path, &bootstrap_token)?;
            storage.save_kv(BOOTSTRAP_CREATED_AT_KV_KEY, &now_ts.to_string())?;
            tracing::info!(
                "Rotated bootstrap admin token (device still unclaimed past 24h; setup window renewed)"
            );
        }

        tracing::info!(
            "Edge API authentication enforced (bootstrap token file: {}, password configured: {}, session TTL: {}s, persisted revocations: {}, trusted proxies: {}, LAN first-boot setup: {})",
            token_file_path.display(),
            password_hash.is_some(),
            SESSION_TTL_SECS,
            persisted_revoked.len(),
            trusted_proxies.len(),
            allow_lan_setup
        );

        Ok(Self {
            bootstrap_token,
            bootstrap_pinned_by_env,
            allow_lan_setup,
            auth_disabled,
            session_secret,
            token_file_path,
            password_hash: RwLock::new(password_hash),
            token_epoch: AtomicU64::new(initial_epoch),
            revoked_jtis: Mutex::new(persisted_revoked),
            trusted_proxies,
            rate_limiter: AuthRateLimiter::default(),
            totp_secret: RwLock::new(totp_secret),
            totp_enabled: RwLock::new(totp_enabled),
            totp_pending_secret: RwLock::new(None),
            last_totp_step: Mutex::new(None),
            totp_wrap_key,
            tailnet_owner_login: std::env::var("OPENSOLAR_TAILNET_OWNER_LOGIN")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            tailnet_whois_cache: Mutex::new(HashMap::new()),
            recovery_codes: RwLock::new(recovery_codes),
            paired_devices: Mutex::new(Arc::new(
                paired_devices
                    .into_iter()
                    .map(PairedDeviceEntry::new)
                    .collect(),
            )),
            paired_persist_lock: tokio::sync::Mutex::new(()),
            paired_persist_pending: AtomicBool::new(false),
            paired_last_persist_ts: AtomicI64::new(0),
            owner_account: RwLock::new(owner_account),
            google: RwLock::new(google),
            google_env,
            google_pending: Mutex::new(HashMap::new()),
        })
    }
}
impl EdgeAuthManager {
    #[cfg(test)]
    pub fn bootstrap_token(&self) -> &str {
        &self.bootstrap_token
    }
    /// Whether auth gating is disabled (`OPENSOLAR_DISABLE_AUTH=1`).
    pub fn auth_disabled(&self) -> bool {
        self.auth_disabled
    }
    pub fn token_file_path(&self) -> &Path {
        &self.token_file_path
    }
    /// Whether first-boot owner setup is still needed: no owner exists
    /// yet. An owner is a paired device (the passwordless happy path) OR
    /// an admin password (the optional fallback / legacy installs).
    /// Before the passwordless model this meant "no password", which
    /// made the UI demand a password even after a phone had claimed.
    pub async fn setup_required(&self) -> bool {
        !self.owner_exists().await
    }
    /// Whether the optional admin-password fallback is configured.
    pub async fn password_configured(&self) -> bool {
        self.password_hash.read().await.is_some()
    }
    /// Whether the caller is on the local network: loopback, RFC1918-private,
    /// or link-local — resolved the same way `local_setup_available` does
    /// (only trusts `X-Forwarded-For` when the direct peer is a configured
    /// trusted proxy; refuses outright when proxy headers arrive from an
    /// untrusted peer, since the real caller cannot be verified then).
    /// Used by the LAN-only claim handshake as well as first-boot setup.
    pub fn is_local_request(&self, peer: SocketAddr, headers: &HeaderMap) -> bool {
        // Fail closed behind an unconfigured reverse proxy (e.g. local Caddy/nginx on
        // 127.0.0.1 or Docker bridge 172.17.0.1): if forwarding headers are present from
        // a peer NOT listed in `OPENSOLAR_TRUSTED_PROXIES`, we cannot verify the real
        // caller is local, so refuse token-free setup rather than trusting `peer.ip()`.
        let has_proxy_header = headers.contains_key("x-forwarded-for")
            || headers.contains_key("x-real-ip")
            || headers.contains_key("forwarded");
        if has_proxy_header && !self.trusted_proxies.contains(&peer.ip()) {
            return false;
        }
        let client = self.client_ip(peer, headers);
        client
            .parse::<IpAddr>()
            .map(is_loopback_or_private_ip)
            .unwrap_or(false)
    }
    /// Resolved client IP for claim-source checks, with the same
    /// fail-closed proxy rule as `is_local_request`: forwarding
    /// headers from an untrusted peer mean the real caller cannot be
    /// verified, so `None`.
    pub fn claim_peer_ip(&self, peer: SocketAddr, headers: &HeaderMap) -> Option<IpAddr> {
        let has_proxy_header = headers.contains_key("x-forwarded-for")
            || headers.contains_key("x-real-ip")
            || headers.contains_key("forwarded");
        if has_proxy_header && !self.trusted_proxies.contains(&peer.ip()) {
            return None;
        }
        self.client_ip(peer, headers).parse::<IpAddr>().ok()
    }
    /// Whether a claim may come from this source. LAN/loopback always
    /// may (the claim code is the credential). Tailnet peers
    /// (100.64/10, WireGuard-authenticated by Tailscale) may claim
    /// while the device is UNCLAIMED — the owner pairing over their
    /// own tailnet is a first-class path, not a remote attacker; the
    /// single-use rotating claim code from the device screen is
    /// still required. When `OPENSOLAR_TAILNET_OWNER_LOGIN` is
    /// configured, `whois_owner` carries the `tailscale whois`
    /// verdict and only that login may claim from the tailnet (even
    /// unclaimed); a verified owner may also re-pair after claiming.
    /// `whois_owner: None` = no owner login configured.
    pub fn claim_source_allowed(
        local: bool,
        tailnet: bool,
        claimed: bool,
        whois_owner: Option<bool>,
    ) -> bool {
        if local {
            return true;
        }
        if !tailnet {
            return false;
        }
        match whois_owner {
            Some(verified) => verified,
            None => !claimed,
        }
    }
    /// True when an owner exists: an admin password is set, or at least one
    /// phone has been paired by the claim flow. Drives the first-run screen
    /// (`GET /api/v1/setup/state`).
    pub async fn owner_exists(&self) -> bool {
        if self.owner_account.read().await.is_some() {
            return true;
        }
        if self.password_configured().await {
            return true;
        }
        self.has_paired_devices().await
    }
    /// Whether Google sign-in is configured (client id/secret/redirects),
    /// via Settings or the env fallback. Drives the sign-in button.
    pub async fn google_configured(&self) -> bool {
        self.google.read().await.is_some()
    }
    /// The effective Google config, if any.
    pub async fn google_config(&self) -> Option<GoogleConfig> {
        self.google.read().await.clone()
    }
    /// Public view for Settings — never includes the client secret.
    pub async fn google_config_info(&self) -> GoogleConfigInfo {
        match self.google.read().await.as_ref() {
            Some(cfg) => cfg.info(self.google_env.is_some()),
            None => GoogleConfigInfo {
                configured: false,
                source: None,
                client_id: None,
                redirect_uris: Vec::new(),
                allowed_email: None,
                client_secret_configured: false,
                env_configured: self.google_env.is_some(),
            },
        }
    }
}
impl EdgeAuthManager {
    /// Save the GUI-entered Google config: secret encrypted at rest
    /// (AES-256-GCM, device wrap key), effective immediately, and taking
    /// precedence over the env fallback. A blank secret keeps the
    /// previously saved one (editing URIs must not require re-entering
    /// it — it is never sent back to the client to prefill). The env
    /// secret is never copied into storage: with only env config, a
    /// secret must be entered explicitly.
    pub async fn save_google_config(
        &self,
        storage: &Storage,
        client_id: &str,
        client_secret: Option<&str>,
        redirect_uris: &[String],
        allowed_email: Option<&str>,
    ) -> Result<GoogleConfigInfo> {
        let (client_id, redirect_uris, allowed_email) =
            validate_google_config_input(client_id, redirect_uris, allowed_email)?;
        let entered = client_secret.map(str::trim).filter(|s| !s.is_empty());
        if let Some(secret) = entered {
            if secret.len() > 512 || secret.chars().any(char::is_whitespace) {
                return Err(anyhow!("Google client secret looks malformed (no spaces)"));
            }
        }
        let mut guard = self.google.write().await;
        let client_secret = match entered {
            Some(secret) => secret.to_string(),
            None => match guard.as_ref() {
                Some(cfg) if cfg.source == GoogleConfigSource::Stored => cfg.client_secret.clone(),
                _ => {
                    return Err(anyhow!(
                        "Enter the Google client secret (it is stored encrypted on this device and never shown again)"
                    ))
                }
            },
        };
        let stored = StoredGoogleConfig {
            client_id: client_id.clone(),
            client_secret_enc: encrypt_secret_at_rest(&self.totp_wrap_key, &client_secret)?,
            redirect_uris: redirect_uris.clone(),
            allowed_email: allowed_email.clone(),
        };
        storage
            .save_kv_async(GOOGLE_CONFIG_KV_KEY, &serde_json::to_string(&stored)?)
            .await?;
        let cfg = GoogleConfig {
            client_id,
            client_secret,
            redirect_uris,
            allowed_email,
            source: GoogleConfigSource::Stored,
        };
        let info = cfg.info(self.google_env.is_some());
        *guard = Some(cfg);
        tracing::info!(
            "Google sign-in config saved from Settings ({} redirect URI(s))",
            info.redirect_uris.len()
        );
        Ok(info)
    }
    /// Clear the GUI-saved Google config; the env fallback (if any)
    /// becomes effective again.
    pub async fn clear_google_config(&self, storage: &Storage) -> Result<GoogleConfigInfo> {
        storage.save_kv_async(GOOGLE_CONFIG_KV_KEY, "").await?;
        let mut guard = self.google.write().await;
        *guard = self.google_env.clone();
        tracing::info!(
            "Saved Google sign-in config cleared (env fallback: {})",
            self.google_env.is_some()
        );
        Ok(match guard.as_ref() {
            Some(cfg) => cfg.info(self.google_env.is_some()),
            None => GoogleConfigInfo {
                configured: false,
                source: None,
                client_id: None,
                redirect_uris: Vec::new(),
                allowed_email: None,
                client_secret_configured: false,
                env_configured: self.google_env.is_some(),
            },
        })
    }
    /// The owner account, if the first Google sign-in has created it.
    pub async fn owner_account(&self) -> Option<OwnerAccount> {
        self.owner_account.read().await.clone()
    }
    /// Offline local sign-in: Gmail address + local fallback password
    /// (Argon2id hash set after first Google sign-in). The password is
    /// always verified so a wrong email is not an oracle.
    pub async fn verify_local_login(&self, email: &str, password: &str) -> bool {
        let password_ok = self.verify_admin_password(password).await;
        let Some(owner) = self.owner_account().await else {
            return false;
        };
        password_ok && owner.email.eq_ignore_ascii_case(email.trim())
    }
    /// Records the owner from a verified Google identity. First sign-in
    /// creates the account; later sign-ins must match the stored `sub`
    /// (and the optional env allowlist). Returns Ok(true) when this call
    /// created the account.
    pub async fn claim_or_verify_google_owner(
        &self,
        storage: &Storage,
        email: &str,
        google_sub: &str,
        first_claim_allowed: bool,
    ) -> Result<bool> {
        let email = email.trim().to_ascii_lowercase();
        if let Some(allowed) = self.google_config().await.and_then(|g| g.allowed_email) {
            if allowed != email {
                return Err(anyhow!("This Google account is not the configured owner"));
            }
        }
        let mut guard = self.owner_account.write().await;
        if let Some(owner) = guard.as_ref() {
            if owner.google_sub == google_sub && owner.email == email {
                return Ok(false);
            }
            return Err(anyhow!("A different Google account owns this device"));
        }
        if !first_claim_allowed {
            return Err(anyhow!(
                "First Google sign-in must come from the local network or tailnet (or set OPENSOLAR_GOOGLE_ALLOWED_EMAIL)"
            ));
        }
        storage
            .save_kv_batch_async(vec![
                (OWNER_EMAIL_KV_KEY.to_string(), email.clone()),
                (OWNER_GOOGLE_SUB_KV_KEY.to_string(), google_sub.to_string()),
            ])
            .await?;
        *guard = Some(OwnerAccount {
            email,
            google_sub: google_sub.to_string(),
        });
        Ok(true)
    }
}

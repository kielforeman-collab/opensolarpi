#[allow(unused_imports)]
use super::*;

impl EdgeAuthManager {
    /// Current paired-device snapshot. Cloning the `Arc` is the only
    /// lock taken on the verify path, and it is never held across I/O.
    pub(super) fn paired_snapshot(&self) -> Arc<Vec<PairedDeviceEntry>> {
        Arc::clone(&self.paired_devices.lock().unwrap())
    }
    pub(super) fn swap_paired_snapshot(&self, entries: Vec<PairedDeviceEntry>) {
        *self.paired_devices.lock().unwrap() = Arc::new(entries);
    }
    pub async fn has_paired_devices(&self) -> bool {
        !self.paired_snapshot().is_empty()
    }
    /// Public list of paired devices for Settings (no token hashes).
    pub async fn list_paired_devices(&self) -> Vec<PairedDeviceInfo> {
        self.paired_snapshot()
            .iter()
            .map(PairedDeviceEntry::info)
            .collect()
    }
    /// Mints a device-bound long-lived token for a freshly claimed phone.
    /// Returns `(device_info, raw_token)` — the raw token is shown to the
    /// caller exactly once; only its SHA-512 hash is persisted.
    pub async fn mint_paired_device(
        &self,
        storage: &Storage,
        name: &str,
        device_public_key: Option<String>,
    ) -> Result<(PairedDeviceInfo, String)> {
        let mut raw = [0u8; 32];
        rand::rng().fill_bytes(&mut raw);
        let token: String = format!(
            "{DEVICE_TOKEN_PREFIX_V1}{}",
            raw.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        let device = PairedDevice {
            id: Uuid::new_v4().to_string(),
            name: name.trim().chars().take(64).collect(),
            device_public_key: device_public_key
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            token_hash: hash_device_token(&token),
            credential_version: DEVICE_CREDENTIAL_VERSION,
            hash_alg: CNSA_HASH_ALG.to_string(),
            created_at: Utc::now().timestamp(),
            last_used_at: None,
        };
        let info = device.info();
        // Persist before swapping the snapshot in, serialized with every
        // other paired-device write: a failed save mints nothing.
        let _persist = self.paired_persist_lock.lock().await;
        let mut entries: Vec<PairedDeviceEntry> = self
            .paired_snapshot()
            .iter()
            .map(PairedDeviceEntry::clone_entry)
            .collect();
        entries.push(PairedDeviceEntry::new(device));
        let json = serde_json::to_string(
            &entries
                .iter()
                .map(PairedDeviceEntry::persisted)
                .collect::<Vec<_>>(),
        )?;
        storage.save_kv_async(PAIRED_DEVICES_KV_KEY, &json).await?;
        self.swap_paired_snapshot(entries);
        Ok((info, token))
    }
    /// Revokes a paired device by id. Returns true when one was removed.
    pub async fn revoke_paired_device(&self, storage: &Storage, id: &str) -> Result<bool> {
        let _persist = self.paired_persist_lock.lock().await;
        let snapshot = self.paired_snapshot();
        if !snapshot.iter().any(|d| d.record.id == id) {
            return Ok(false);
        }
        let entries: Vec<PairedDeviceEntry> = snapshot
            .iter()
            .filter(|d| d.record.id != id)
            .map(PairedDeviceEntry::clone_entry)
            .collect();
        let json = serde_json::to_string(
            &entries
                .iter()
                .map(PairedDeviceEntry::persisted)
                .collect::<Vec<_>>(),
        )?;
        storage.save_kv_async(PAIRED_DEVICES_KV_KEY, &json).await?;
        self.swap_paired_snapshot(entries);
        Ok(true)
    }
    /// Verifies a `osp_dev_…` device token against the stored hashes.
    /// Sync (used by the session verifier) and lock-free after cloning
    /// the snapshot `Arc`: a concurrent mint/revoke/last-seen write can
    /// never make a valid token fail verification (audit 1.2 — the old
    /// `try_read` fail-closed path 401'd parallel owner requests and
    /// fed them to the rate limiter as failures).
    pub fn verify_device_token(&self, token: &str) -> bool {
        let trimmed = token.trim();
        if !is_device_token(trimmed) || trimmed.len() < 16 {
            return false;
        }
        self.paired_snapshot()
            .iter()
            .any(|d| device_token_matches(&d.record, trimmed))
    }
}
impl EdgeAuthManager {
    /// Bookkeeping after a device token authenticated: stamp the atomic
    /// `last_seen_at` immediately and, debounced to hourly, persist it
    /// (plus any legacy Phase 1 → v1/SHA-512 credential upgrade, which
    /// needs the raw token in hand) from a background task via
    /// `spawn_blocking`. Never blocks or fails the request that already
    /// authenticated. Returns the persistence task handle when one was
    /// spawned (tests await it; the middleware drops it).
    pub fn note_device_token_use(
        self: &Arc<Self>,
        storage: Arc<Storage>,
        token: &str,
    ) -> Option<tokio::task::JoinHandle<()>> {
        let trimmed = token.trim();
        if !is_device_token(trimmed) {
            return None;
        }
        let snapshot = self.paired_snapshot();
        let entry = snapshot
            .iter()
            .find(|d| device_token_matches(&d.record, trimmed))?;
        let now = Utc::now().timestamp();
        entry.last_seen.store(now, Ordering::Relaxed);
        let device_id = entry.record.id.clone();
        let needs_upgrade = entry.record.hash_alg != CNSA_HASH_ALG;
        let last_persist = self.paired_last_persist_ts.load(Ordering::Relaxed);
        let due = if needs_upgrade {
            now - last_persist >= PAIRED_PERSIST_RETRY_SECS || last_persist == 0
        } else {
            now - last_persist >= PAIRED_PERSIST_INTERVAL_SECS
        };
        if !due
            || self
                .paired_persist_pending
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return None;
        }
        self.paired_last_persist_ts.store(now, Ordering::Relaxed);
        let auth = Arc::clone(self);
        let presented = trimmed.to_string();
        Some(tokio::spawn(async move {
            let _persist = auth.paired_persist_lock.lock().await;
            // Re-read under the persist lock: a mint/revoke that landed
            // first must be reflected, and a revoked device must not be
            // resurrected by this write.
            let snapshot = auth.paired_snapshot();
            if snapshot.iter().any(|d| d.record.id == device_id) {
                let mut upgraded = false;
                let entries: Vec<PairedDeviceEntry> = snapshot
                    .iter()
                    .map(|d| {
                        let mut entry = d.clone_entry();
                        if entry.record.id == device_id && entry.record.hash_alg != CNSA_HASH_ALG {
                            entry.record.token_hash = hash_device_token(&presented);
                            entry.record.credential_version = DEVICE_CREDENTIAL_VERSION;
                            entry.record.hash_alg = CNSA_HASH_ALG.to_string();
                            upgraded = true;
                        }
                        entry
                    })
                    .collect();
                let json = serde_json::to_string(
                    &entries
                        .iter()
                        .map(PairedDeviceEntry::persisted)
                        .collect::<Vec<_>>(),
                );
                let saved = match json {
                    Ok(json) => storage.save_kv_async(PAIRED_DEVICES_KV_KEY, &json).await,
                    Err(e) => Err(anyhow!("{e}")),
                };
                match saved {
                    Ok(()) => {
                        if upgraded {
                            tracing::info!(
                                "Upgraded paired device {device_id} credential to v1 ({CNSA_HASH_ALG})"
                            );
                            auth.swap_paired_snapshot(entries);
                        }
                    }
                    Err(e) => {
                        tracing::error!("Failed persisting paired-device update: {e}")
                    }
                }
            }
            auth.paired_persist_pending.store(false, Ordering::SeqCst);
        }))
    }
    /// Whether this request may complete first-boot setup with no token at
    /// all — the GUI-only path ("open the UI, set a password, done").
    ///
    /// All of these must hold:
    /// - no admin password exists yet (`setup_required`);
    /// - `OPENSOLAR_ALLOW_LAN_SETUP` is not disabled;
    /// - (no time limit while unclaimed: an unclaimed device must
    ///   never become unclaimable — the 24h bootstrap interval only
    ///   rotates the token on startup, it does not close setup);
    /// - the resolved client IP is loopback, RFC1918-private, or link-local.
    ///   The IP comes from `client_ip()`, which only trusts `X-Forwarded-For`
    ///   when the direct peer is a configured trusted proxy; otherwise the
    ///   direct peer address is used, so a remote client cannot spoof its
    ///   way in with a forged header.
    pub async fn local_setup_available(&self, peer: SocketAddr, headers: &HeaderMap) -> bool {
        if !self.allow_lan_setup {
            return false;
        }
        if !self.setup_required().await {
            return false;
        }
        self.is_local_request(peer, headers)
    }
    pub(super) fn is_bootstrap_active_sync(&self) -> bool {
        if self.bootstrap_pinned_by_env {
            return true;
        }
        // Once an owner exists — admin password configured OR a phone
        // paired — retire the on-disk bootstrap token.
        // Fail closed on lock contention: a contended lock (e.g.
        // held across a save during claim) must not make bootstrap
        // look active on an already-claimed device.
        let has_pw = self
            .password_hash
            .try_read()
            .map(|g| g.is_some())
            .unwrap_or(true);
        let has_paired = !self.paired_snapshot().is_empty();
        let has_owner = self
            .owner_account
            .try_read()
            .map(|g| g.is_some())
            .unwrap_or(true);
        if has_pw || has_paired || has_owner {
            return false;
        }
        // Unclaimed: never expires. Crossing the 24h rotation
        // interval mid-run must not brick setup; the token rotates
        // on the next startup instead (see load_or_init), and the
        // claim code/QR rotates every 10 minutes regardless.
        true
    }
}
impl EdgeAuthManager {
    pub fn matches_bootstrap_token(&self, candidate: &str) -> bool {
        if !self.is_bootstrap_active_sync() {
            return false;
        }
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            return false;
        }
        constant_time_eq(
            &self.session_secret,
            trimmed.as_bytes(),
            self.bootstrap_token.as_bytes(),
        )
    }
    /// Verifies strictly against the configured Argon2id admin password (never accepts
    /// the bootstrap token). Used to re-authenticate sensitive actions like TOTP disable
    /// and OTA signing-key rotation.
    pub async fn verify_admin_password(&self, candidate: &str) -> bool {
        // Clone the hash and drop the lock before the KDF (audit 2.1:
        // the read lock was held across 80-250 ms of Argon2 on a worker).
        let phc = self.password_hash.read().await.clone();
        match phc {
            Some(phc) => verify_password_async(candidate.to_string(), phc).await,
            None => false,
        }
    }
    pub async fn verify_password_or_bootstrap(&self, candidate: &str) -> bool {
        if self.matches_bootstrap_token(candidate) {
            return true;
        }
        let phc = self.password_hash.read().await.clone();
        if let Some(phc) = phc {
            return verify_password_async(candidate.to_string(), phc).await;
        }
        false
    }
    /// Sets or rotates the Argon2id admin password and increments `token_epoch` so all
    /// previously issued session tokens are immediately invalidated.
    pub async fn set_password(&self, storage: &Storage, new_password: &str) -> Result<()> {
        if new_password.len() < 8 {
            return Err(anyhow!("Password must be at least 8 characters long"));
        }
        let hash = hash_password_async(new_password.to_string()).await?;
        storage.save_kv_async(ADMIN_HASH_KV_KEY, &hash).await?;
        self.rotate_epoch(storage).await?;
        *self.password_hash.write().await = Some(hash);
        Ok(())
    }
    /// Increments the session-token epoch (persisted) so every previously
    /// issued session token stops verifying. Used on password change and on
    /// TOTP enable/disable, so a second-factor change also ends old sessions.
    pub(super) async fn rotate_epoch(&self, storage: &Storage) -> Result<()> {
        let next_epoch = self.token_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        storage
            .save_kv_async(TOKEN_EPOCH_KV_KEY, &next_epoch.to_string())
            .await?;
        Ok(())
    }
    // --- TOTP second factor (RFC 6238, 6 digits, 30s steps) ---

    pub async fn totp_enabled(&self) -> bool {
        *self.totp_enabled.read().await
    }
    /// Verifies a 6-digit code against the *active* TOTP secret, rejecting any
    /// replayed code from the same or an earlier 30-second step.
    /// Returns false when TOTP is not enabled.
    pub async fn verify_totp_code(&self, code: &str) -> bool {
        if !self.totp_enabled().await {
            return false;
        }
        let Some(secret) = self.totp_secret.read().await.clone() else {
            return false;
        };
        let Some(matched_step) = verify_totp_step(&secret, code) else {
            return false;
        };
        let mut last = self.last_totp_step.lock().unwrap();
        if let Some(prev) = *last {
            if matched_step <= prev {
                return false;
            }
        }
        *last = Some(matched_step);
        true
    }
    /// Starts enrolment: generates a fresh secret, keeps it as the pending
    /// (in-memory only) secret, and returns `(secret, otpauth_uri, qr_svg)`.
    /// Refuses if TOTP is already enabled so a hijacked session cannot silently
    /// replace the owner's active 2FA secret without knowing the admin password.
    pub async fn start_totp_enrolment(&self) -> Result<(String, String, String)> {
        if self.totp_enabled().await {
            return Err(anyhow!(
                "TOTP 2FA is already enabled — disable it with your admin password before re-enrolling"
            ));
        }
        let secret = generate_totp_secret();
        let uri = totp_otpauth_uri(&secret);
        let qr_svg = render_totp_qr_svg(&uri)?;
        *self.totp_pending_secret.write().await = Some(secret.clone());
        Ok((secret, uri, qr_svg))
    }
}
impl EdgeAuthManager {
    /// Verifies a code against the pending enrolment secret. On success the
    /// secret is persisted (encrypted — see [`encrypt_totp_secret`]), TOTP
    /// is enabled, the pending secret is cleared, the matched step is
    /// recorded to block replay, a fresh set of single-use recovery codes
    /// is generated, and sessions are rotated.
    ///
    /// Returns `Ok(Some(codes))` with the raw recovery codes (shown to the
    /// admin exactly once) on success, `Ok(None)` when the code is wrong,
    /// and `Err` when no enrolment is in progress or TOTP is already on.
    pub async fn confirm_totp_enrolment(
        &self,
        storage: &Storage,
        code: &str,
    ) -> Result<Option<Vec<String>>> {
        if self.totp_enabled().await {
            return Err(anyhow!(
                "TOTP 2FA is already enabled — disable it with your admin password before re-enrolling"
            ));
        }
        let Some(secret) = self.totp_pending_secret.read().await.clone() else {
            return Err(anyhow!(
                "No TOTP enrolment in progress — call /api/v1/auth/totp/setup first"
            ));
        };
        let Some(matched_step) = verify_totp_step(&secret, code) else {
            return Ok(None);
        };
        let enc = encrypt_totp_secret(&self.totp_wrap_key, &secret)?;
        storage
            .save_kv_batch_async(vec![
                (TOTP_SECRET_ENC_KV_KEY.to_string(), enc),
                (TOTP_SECRET_KV_KEY.to_string(), String::new()),
                (TOTP_ENABLED_KV_KEY.to_string(), "1".to_string()),
            ])
            .await?;
        *self.totp_secret.write().await = Some(secret);
        *self.totp_enabled.write().await = true;
        *self.totp_pending_secret.write().await = None;
        *self.last_totp_step.lock().unwrap() = Some(matched_step);
        let codes = self.generate_recovery_codes(storage).await?;
        self.rotate_epoch(storage).await?;
        Ok(Some(codes))
    }
    /// Disables TOTP. Requires the current admin password (an authenticated
    /// session alone is not enough to drop the second factor, and the
    /// bootstrap token does not count here either) and rotates sessions
    /// afterwards. The encrypted secret, any legacy plaintext copy, and
    /// all recovery codes are wiped.
    pub async fn disable_totp(&self, storage: &Storage, password: &str) -> Result<()> {
        if !self.verify_admin_password(password).await {
            return Err(anyhow!("Invalid admin password"));
        }
        storage
            .save_kv_batch_async(vec![
                (TOTP_SECRET_ENC_KV_KEY.to_string(), String::new()),
                (TOTP_SECRET_KV_KEY.to_string(), String::new()),
                (TOTP_ENABLED_KV_KEY.to_string(), "0".to_string()),
                (TOTP_RECOVERY_CODES_KV_KEY.to_string(), "[]".to_string()),
            ])
            .await?;
        *self.totp_secret.write().await = None;
        *self.totp_enabled.write().await = false;
        *self.totp_pending_secret.write().await = None;
        *self.last_totp_step.lock().unwrap() = None;
        *self.recovery_codes.write().await = Vec::new();
        self.rotate_epoch(storage).await?;
        Ok(())
    }
    // --- TOTP recovery codes (Phase 4 #22, single-use) ---

    /// Generates a fresh set of [`RECOVERY_CODE_COUNT`] single-use recovery
    /// codes, replacing any previous set (used or not), and returns the raw
    /// codes — the caller must show them to the admin exactly once, as only
    /// their hashes are persisted. Called when TOTP is enabled and on
    /// explicit regenerate (password-gated at the HTTP layer).
    pub async fn generate_recovery_codes(&self, storage: &Storage) -> Result<Vec<String>> {
        let (raw_codes, records) = generate_recovery_code_set();
        {
            // Persist before publishing: on save failure the old
            // set stays live in RAM and on disk, and the caller
            // never sees raw codes that were not stored.
            let mut guard = self.recovery_codes.write().await;
            let json = serde_json::to_string(&records)?;
            storage
                .save_kv_async(TOTP_RECOVERY_CODES_KV_KEY, &json)
                .await?;
            *guard = records;
        }
        Ok(raw_codes)
    }
    /// Public list of recovery codes for Settings: id, suffix, and whether
    /// each has been used — never a hash or a raw code.
    pub async fn list_recovery_codes(&self) -> Vec<RecoveryCodeInfo> {
        self.recovery_codes
            .read()
            .await
            .iter()
            .map(RecoveryCodeRecord::info)
            .collect()
    }
    /// How many recovery codes are still unused.
    pub async fn recovery_codes_remaining(&self) -> usize {
        self.recovery_codes
            .read()
            .await
            .iter()
            .filter(|c| c.used_at.is_none())
            .count()
    }
}
impl EdgeAuthManager {
    /// Tries a recovery code as the second factor. On a match against an
    /// unused code the code is immediately marked used (persisted) and this
    /// returns true; the same code can never satisfy 2FA twice. Returns
    /// false for anything that is not an unused recovery code — including
    /// when TOTP is not enabled, so a code cannot be burned probing a
    /// disabled second factor.
    pub async fn try_recovery_code(&self, storage: &Storage, code: &str) -> bool {
        if !self.totp_enabled().await {
            return false;
        }
        let Some(normalized) = normalize_recovery_code(code) else {
            return false;
        };
        let hash512 = hash_recovery_code(&normalized);
        let hash256 = hash_legacy_sha256(&normalized);
        let mut guard = self.recovery_codes.write().await;
        let Some(idx) = guard.iter().position(|r| {
            r.used_at.is_none()
                && constant_time_str_eq(
                    &r.hash,
                    if r.hash_alg == CNSA_HASH_ALG {
                        &hash512
                    } else {
                        &hash256
                    },
                )
        }) else {
            return false;
        };
        // Persist the consumption before publishing it (the write
        // guard is held throughout, so the code cannot be spent
        // twice in the window). On persist failure deny this
        // attempt and leave the code unspent in RAM and on disk —
        // the user can retry — rather than letting RAM and disk
        // disagree about whether it was consumed.
        let mut candidate = guard.clone();
        candidate[idx].used_at = Some(Utc::now().timestamp());
        let persisted = match serde_json::to_string(&candidate) {
            Ok(json) => {
                storage
                    .save_kv_async(TOTP_RECOVERY_CODES_KV_KEY, &json)
                    .await
            }
            Err(e) => Err(anyhow!("{e}")),
        };
        if let Err(e) = persisted {
            tracing::error!("Failed persisting consumed TOTP recovery code: {e}");
            return false;
        }
        *guard = candidate;
        true
    }
    /// Revokes one recovery code by id. Returns true when one was removed.
    pub async fn revoke_recovery_code(&self, storage: &Storage, id: &str) -> Result<bool> {
        let mut guard = self.recovery_codes.write().await;
        let candidate: Vec<_> = guard.iter().filter(|c| c.id != id).cloned().collect();
        if candidate.len() == guard.len() {
            return Ok(false);
        }
        // Persist before publishing (see generate_recovery_codes).
        let json = serde_json::to_string(&candidate)?;
        storage
            .save_kv_async(TOTP_RECOVERY_CODES_KV_KEY, &json)
            .await?;
        *guard = candidate;
        Ok(true)
    }
    /// Revokes every recovery code. TOTP itself keeps working — the admin
    /// simply has no recovery path until a fresh set is generated.
    pub async fn revoke_all_recovery_codes(&self, storage: &Storage) -> Result<()> {
        let mut guard = self.recovery_codes.write().await;
        storage
            .save_kv_async(TOTP_RECOVERY_CODES_KV_KEY, "[]")
            .await?;
        *guard = Vec::new();
        Ok(())
    }
    pub fn issue_session_token(&self) -> Result<(String, String)> {
        let now = Utc::now();
        let exp = now + ChronoDuration::seconds(SESSION_TTL_SECS);
        let payload = SessionPayload {
            sub: "admin".into(),
            jti: Uuid::new_v4().to_string(),
            epoch: self.token_epoch.load(Ordering::SeqCst),
            iat: now.timestamp(),
            exp: exp.timestamp(),
        };
        let payload_b64 = B64URL.encode(serde_json::to_vec(&payload)?);
        // osp2 = HMAC-SHA-512 (CNSA 2.0 hashing). osp1 (HMAC-SHA-256)
        // tokens still verify until their 1h TTL runs out.
        let mut mac =
            HmacSha512::new_from_slice(&self.session_secret).map_err(|e| anyhow!("{e}"))?;
        mac.update(b"osp2.");
        mac.update(payload_b64.as_bytes());
        let sig_b64 = B64URL.encode(mac.finalize().into_bytes());
        Ok((format!("osp2.{payload_b64}.{sig_b64}"), exp.to_rfc3339()))
    }
    pub(super) fn decode_and_verify_session(&self, token: &str) -> Option<SessionPayload> {
        let trimmed = token.trim();
        let mut parts = trimmed.split('.');
        let ver = parts.next()?;
        let payload_b64 = parts.next()?;
        let sig_b64 = parts.next()?;
        if (ver != "osp2" && ver != "osp1") || parts.next().is_some() {
            return None;
        }
        let sig_bytes = B64URL.decode(sig_b64).ok()?;
        let verified = if ver == "osp2" {
            let mut mac = HmacSha512::new_from_slice(&self.session_secret).ok()?;
            mac.update(b"osp2.");
            mac.update(payload_b64.as_bytes());
            mac.verify_slice(&sig_bytes).is_ok()
        } else {
            // Legacy osp1 (HMAC-SHA-256): verify-only, never issued.
            let mut mac = HmacSha256::new_from_slice(&self.session_secret).ok()?;
            mac.update(b"osp1.");
            mac.update(payload_b64.as_bytes());
            mac.verify_slice(&sig_bytes).is_ok()
        };
        if !verified {
            return None;
        }
        let payload_bytes = B64URL.decode(payload_b64).ok()?;
        let payload: SessionPayload = serde_json::from_slice(&payload_bytes).ok()?;
        let now_ts = Utc::now().timestamp();
        if payload.sub != "admin" || payload.exp <= now_ts {
            return None;
        }
        if payload.epoch != self.token_epoch.load(Ordering::SeqCst) {
            return None;
        }
        let revoked = self.revoked_jtis.lock().unwrap();
        if revoked.contains_key(&payload.jti) {
            return None;
        }
        Some(payload)
    }
    pub fn verify_session_token(&self, token: &str) -> bool {
        let trimmed = token.trim();
        if self.matches_bootstrap_token(trimmed) || self.verify_device_token(trimmed) {
            return true;
        }
        self.decode_and_verify_session(trimmed).is_some()
    }
}

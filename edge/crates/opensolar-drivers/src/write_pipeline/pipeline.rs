#[allow(unused_imports)]
use super::*;

impl WritePipeline {
    pub fn new(arbitrator: BusArbitrator) -> Self {
        Self {
            arbitrator,
            guard: Arc::new(Mutex::new(EepromGuardState::default())),
            device_write_locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub(super) async fn lock_device_writes(
        &self,
        device_id: &str,
    ) -> tokio::sync::OwnedMutexGuard<()> {
        let mutex = {
            let mut map = self.device_write_locks.lock().unwrap();
            // Audit 1.9: drop idle locks (only the map holds them)
            // once the map grows past the cap.
            if map.len() > MAX_DEVICE_WRITE_LOCKS {
                map.retain(|id, m| id == device_id || Arc::strong_count(m) > 1);
            }
            map.entry(device_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        mutex.lock_owned().await
    }

    pub fn arbitrator(&self) -> &BusArbitrator {
        &self.arbitrator
    }

    /// Seed today's daily write counts from persisted SQLite audit history on startup.
    pub fn seed_daily_write_counts(&self, counts: Vec<(String, String, u32)>) {
        let today = Utc::now().format("%Y-%m-%d").to_string();
        let mut g = self.guard.lock().unwrap();
        g.prune(&today);
        for (dev_id, key, cnt) in counts {
            *g.daily_setting_writes
                .entry((today.clone(), dev_id.clone(), key))
                .or_insert(0) += cnt;
            *g.daily_device_writes
                .entry((today.clone(), dev_id))
                .or_insert(0) += cnt;
        }
    }

    /// Read live holding register values and EEPROM guard metadata for every writable setting on a device.
    /// `map_verified_by_scan` is true when the daemon holds a live-scan
    /// verification for this exact device (Phase 3 #19) — it lifts the
    /// unverified-map gate exactly like a bench-verified profile.
    pub async fn read_device_settings(
        &self,
        dev: &DeviceConfig,
        profile: &DeviceProfile,
        cfg: &AppConfig,
        map_verified_by_scan: bool,
    ) -> Vec<DeviceSettingState> {
        let today = Utc::now().format("%Y-%m-%d").to_string();
        let mut out = Vec::with_capacity(profile.settings.len());
        let writable = !cfg.read_only_mode
            && dev.allow_writes
            && (profile.register_map_verified
                || map_verified_by_scan
                || cfg.control.allow_unverified_register_writes);

        // Audit 2.4: coalesce settings reads across the declared
        // settings_blocks (trimmed to the settings span) instead of
        // one transaction per setting — EG4 goes 55 -> 6, RX-12K
        // 12 -> 1. Bus lock is per transaction so polling interleaves.
        let values = self.read_setting_values(dev, profile).await;
        for (s, current_value) in profile.settings.iter().zip(values) {
            let current_label = current_value.and_then(|v| {
                let raw_key = (v / s.scale).round() as i64;
                if (0..=u16::MAX as i64).contains(&raw_key) {
                    s.enum_values.get(&(raw_key as u16)).cloned()
                } else {
                    None
                }
            });

            let (cooldown_remaining_s, writes_today) = {
                let g = self.guard.lock().unwrap();
                let rem = g
                    .last_write
                    .get(&(dev.id.clone(), s.key.clone()))
                    .map(|inst| {
                        let elapsed = inst.elapsed().as_secs();
                        s.eeprom_cooldown_s.saturating_sub(elapsed)
                    })
                    .unwrap_or(0);
                let cnt = g
                    .daily_setting_writes
                    .get(&(today.clone(), dev.id.clone(), s.key.clone()))
                    .copied()
                    .unwrap_or(0);
                (rem, cnt)
            };

            out.push(DeviceSettingState {
                device_id: dev.id.clone(),
                device_name: dev.name.clone(),
                profile_id: profile.id.clone(),
                key: s.key.clone(),
                label: s.label.clone(),
                category: s.category.clone(),
                unit: s.unit.clone(),
                description: s.description.clone(),
                address: s.address,
                current_value,
                current_label,
                min: s.min,
                max: s.max,
                scale: s.scale,
                enum_values: s.enum_values.clone(),
                eeprom_cooldown_s: s.eeprom_cooldown_s,
                cooldown_remaining_s,
                writes_today,
                daily_write_limit: s.daily_write_limit,
                writable,
            });
        }

        out
    }

    /// Current value per setting, coalesced by covering block.
    /// A span read that returns a Modbus exception (a hole register
    /// inside the span) falls back to individual reads so one bad
    /// address cannot blank the whole group; a transport failure
    /// does not fall back (that would multiply timeouts — the HAL
    /// circuit breaker bounds those instead).
    pub(super) async fn read_setting_values(
        &self,
        dev: &DeviceConfig,
        profile: &DeviceProfile,
    ) -> Vec<Option<f64>> {
        let mut values: Vec<Option<f64>> = vec![None; profile.settings.len()];
        for (start, count, idxs) in settings_read_groups(profile) {
            let read = {
                let _bus_guard = self.arbitrator.lock_bus(&dev.transport).await;
                read_registers(
                    &dev.transport,
                    RegisterSpace::Holding,
                    start,
                    count,
                    profile.transport_defaults.timeout_ms,
                    profile.transport_defaults.inter_frame_delay_ms.min(20),
                )
                .await
            };
            match read {
                Ok((regs, _)) => {
                    for &i in &idxs {
                        let s = &profile.settings[i];
                        let off = (s.address - start) as usize;
                        let width = register_width(s.data_type) as usize;
                        if off + width <= regs.len() {
                            values[i] = decode_setting_value(s, &regs[off..off + width]);
                        }
                    }
                }
                Err(e) if idxs.len() > 1 && is_modbus_exception(&e) => {
                    for &i in &idxs {
                        let s = &profile.settings[i];
                        let _bus_guard = self.arbitrator.lock_bus(&dev.transport).await;
                        if let Ok((regs, _)) = read_registers(
                            &dev.transport,
                            RegisterSpace::Holding,
                            s.address,
                            register_width(s.data_type),
                            profile.transport_defaults.timeout_ms,
                            profile.transport_defaults.inter_frame_delay_ms.min(20),
                        )
                        .await
                        {
                            values[i] = decode_setting_value(s, &regs);
                        }
                    }
                }
                Err(_) => {}
            }
        }
        values
    }

    /// Execute a full safety-gated, EEPROM-protected, read-verified setting write.
    /// `map_verified_by_scan` is true when the daemon holds a live-scan
    /// verification for this exact device (Phase 3 #19) — it lifts the
    /// unverified-map gate exactly like a bench-verified profile. It does
    /// NOT lift the other gates: `read_only_mode`, per-device
    /// `allow_writes`, and the per-interface policy still apply.
    pub async fn execute_write(
        &self,
        req: &WriteRequest,
        cfg: &AppConfig,
        dev: &DeviceConfig,
        profile: &DeviceProfile,
        map_verified_by_scan: bool,
    ) -> WriteResult {
        let t0 = Instant::now();
        let effective_dry_run = req.dry_run || cfg.control.global_dry_run;

        let make_result = |addr: u16,
                           prev: Option<f64>,
                           verified: Option<f64>,
                           status: WriteStatus,
                           message: String| WriteResult {
            id: Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            device_id: req.device_id.clone(),
            setting_key: req.setting_key.clone(),
            address: addr,
            previous_value: prev,
            requested_value: req.value,
            verified_value: verified,
            status,
            message,
            source: req.source,
            latency_ms: t0.elapsed().as_millis() as u64,
        };

        // 1. Lookup setting binding in YAML profile
        let Some(setting) = profile.settings.iter().find(|s| s.key == req.setting_key) else {
            return make_result(
                0,
                None,
                None,
                WriteStatus::Rejected,
                format!(
                    "Unknown writable setting '{}' on profile '{}'",
                    req.setting_key, profile.id
                ),
            );
        };

        // 2. Safety & opt-in interface gating (dry-run is allowed to validate & diff safely)
        if !effective_dry_run {
            if cfg.read_only_mode {
                return make_result(
                    setting.address,
                    None,
                    None,
                    WriteStatus::Rejected,
                    "Read-only safety mode is active. Opt in to bidirectional control in Power & Control settings first.".into(),
                );
            }
            if !dev.allow_writes {
                return make_result(
                    setting.address,
                    None,
                    None,
                    WriteStatus::Rejected,
                    format!("Writes are disabled for device '{}'", dev.name),
                );
            }
            if !profile.register_map_verified
                && !map_verified_by_scan
                && !cfg.control.allow_unverified_register_writes
            {
                return make_result(
                    setting.address,
                    None,
                    None,
                    WriteStatus::Rejected,
                    format!(
                        "Profile '{}' register map is unverified (`register_map_verified: false`) and no live-scan verification exists for device '{}'. Verify registers with the wizard live scan (POST /api/v1/detection/scan, then confirm) or explicitly enable `control.allow_unverified_register_writes` before writing.",
                        profile.id, dev.id
                    ),
                );
            }
            let interface_allowed = match req.source {
                WriteSource::Ui => cfg.control.allow_ui_writes,
                WriteSource::Rest | WriteSource::WebSocket | WriteSource::Cli => {
                    cfg.control.allow_rest_writes
                }
                WriteSource::Automation => cfg.control.allow_automation_writes,
                WriteSource::Mqtt => cfg.mqtt.allow_setting_writes,
            };
            if !interface_allowed {
                return make_result(
                    setting.address,
                    None,
                    None,
                    WriteStatus::Rejected,
                    format!(
                        "Writes from '{}' interface are disabled by policy",
                        req.source.as_str()
                    ),
                );
            }
        }

        // 3. Validate bounds & enum membership against YAML profile
        if !req.value.is_finite() {
            return make_result(
                setting.address,
                None,
                None,
                WriteStatus::Rejected,
                "Requested value must be finite".into(),
            );
        }
        if let Some(min) = setting.min {
            if req.value < min - 1e-9 {
                return make_result(
                    setting.address,
                    None,
                    None,
                    WriteStatus::Rejected,
                    format!("Requested value {} is below minimum {}", req.value, min),
                );
            }
        }
        if let Some(max) = setting.max {
            if req.value > max + 1e-9 {
                return make_result(
                    setting.address,
                    None,
                    None,
                    WriteStatus::Rejected,
                    format!("Requested value {} exceeds maximum {}", req.value, max),
                );
            }
        }
        let encoded_regs = match encode_setting_value(setting, req.value) {
            Ok(r) => r,
            Err(msg) => {
                return make_result(setting.address, None, None, WriteStatus::Rejected, msg);
            }
        };
        if !setting.enum_values.is_empty() && !setting.enum_values.contains_key(&encoded_regs[0]) {
            return make_result(
                setting.address,
                None,
                None,
                WriteStatus::Rejected,
                format!(
                    "Raw value {} is not an allowed enum option for '{}'",
                    encoded_regs[0], setting.key
                ),
            );
        }

        // 4. Serialize concurrent writes to the same device across pre-read -> EEPROM guard ->
        //    write -> settle -> read-back verify, while still locking the physical bus only per
        //    Modbus transaction so telemetry polling can interleave during `verify_delay_ms`.
        let _device_write_guard = self.lock_device_writes(&dev.id).await;

        // 4-5. Read current value for write-only-on-change diffing (bus lock held for this transaction only)
        let reg_count = register_width(setting.data_type);
        let current_regs = {
            let _bus_guard = self.arbitrator.lock_bus(&dev.transport).await;
            match read_registers(
                &dev.transport,
                RegisterSpace::Holding,
                setting.address,
                reg_count,
                profile.transport_defaults.timeout_ms,
                profile.transport_defaults.inter_frame_delay_ms,
            )
            .await
            {
                Ok((regs, _)) => regs,
                Err(e) => {
                    return make_result(
                        setting.address,
                        None,
                        None,
                        WriteStatus::TransportError,
                        format!("Pre-write read failed: {e}"),
                    );
                }
            }
        };
        let previous_value = decode_setting_value(setting, &current_regs);

        if current_regs == encoded_regs {
            return make_result(
                setting.address,
                previous_value,
                previous_value,
                WriteStatus::Unchanged,
                "Inverter register already matches requested value (EEPROM write skipped)".into(),
            );
        }

        // 6. Dry-run exit before any EEPROM write
        if effective_dry_run {
            let why = if cfg.control.global_dry_run && !req.dry_run {
                "Global dry-run simulation mode active"
            } else {
                "Dry-run preview"
            };
            return make_result(
                setting.address,
                previous_value,
                None,
                WriteStatus::DryRun,
                format!(
                    "{why}: would write {:?} to holding register {} (0x{:04X})",
                    encoded_regs, setting.address, setting.address
                ),
            );
        }

        // 7. EEPROM Wear Guard: per-register cooldown & daily write caps
        let today = Utc::now().format("%Y-%m-%d").to_string();
        {
            let g = self.guard.lock().unwrap();
            if let Some(last) = g.last_write.get(&(dev.id.clone(), setting.key.clone())) {
                let elapsed = last.elapsed().as_secs();
                if elapsed < setting.eeprom_cooldown_s {
                    let rem = setting.eeprom_cooldown_s - elapsed;
                    return make_result(
                        setting.address,
                        previous_value,
                        None,
                        WriteStatus::CooldownBlocked,
                        format!(
                            "EEPROM cooldown active for '{}': wait {}s before writing again",
                            setting.key, rem
                        ),
                    );
                }
            }
            let setting_today = g
                .daily_setting_writes
                .get(&(today.clone(), dev.id.clone(), setting.key.clone()))
                .copied()
                .unwrap_or(0);
            if setting_today >= setting.daily_write_limit {
                return make_result(
                    setting.address,
                    previous_value,
                    None,
                    WriteStatus::DailyCapBlocked,
                    format!(
                        "Daily EEPROM write cap reached for '{}' ({}/{})",
                        setting.key, setting_today, setting.daily_write_limit
                    ),
                );
            }
            let dev_today = g
                .daily_device_writes
                .get(&(today.clone(), dev.id.clone()))
                .copied()
                .unwrap_or(0);
            if dev_today >= cfg.control.default_daily_write_cap {
                return make_result(
                    setting.address,
                    previous_value,
                    None,
                    WriteStatus::DailyCapBlocked,
                    format!(
                        "Daily device EEPROM write cap reached for '{}' ({}/{})",
                        dev.id, dev_today, cfg.control.default_daily_write_cap
                    ),
                );
            }
        }

        // 8. Execute Modbus holding register write (lock held for write transaction only)
        {
            let _bus_guard = self.arbitrator.lock_bus(&dev.transport).await;
            if let Err(e) = write_holding_registers(
                &dev.transport,
                setting.address,
                &encoded_regs,
                profile.transport_defaults.timeout_ms,
                profile.transport_defaults.inter_frame_delay_ms,
            )
            .await
            {
                return make_result(
                    setting.address,
                    previous_value,
                    None,
                    WriteStatus::TransportError,
                    format!("Modbus write failed: {e}"),
                );
            }
        }

        // Record EEPROM write immediately after transmission
        {
            let mut g = self.guard.lock().unwrap();
            g.prune(&today);
            g.last_write
                .insert((dev.id.clone(), setting.key.clone()), Instant::now());
            *g.daily_setting_writes
                .entry((today.clone(), dev.id.clone(), setting.key.clone()))
                .or_insert(0) += 1;
            *g.daily_device_writes
                .entry((today, dev.id.clone()))
                .or_insert(0) += 1;
        }

        // 9. Settle delay (bus unlocked so polling can run) & verified read-back
        if setting.verify_delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(setting.verify_delay_ms)).await;
        }

        let verified_regs = {
            let _bus_guard = self.arbitrator.lock_bus(&dev.transport).await;
            match read_registers(
                &dev.transport,
                RegisterSpace::Holding,
                setting.address,
                reg_count,
                profile.transport_defaults.timeout_ms,
                profile.transport_defaults.inter_frame_delay_ms,
            )
            .await
            {
                Ok((regs, _)) => regs,
                Err(e) => {
                    return make_result(
                        setting.address,
                        previous_value,
                        None,
                        WriteStatus::TransportError,
                        format!("Write transmitted, but verification read-back failed: {e}"),
                    );
                }
            }
        };

        let verified_value = decode_setting_value(setting, &verified_regs);
        if verified_regs == encoded_regs {
            make_result(
                setting.address,
                previous_value,
                verified_value,
                WriteStatus::Applied,
                format!(
                    "Verified register {} (0x{:04X}) updated to {}",
                    setting.address,
                    setting.address,
                    verified_value.unwrap_or(req.value)
                ),
            )
        } else {
            make_result(
                setting.address,
                previous_value,
                verified_value,
                WriteStatus::Mismatch,
                format!(
                    "Read-back mismatch on register {}: wrote {:?}, read {:?}",
                    setting.address, encoded_regs, verified_regs
                ),
            )
        }
    }
}

use chrono::Utc;
use opensolar_core::{
    AppConfig, DataType, DeviceConfig, DeviceProfile, DeviceSettingState, RegisterSpace,
    SettingBinding, WriteRequest, WriteResult, WriteSource, WriteStatus,
};
use opensolar_hal::{is_modbus_exception, read_registers, write_holding_registers, BusArbitrator};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Audit 1.9 caps for EEPROM-guard maps: daily counters keep only
/// today; last-write keeps 30 days and at most this many entries.
pub const MAX_EEPROM_GUARD_ENTRIES: usize = 4096;
pub const MAX_DEVICE_WRITE_LOCKS: usize = 256;

#[derive(Default)]
struct EepromGuardState {
    /// (device_id, setting_key) -> last actual hardware write Instant
    last_write: HashMap<(String, String), Instant>,
    /// (date_yyyy_mm_dd, device_id, setting_key) -> writes executed today
    daily_setting_writes: HashMap<(String, String, String), u32>,
    /// (date_yyyy_mm_dd, device_id) -> total writes executed today across device
    daily_device_writes: HashMap<(String, String), u32>,
}

/// Phase 2 Verified Settings Write Pipeline:
/// 1. Opt-in safety gate (global read_only_mode + per-device + per-interface checks)
/// 2. Profile bounds & enum validation
/// 3. Exclusive quiet-line BusArbitrator lock (shared with poller)
/// 4. Read-before-write diffing (skips EEPROM write when register already matches)
/// 5. EEPROM wear guard (per-register cooldown + daily register & device write caps)
/// 6. Write holding register(s) -> settle delay -> verified read-back
#[derive(Clone, Default)]
pub struct WritePipeline {
    arbitrator: BusArbitrator,
    guard: Arc<Mutex<EepromGuardState>>,
    /// Per-device write serialization mutex ensuring pre-read -> EEPROM guard -> write -> settle ->
    /// verify runs atomically with respect to other writers targeting the same device, while
    /// keeping `BusArbitrator::lock_bus` scoped per individual Modbus transaction so polling
    /// is never stalled during `verify_delay_ms`.
    device_write_locks: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
}

impl EepromGuardState {
    /// Prune stale entries (audit 1.9): daily maps keep only
    /// `today`; last_write drops entries older than 30 days and
    /// evicts oldest beyond the cap. Cooldowns are far shorter than
    /// 30 days, so pruning never lifts an active cooldown.
    fn prune(&mut self, today: &str) {
        self.daily_setting_writes.retain(|(d, _, _), _| d == today);
        self.daily_device_writes.retain(|(d, _), _| d == today);
        let cutoff = Duration::from_secs(30 * 24 * 3600);
        self.last_write.retain(|_, t| t.elapsed() < cutoff);
        while self.last_write.len() > MAX_EEPROM_GUARD_ENTRIES {
            let Some(oldest) = self
                .last_write
                .iter()
                .min_by_key(|(_, t)| **t)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.last_write.remove(&oldest);
        }
        // Daily maps are bounded by devices x settings for one day;
        // still hard-cap against seeded garbage.
        while self.daily_setting_writes.len() > MAX_EEPROM_GUARD_ENTRIES {
            let Some(k) = self.daily_setting_writes.keys().next().cloned() else {
                break;
            };
            self.daily_setting_writes.remove(&k);
        }
        while self.daily_device_writes.len() > MAX_EEPROM_GUARD_ENTRIES {
            let Some(k) = self.daily_device_writes.keys().next().cloned() else {
                break;
            };
            self.daily_device_writes.remove(&k);
        }
    }
}

impl WritePipeline {
    pub fn new(arbitrator: BusArbitrator) -> Self {
        Self {
            arbitrator,
            guard: Arc::new(Mutex::new(EepromGuardState::default())),
            device_write_locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn lock_device_writes(&self, device_id: &str) -> tokio::sync::OwnedMutexGuard<()> {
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
    async fn read_setting_values(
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

/// Group setting indices by the declared block covering them
/// (`settings_blocks` first, then holding `read_blocks`), returning
/// `(span_start, span_count, setting_indices)` trimmed to the
/// settings actually in the block. Settings covered by no usable
/// block (or crossing a block edge) form singleton groups, which
/// preserves the old one-transaction-per-setting behaviour for them.
fn settings_read_groups(profile: &DeviceProfile) -> Vec<(u16, u16, Vec<usize>)> {
    let blocks: Vec<&opensolar_core::RegisterBlock> = profile
        .settings_blocks
        .iter()
        .chain(profile.read_blocks.iter())
        .filter(|b| b.space == RegisterSpace::Holding && (1..=125).contains(&b.count))
        .collect();
    let mut by_block: Vec<Vec<usize>> = vec![Vec::new(); blocks.len()];
    let mut groups: Vec<(u16, u16, Vec<usize>)> = Vec::new();
    for (i, s) in profile.settings.iter().enumerate() {
        let width = register_width(s.data_type) as u32;
        let addr = s.address as u32;
        match blocks
            .iter()
            .position(|b| addr >= b.start as u32 && addr + width <= b.start as u32 + b.count as u32)
        {
            Some(b) => by_block[b].push(i),
            None => groups.push((s.address, width as u16, vec![i])),
        }
    }
    for idxs in by_block.into_iter().filter(|g| !g.is_empty()) {
        let start = idxs
            .iter()
            .map(|&i| profile.settings[i].address)
            .min()
            .unwrap();
        let end = idxs
            .iter()
            .map(|&i| {
                profile.settings[i].address as u32
                    + register_width(profile.settings[i].data_type) as u32
            })
            .max()
            .unwrap();
        groups.push((start, (end - start as u32) as u16, idxs));
    }
    groups.sort_by_key(|(start, _, _)| *start);
    groups
}

fn register_width(dt: DataType) -> u16 {
    match dt {
        DataType::U16 | DataType::I16 => 1,
        DataType::U32Be | DataType::I32Be | DataType::U32Le | DataType::I32Le => 2,
        // Str settings are rejected by profile validation (the write
        // pipeline is numeric-only), so this is unreachable for a valid
        // profile; 1 keeps the width sane if one ever slips through.
        DataType::Str => 1,
    }
}

fn decode_setting_value(setting: &SettingBinding, regs: &[u16]) -> Option<f64> {
    let base: f64 = match setting.data_type {
        DataType::U16 => *regs.first()? as f64,
        DataType::I16 => (*regs.first()? as i16) as f64,
        DataType::U32Be => {
            if regs.len() < 2 {
                return None;
            }
            (((regs[0] as u32) << 16) | (regs[1] as u32)) as f64
        }
        DataType::I32Be => {
            if regs.len() < 2 {
                return None;
            }
            ((((regs[0] as u32) << 16) | (regs[1] as u32)) as i32) as f64
        }
        DataType::U32Le => {
            if regs.len() < 2 {
                return None;
            }
            (((regs[1] as u32) << 16) | (regs[0] as u32)) as f64
        }
        DataType::I32Le => {
            if regs.len() < 2 {
                return None;
            }
            ((((regs[1] as u32) << 16) | (regs[0] as u32)) as i32) as f64
        }
        // Str settings are rejected by profile validation; a string
        // has no numeric decode.
        DataType::Str => return None,
    };
    Some((base * setting.scale * 1000.0).round() / 1000.0)
}

fn encode_setting_value(setting: &SettingBinding, value: f64) -> Result<Vec<u16>, String> {
    if setting.scale.abs() < 1e-12 {
        return Err("Invalid setting scale factor 0".into());
    }
    let scaled = (value / setting.scale).round();
    match setting.data_type {
        DataType::U16 => {
            if scaled < 0.0 || scaled > u16::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of u16 range"));
            }
            Ok(vec![scaled as u16])
        }
        DataType::I16 => {
            if scaled < i16::MIN as f64 || scaled > i16::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of i16 range"));
            }
            Ok(vec![(scaled as i16) as u16])
        }
        DataType::U32Be => {
            if scaled < 0.0 || scaled > u32::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of u32 range"));
            }
            let raw = scaled as u32;
            Ok(vec![(raw >> 16) as u16, (raw & 0xFFFF) as u16])
        }
        DataType::I32Be => {
            if scaled < i32::MIN as f64 || scaled > i32::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of i32 range"));
            }
            let raw = (scaled as i32) as u32;
            Ok(vec![(raw >> 16) as u16, (raw & 0xFFFF) as u16])
        }
        DataType::U32Le => {
            if scaled < 0.0 || scaled > u32::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of u32 range"));
            }
            let raw = scaled as u32;
            Ok(vec![(raw & 0xFFFF) as u16, (raw >> 16) as u16])
        }
        DataType::I32Le => {
            if scaled < i32::MIN as f64 || scaled > i32::MAX as f64 {
                return Err(format!("Scaled value {scaled} out of i32 range"));
            }
            let raw = (scaled as i32) as u32;
            Ok(vec![(raw & 0xFFFF) as u16, (raw >> 16) as u16])
        }
        // The write pipeline is numeric-only; string settings are
        // rejected by profile validation.
        DataType::Str => Err("string settings are not supported by the write pipeline".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProfileRegistry;
    use opensolar_core::TransportConfig;
    use opensolar_hal::{serve_modbus_tcp, RegisterBank};
    use tokio::net::TcpListener;
    use tokio::sync::RwLock;

    #[tokio::test]
    async fn verified_write_pipeline_enforces_safety_diff_and_eeprom_cooldown() {
        let bank = Arc::new(RwLock::new(RegisterBank::default()));
        {
            let mut b = bank.write().await;
            b.holding.insert(13895, 0); // work_mode = Self-Use (0x3647)
            b.holding.insert(13892, 80); // battery_on_grid_discharge_depth = 80 % (0x3644)
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let bind = format!("127.0.0.1:{port}");
        let srv_bank = Arc::clone(&bank);
        tokio::spawn(async move {
            let _ = serve_modbus_tcp(&bind, srv_bank).await;
        });
        tokio::time::sleep(Duration::from_millis(40)).await;

        let reg = ProfileRegistry::load(None).unwrap();
        let mut profile = reg.get("ruixu_rx12k_saj_h2").unwrap().clone();
        for s in &mut profile.settings {
            s.verify_delay_ms = 10; // fast tests
            s.eeprom_cooldown_s = 60;
        }

        let dev = DeviceConfig {
            id: "inverter_1".into(),
            name: "RUiXU RX-12K".into(),
            profile_id: profile.id.clone(),
            enabled: true,
            allow_writes: true,
            transport: TransportConfig::ModbusTcp {
                host: "127.0.0.1".into(),
                port,
                unit_id: 1,
            },
        };

        let mut cfg = AppConfig::default();
        cfg.read_only_mode = true;

        let pipeline = WritePipeline::new(BusArbitrator::new());

        // 1. Rejected when read_only_mode = true
        let req = WriteRequest {
            device_id: "inverter_1".into(),
            setting_key: "work_mode".into(),
            value: 1.0,
            source: WriteSource::Ui,
            dry_run: false,
            reason: None,
        };
        let res = pipeline
            .execute_write(&req, &cfg, &dev, &profile, false)
            .await;
        assert_eq!(res.status, WriteStatus::Rejected);

        // 2. Dry-run succeeds even when read_only_mode = true without writing register
        let dry_req = WriteRequest {
            dry_run: true,
            ..req.clone()
        };
        let res_dry = pipeline
            .execute_write(&dry_req, &cfg, &dev, &profile, false)
            .await;
        assert_eq!(res_dry.status, WriteStatus::DryRun);
        assert_eq!(res_dry.previous_value, Some(0.0));
        assert_eq!(bank.read().await.holding.get(&13895), Some(&0));

        // 3. Opt in to bidirectional control — still rejected because profile register map is unverified
        cfg.read_only_mode = false;
        cfg.control.allow_ui_writes = true;
        cfg.control.allow_rest_writes = true;
        cfg.control.allow_automation_writes = true;
        let res_unverified = pipeline
            .execute_write(&req, &cfg, &dev, &profile, false)
            .await;
        assert_eq!(res_unverified.status, WriteStatus::Rejected);
        assert!(res_unverified.message.contains("unverified"));

        // 3a. A live-scan verification for this device lifts the gate
        // WITHOUT the global opt-in (Phase 3 #19). A different setting
        // from step 5 so the work_mode expectations below stay intact.
        let verified_req = WriteRequest {
            setting_key: "battery_on_grid_discharge_depth".into(),
            value: 10.0,
            ..req.clone()
        };
        let res_verified = pipeline
            .execute_write(&verified_req, &cfg, &dev, &profile, true)
            .await;
        assert_eq!(res_verified.status, WriteStatus::Applied);
        assert!(!res_verified.message.contains("unverified"));

        // 3b. Explicitly acknowledge unverified register map after bench/modbus-scan check
        cfg.control.allow_unverified_register_writes = true;

        // 4. Out-of-bounds rejected
        let bad_req = WriteRequest {
            setting_key: "battery_on_grid_discharge_depth".into(),
            value: 999.0,
            ..req.clone()
        };
        assert_eq!(
            pipeline
                .execute_write(&bad_req, &cfg, &dev, &profile, false)
                .await
                .status,
            WriteStatus::Rejected
        );

        // 5. Verified write applies and reads back cleanly
        let res_ok = pipeline
            .execute_write(&req, &cfg, &dev, &profile, false)
            .await;
        assert_eq!(res_ok.status, WriteStatus::Applied);
        assert_eq!(res_ok.previous_value, Some(0.0));
        assert_eq!(res_ok.verified_value, Some(1.0));
        assert_eq!(bank.read().await.holding.get(&13895), Some(&1));

        // 6. Writing same value again skips EEPROM (Unchanged)
        let res_same = pipeline
            .execute_write(&req, &cfg, &dev, &profile, false)
            .await;
        assert_eq!(res_same.status, WriteStatus::Unchanged);

        // 7. Writing different value immediately hits EEPROM cooldown
        let req_flip = WriteRequest {
            value: 2.0,
            ..req.clone()
        };
        let res_cool = pipeline
            .execute_write(&req_flip, &cfg, &dev, &profile, false)
            .await;
        assert_eq!(res_cool.status, WriteStatus::CooldownBlocked);
        assert_eq!(bank.read().await.holding.get(&13895), Some(&1));
    }

    #[tokio::test]
    async fn execute_write_releases_bus_lock_during_verify_settle_delay() {
        let bank = Arc::new(RwLock::new(RegisterBank::default()));
        bank.write().await.holding.insert(13895, 0);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let bind = format!("127.0.0.1:{port}");
        let srv_bank = Arc::clone(&bank);
        tokio::spawn(async move {
            let _ = serve_modbus_tcp(&bind, srv_bank).await;
        });
        tokio::time::sleep(Duration::from_millis(40)).await;

        let reg = ProfileRegistry::load(None).unwrap();
        let mut profile = reg.get("ruixu_rx12k_saj_h2").unwrap().clone();
        for s in &mut profile.settings {
            s.verify_delay_ms = 300; // deliberate settle sleep to test bus lock release
            s.eeprom_cooldown_s = 0;
        }
        let dev = DeviceConfig {
            id: "inverter_1".into(),
            name: "RUiXU RX-12K".into(),
            profile_id: profile.id.clone(),
            enabled: true,
            allow_writes: true,
            transport: TransportConfig::ModbusTcp {
                host: "127.0.0.1".into(),
                port,
                unit_id: 1,
            },
        };
        let mut cfg = AppConfig::default();
        cfg.read_only_mode = false;
        cfg.control.allow_ui_writes = true;
        cfg.control.allow_rest_writes = true;
        cfg.control.allow_automation_writes = true;
        cfg.control.allow_unverified_register_writes = true;

        let arb = BusArbitrator::new();
        let pipeline = WritePipeline::new(arb.clone());
        let req = WriteRequest {
            device_id: "inverter_1".into(),
            setting_key: "work_mode".into(),
            value: 1.0,
            source: WriteSource::Ui,
            dry_run: false,
            reason: None,
        };

        let p2 = pipeline.clone();
        let dev2 = dev.clone();
        let write_task =
            tokio::spawn(async move { p2.execute_write(&req, &cfg, &dev2, &profile, false).await });

        // Wait 40ms so the write transaction completes and enters the 300ms settle delay
        tokio::time::sleep(Duration::from_millis(40)).await;

        // Bus lock MUST be acquirable well before the 300ms settle finishes
        let t0 = Instant::now();
        let guard = tokio::time::timeout(Duration::from_millis(120), arb.lock_bus(&dev.transport))
            .await
            .expect("Bus lock must NOT be held across verify_delay_ms settle sleep");
        drop(guard);
        assert!(t0.elapsed() < Duration::from_millis(120));

        let res = write_task.await.unwrap();
        assert_eq!(res.status, WriteStatus::Applied);
    }

    #[tokio::test]
    async fn concurrent_writes_to_same_device_serialize_and_both_verify_cleanly() {
        let bank = Arc::new(RwLock::new(RegisterBank::default()));
        bank.write().await.holding.insert(13895, 0);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let bind = format!("127.0.0.1:{port}");
        let srv_bank = Arc::clone(&bank);
        tokio::spawn(async move {
            let _ = serve_modbus_tcp(&bind, srv_bank).await;
        });
        tokio::time::sleep(Duration::from_millis(40)).await;

        let reg = ProfileRegistry::load(None).unwrap();
        let mut profile = reg.get("ruixu_rx12k_saj_h2").unwrap().clone();
        for s in &mut profile.settings {
            s.verify_delay_ms = 120; // long enough that an unserialized concurrent writer would overwrite before verify
            s.eeprom_cooldown_s = 0;
        }
        let dev = DeviceConfig {
            id: "inverter_1".into(),
            name: "RUiXU RX-12K".into(),
            profile_id: profile.id.clone(),
            enabled: true,
            allow_writes: true,
            transport: TransportConfig::ModbusTcp {
                host: "127.0.0.1".into(),
                port,
                unit_id: 1,
            },
        };
        let mut cfg = AppConfig::default();
        cfg.read_only_mode = false;
        cfg.control.allow_ui_writes = true;
        cfg.control.allow_rest_writes = true;
        cfg.control.allow_automation_writes = true;
        cfg.control.allow_unverified_register_writes = true;

        let pipeline = WritePipeline::new(BusArbitrator::new());
        let req1 = WriteRequest {
            device_id: "inverter_1".into(),
            setting_key: "work_mode".into(),
            value: 1.0,
            source: WriteSource::Ui,
            dry_run: false,
            reason: None,
        };
        let req2 = WriteRequest {
            device_id: "inverter_1".into(),
            setting_key: "work_mode".into(),
            value: 2.0,
            source: WriteSource::Automation,
            dry_run: false,
            reason: None,
        };

        let (p1, c1, d1, pr1) = (pipeline.clone(), cfg.clone(), dev.clone(), profile.clone());
        let (p2, c2, d2, pr2) = (pipeline.clone(), cfg, dev, profile);

        let h1 = tokio::spawn(async move { p1.execute_write(&req1, &c1, &d1, &pr1, false).await });
        // Slight stagger so h1 enters settle sleep while h2 attempts to write the same register
        tokio::time::sleep(Duration::from_millis(25)).await;
        let h2 = tokio::spawn(async move { p2.execute_write(&req2, &c2, &d2, &pr2, false).await });

        let (r1, r2) = tokio::join!(h1, h2);
        let r1 = r1.unwrap();
        let r2 = r2.unwrap();

        assert_eq!(
            r1.status,
            WriteStatus::Applied,
            "First concurrent write must verify cleanly without Mismatch: {}",
            r1.message
        );
        assert_eq!(r1.verified_value, Some(1.0));
        assert_eq!(
            r2.status,
            WriteStatus::Applied,
            "Second concurrent write must serialize and verify cleanly: {}",
            r2.message
        );
        assert_eq!(r2.previous_value, Some(1.0));
        assert_eq!(r2.verified_value, Some(2.0));
        assert_eq!(bank.read().await.holding.get(&13895), Some(&2));
    }
    #[test]
    fn eeprom_guard_prunes_stale_days_and_caps_entries() {
        let mut g = EepromGuardState::default();
        g.daily_setting_writes
            .insert(("2020-01-01".into(), "dev".into(), "k".into()), 5);
        g.daily_device_writes
            .insert(("2020-01-01".into(), "dev".into()), 5);
        g.daily_setting_writes
            .insert(("2026-12-27".into(), "dev".into(), "k".into()), 2);
        for i in 0..(MAX_EEPROM_GUARD_ENTRIES + 5) {
            g.last_write
                .insert((format!("dev-{i}"), "k".into()), Instant::now());
        }
        g.prune("2026-12-27");
        assert_eq!(g.daily_setting_writes.len(), 1);
        assert!(g.daily_device_writes.is_empty());
        assert!(g.last_write.len() <= MAX_EEPROM_GUARD_ENTRIES);
    }
    #[test]
    fn settings_read_groups_coalesce_by_declared_blocks() {
        let reg = ProfileRegistry::load(None).unwrap();
        let rx = reg.get("ruixu_rx12k_saj_h2").unwrap();
        let groups = settings_read_groups(rx);
        assert_eq!(
            groups.len(),
            1,
            "RX-12K settings share one block: {groups:?}"
        );
        assert_eq!(groups[0].2.len(), rx.settings.len());
        let eg4 = reg.get("eg4_12000xp_luxpower").unwrap();
        let groups = settings_read_groups(eg4);
        let covered: usize = groups.iter().map(|g| g.2.len()).sum();
        assert_eq!(covered, eg4.settings.len(), "every setting grouped");
        assert!(
            groups.len() <= 6,
            "EG4 {} settings coalesce to <=6 transactions, got {}",
            eg4.settings.len(),
            groups.len()
        );
        for (start, count, _) in &groups {
            assert!(*count >= 1 && *count <= 125, "span {start}x{count}");
        }
    }

    /// Integration: reading all RX-12K settings is ONE Modbus
    /// transaction (was one per setting), values decoded per setting.
    #[tokio::test]
    async fn read_device_settings_coalesces_to_one_transaction() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let reg = ProfileRegistry::load(None).unwrap();
        let profile = reg.get("ruixu_rx12k_saj_h2").unwrap().clone();
        let bank: Arc<Mutex<HashMap<u16, u16>>> = Arc::new(Mutex::new(
            profile.settings.iter().map(|s| (s.address, 7u16)).collect(),
        ));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(AtomicUsize::new(0));
        let requests_srv = Arc::clone(&requests);
        let bank_srv = Arc::clone(&bank);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let requests = Arc::clone(&requests_srv);
                let bank = Arc::clone(&bank_srv);
                tokio::spawn(async move {
                    let mut mbap = [0u8; 7];
                    while socket.read_exact(&mut mbap).await.is_ok() {
                        let length = u16::from_be_bytes([mbap[4], mbap[5]]) as usize;
                        let mut pdu = vec![0u8; length - 1];
                        if socket.read_exact(&mut pdu).await.is_err() {
                            break;
                        }
                        requests.fetch_add(1, Ordering::SeqCst);
                        let start = u16::from_be_bytes([pdu[1], pdu[2]]);
                        let count = u16::from_be_bytes([pdu[3], pdu[4]]);
                        let mut resp = vec![pdu[0], (count * 2) as u8];
                        {
                            let bank = bank.lock().unwrap();
                            for i in 0..count {
                                let v = bank.get(&(start + i)).copied().unwrap_or(0);
                                resp.extend_from_slice(&v.to_be_bytes());
                            }
                        }
                        let mut frame = Vec::new();
                        frame.extend_from_slice(&mbap[0..2]);
                        frame.extend_from_slice(&0u16.to_be_bytes());
                        frame.extend_from_slice(&((resp.len() + 1) as u16).to_be_bytes());
                        frame.push(mbap[6]);
                        frame.extend_from_slice(&resp);
                        if socket.write_all(&frame).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let dev = DeviceConfig {
            id: "inverter_1".into(),
            name: "RUiXU RX-12K".into(),
            profile_id: profile.id.clone(),
            enabled: true,
            allow_writes: false,
            transport: TransportConfig::ModbusTcp {
                host: "127.0.0.1".into(),
                port,
                unit_id: 1,
            },
        };
        let cfg = AppConfig::default();
        let pipeline = WritePipeline::new(BusArbitrator::new());
        let states = pipeline
            .read_device_settings(&dev, &profile, &cfg, false)
            .await;
        assert_eq!(states.len(), profile.settings.len());
        assert!(
            states.iter().all(|s| s.current_value.is_some()),
            "all settings decoded from the coalesced span: {states:?}"
        );
        assert_eq!(
            requests.load(Ordering::SeqCst),
            1,
            "{} settings must coalesce into 1 transaction",
            profile.settings.len()
        );
    }
}

#[allow(unused_imports)]
use super::*;

/// Audit 1.9 caps for EEPROM-guard maps: daily counters keep only
/// today; last-write keeps 30 days and at most this many entries.
pub const MAX_EEPROM_GUARD_ENTRIES: usize = 4096;
pub const MAX_DEVICE_WRITE_LOCKS: usize = 256;
#[derive(Default)]
pub(super) struct EepromGuardState {
    /// (device_id, setting_key) -> last actual hardware write Instant
    pub(super) last_write: HashMap<(String, String), Instant>,
    /// (date_yyyy_mm_dd, device_id, setting_key) -> writes executed today
    pub(super) daily_setting_writes: HashMap<(String, String, String), u32>,
    /// (date_yyyy_mm_dd, device_id) -> total writes executed today across device
    pub(super) daily_device_writes: HashMap<(String, String), u32>,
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
    pub(super) arbitrator: BusArbitrator,
    pub(super) guard: Arc<Mutex<EepromGuardState>>,
    /// Per-device write serialization mutex ensuring pre-read -> EEPROM guard -> write -> settle ->
    /// verify runs atomically with respect to other writers targeting the same device, while
    /// keeping `BusArbitrator::lock_bus` scoped per individual Modbus transaction so polling
    /// is never stalled during `verify_delay_ms`.
    pub(super) device_write_locks: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
}
impl EepromGuardState {
    /// Prune stale entries (audit 1.9): daily maps keep only
    /// `today`; last_write drops entries older than 30 days and
    /// evicts oldest beyond the cap. Cooldowns are far shorter than
    /// 30 days, so pruning never lifts an active cooldown.
    pub(super) fn prune(&mut self, today: &str) {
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

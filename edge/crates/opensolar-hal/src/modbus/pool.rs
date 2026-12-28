#[allow(unused_imports)]
use super::*;

pub(super) type ConnSlot<T> = Arc<AsyncMutex<Option<T>>>;
pub(super) struct PoolEntry<T> {
    pub(super) slot: ConnSlot<T>,
    pub(super) last_used: Instant,
}
pub(super) type ConnPool<T> = OnceLock<StdMutex<HashMap<String, PoolEntry<T>>>>;
pub(super) static TCP_POOL: ConnPool<TcpStream> = OnceLock::new();
pub(super) static SERIAL_POOL: ConnPool<SerialStream> = OnceLock::new();
pub(super) static MODBUS_TX_ID: AtomicU16 = AtomicU16::new(1);
pub(super) fn next_tx_id() -> u16 {
    loop {
        let v = MODBUS_TX_ID.fetch_add(1, Ordering::Relaxed);
        if v != 0 {
            return v;
        }
    }
}
/// Audit 1.9: connection pools and bus locks are capped. At cap,
/// idle entries (held only by the map — including slots still
/// holding an open socket) are evicted least-recently-used first,
/// dropping their socket/handle cleanly; a pool at cap with every
/// slot busy hands out an unpooled slot instead of growing — the
/// connection still works, it just is not cached.
pub const MAX_MODBUS_POOL_ENTRIES: usize = 64;
pub(super) fn pool_slot<T>(pool: &'static ConnPool<T>, key: &str) -> ConnSlot<T> {
    pool_slot_at(pool, key, Instant::now())
}
pub(super) fn pool_slot_at<T>(pool: &'static ConnPool<T>, key: &str, now: Instant) -> ConnSlot<T> {
    let map_lock = pool.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut map = map_lock.lock().unwrap();
    if let Some(entry) = map.get_mut(key) {
        entry.last_used = now;
        return entry.slot.clone();
    }
    if map.len() >= MAX_MODBUS_POOL_ENTRIES {
        // Evict idle entries LRU-first until there is room. An
        // entry is idle when only the map holds its slot
        // (strong_count == 1): nobody can be mid-transaction on it,
        // so dropping it just closes the pooled socket/handle.
        // (The old retain() kept every idle *connected* slot
        // forever, so once 64 endpoints had connected, pooling was
        // permanently lost until restart.)
        let mut idle: Vec<(Instant, String)> = map
            .iter()
            .filter(|(_, e)| Arc::strong_count(&e.slot) == 1)
            .map(|(k, e)| (e.last_used, k.clone()))
            .collect();
        idle.sort();
        for (_, k) in idle {
            if map.len() < MAX_MODBUS_POOL_ENTRIES {
                break;
            }
            map.remove(&k);
        }
    }
    if map.len() >= MAX_MODBUS_POOL_ENTRIES {
        return Arc::new(AsyncMutex::new(None)); // unpooled, bounded
    }
    let slot = Arc::new(AsyncMutex::new(None));
    map.insert(
        key.to_string(),
        PoolEntry {
            slot: slot.clone(),
            last_used: now,
        },
    );
    slot
}
pub(super) fn tcp_pool_slot(key: &str) -> Arc<AsyncMutex<Option<TcpStream>>> {
    pool_slot(&TCP_POOL, key)
}
pub(super) fn serial_pool_slot(key: &str) -> Arc<AsyncMutex<Option<SerialStream>>> {
    pool_slot(&SERIAL_POOL, key)
}
/// Quiet-line bus arbitrator that serializes Modbus reads and verified writes per physical bus
/// (RS485 serial device or TCP gateway endpoint) to prevent bus collisions.
#[derive(Debug, Default, Clone)]
pub struct BusArbitrator {
    pub(super) locks: Arc<StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>>,
}
impl BusArbitrator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bus_key(transport: &TransportConfig) -> String {
        match transport {
            TransportConfig::ModbusTcp { host, port, .. } => format!("tcp:{host}:{port}"),
            TransportConfig::RtuOverTcp { host, port, .. } => format!("rtu_tcp:{host}:{port}"),
            TransportConfig::ModbusRtu { port, .. } => format!("serial:{port}"),
            TransportConfig::PassiveRs485 { port, .. } => format!("serial:{port}"),
        }
    }

    /// Acquire exclusive access to the underlying physical RS485 or TCP gateway bus.
    pub async fn lock_bus(&self, transport: &TransportConfig) -> OwnedMutexGuard<()> {
        let key = Self::bus_key(transport);
        let mutex = {
            let mut map = self.locks.lock().unwrap();
            if !map.contains_key(&key) && map.len() >= MAX_MODBUS_POOL_ENTRIES {
                // Evict idle bus locks (audit 1.9). A lock in use is
                // never evicted: splitting one bus across two mutexes
                // would break serialization. If every lock is busy
                // the map grows by the concurrent-bus count only.
                map.retain(|_, m| Arc::strong_count(m) > 1 || m.try_lock().is_err());
            }
            map.entry(key)
                .or_insert_with(|| Arc::new(AsyncMutex::new(())))
                .clone()
        };
        mutex.lock_owned().await
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModbusScanResult {
    pub space: RegisterSpace,
    pub start: u16,
    pub count: u16,
    pub latency_ms: u64,
    pub registers: BTreeMap<u16, u16>,
    pub raw_hex: String,
}

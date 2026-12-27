#[allow(unused_imports)]
use super::*;

pub(super) type ConnSlot<T> = Arc<AsyncMutex<Option<T>>>;
pub(super) type ConnPool<T> = OnceLock<StdMutex<HashMap<String, ConnSlot<T>>>>;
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
/// Audit 1.9: connection pools and bus locks are capped. Idle
/// entries (disconnected slot / unlocked bus, held only by the map)
/// are evicted first; a pool at cap with every slot busy hands out
/// an unpooled slot instead of growing — the connection still works,
/// it just is not cached.
pub const MAX_MODBUS_POOL_ENTRIES: usize = 64;
pub(super) fn pool_slot<T>(pool: &'static ConnPool<T>, key: &str) -> ConnSlot<T> {
    let map_lock = pool.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut map = map_lock.lock().unwrap();
    if let Some(slot) = map.get(key) {
        return slot.clone();
    }
    if map.len() >= MAX_MODBUS_POOL_ENTRIES {
        map.retain(|_, slot| {
            Arc::strong_count(slot) > 1 || slot.try_lock().map(|g| g.is_some()).unwrap_or(true)
        });
    }
    if map.len() >= MAX_MODBUS_POOL_ENTRIES {
        return Arc::new(AsyncMutex::new(None)); // unpooled, bounded
    }
    let slot = Arc::new(AsyncMutex::new(None));
    map.insert(key.to_string(), slot.clone());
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

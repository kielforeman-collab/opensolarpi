#[allow(unused_imports)]
use super::*;

/// How many registers of a profile's first read block are probed.
/// Keeps RTU frames short (fast at 9600 baud) while covering the
/// identifying metrics at the head of every shipped profile's first block.
pub const PROBE_REGISTER_COUNT: u16 = 32;
/// Per-read timeout for probe reads (serial and TCP alike).
pub const DEFAULT_PROBE_TIMEOUT_MS: u64 = 500;
/// Baud rates tried on every serial port by default. Covers the
/// `transport_defaults.baud_rate` of all 19 shipped profiles
/// (9600 / 19200 / 115200); 4800 is used by none of them.
pub const DEFAULT_BAUD_RATES: &[u32] = &[9600, 19200, 115200];
/// Minimum confidence for a probe to surface as a candidate.
pub const MIN_CANDIDATE_CONFIDENCE: f64 = 0.30;
/// Maximum evidence strings kept per candidate.
pub const MAX_EVIDENCE_ENTRIES: usize = 12;
/// Which framing a candidate was detected with. Serialized in the API
/// contract so the wizard (and confirm) can rebuild the transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectionTransport {
    ModbusRtu,
    ModbusTcp,
    RtuOverTcp,
}
/// Device kind as the detection API contract spells it
/// (`inverter` | `battery` | `meter`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectionKind {
    Inverter,
    Battery,
    Meter,
}
impl From<DeviceKind> for DetectionKind {
    fn from(kind: DeviceKind) -> Self {
        match kind {
            DeviceKind::Inverter => DetectionKind::Inverter,
            DeviceKind::BatteryBms => DetectionKind::Battery,
            DeviceKind::SmartMeter => DetectionKind::Meter,
        }
    }
}
/// One ranked detection proposal. This is the exact shape
/// `GET /api/v1/detection/scan/{id}` returns (plus `transport`, which the
/// wizard needs to tell an RS485 hit from a Modbus TCP hit).
///
/// `port` is the serial device path (`/dev/ttyUSB0`, `/dev/serial/by-id/...`)
/// for RTU candidates, or `host:port` for TCP candidates. For TCP
/// candidates `baud` is the profile's default baud (informational only —
/// Modbus TCP has no baud rate).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectionCandidate {
    pub port: String,
    pub transport: DetectionTransport,
    pub profile_id: String,
    pub kind: DetectionKind,
    pub baud: u32,
    pub unit_id: u8,
    pub confidence: f64,
    pub evidence: Vec<String>,
}
impl DetectionCandidate {
    /// Rebuild the [`TransportConfig`] this candidate was detected with,
    /// for `POST /api/v1/detection/confirm`.
    pub fn transport_config(&self) -> Result<TransportConfig> {
        match self.transport {
            DetectionTransport::ModbusRtu => Ok(TransportConfig::ModbusRtu {
                port: self.port.clone(),
                baud_rate: self.baud,
                unit_id: self.unit_id,
            }),
            DetectionTransport::ModbusTcp | DetectionTransport::RtuOverTcp => {
                let (host, port) = self.port.rsplit_once(':').ok_or_else(|| {
                    anyhow::anyhow!("TCP candidate port '{}' is not host:port", self.port)
                })?;
                let port: u16 = port.parse().map_err(|_| {
                    anyhow::anyhow!("TCP candidate port '{}' has invalid port", self.port)
                })?;
                Ok(match self.transport {
                    DetectionTransport::ModbusTcp => TransportConfig::ModbusTcp {
                        host: host.to_string(),
                        port,
                        unit_id: self.unit_id,
                    },
                    DetectionTransport::RtuOverTcp => TransportConfig::RtuOverTcp {
                        host: host.to_string(),
                        port,
                        unit_id: self.unit_id,
                    },
                    DetectionTransport::ModbusRtu => unreachable!(),
                })
            }
        }
    }
}
/// Scan inputs. Every field is optional; the API layer fills defaults
/// (discovered serial ports, config TCP endpoints) before calling the engine.
#[derive(Debug, Clone, Default)]
pub struct DetectionScanOptions {
    /// Serial ports to probe. `None` (default) discovers them via
    /// [`discover_serial_ports`]; `Some(vec![])` skips serial entirely.
    pub serial_ports: Option<Vec<String>>,
    /// TCP hosts to probe as `(host, port)`. `None` means "no TCP targets";
    /// the API layer supplies configured gateway endpoints when the caller
    /// passes no explicit list.
    pub tcp_hosts: Option<Vec<(String, u16)>>,
    /// Baud rates to try per serial port. Default [`DEFAULT_BAUD_RATES`].
    pub baud_rates: Option<Vec<u32>>,
    /// Unit IDs to try. `None` (default) probes each profile at its own
    /// `transport_defaults.unit_id`; `Some(ids)` probes every profile at
    /// every listed unit ID.
    pub unit_ids: Option<Vec<u8>>,
    /// Per-read timeout in ms. Default [`DEFAULT_PROBE_TIMEOUT_MS`].
    pub timeout_ms: Option<u64>,
    /// TCP framings to try per host. Default `[ModbusTcp, RtuOverTcp]`.
    pub tcp_modes: Option<Vec<DetectionTransport>>,
}

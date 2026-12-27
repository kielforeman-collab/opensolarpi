#[allow(unused_imports)]
use super::*;

/// A valid Modbus exception response (FC|0x80 + exception code).
/// This is *not* a transport failure: the device answered, so the
/// socket/port is healthy and must be kept (audit 2.4 — dropping and
/// replaying the same doomed request was the reconnect storm).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModbusException {
    pub function: u8,
    pub code: u8,
}
impl std::fmt::Display for ModbusException {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hint = match self.code {
            0x01 => "the device does not support this function code",
            0x02 => {
                "the register address is not supported by this device — check the profile/register map"
            }
            0x03 => "a value in the request is not allowed for this device",
            0x04 => "the device failed while performing the request",
            0x05 | 0x06 => "the device is busy — retry later",
            0x0A | 0x0B => {
                "the gateway could not reach the target device — check the unit ID and wiring"
            }
            _ => "see the Modbus specification for this exception code",
        };
        write!(
            f,
            "Modbus device returned exception for function 0x{:02X}: code 0x{:02X} ({}); {hint}",
            self.function,
            self.code,
            modbus_exception_name(self.code)
        )
    }
}
impl std::error::Error for ModbusException {}
/// True when `err` is a device exception response (link healthy),
/// as opposed to a transport failure (link suspect).
pub fn is_modbus_exception(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|c| c.downcast_ref::<ModbusException>().is_some())
}
/// Connecting/opening the transport failed (refused, unreachable,
/// connect timeout, missing serial port). Detection short-circuits a
/// whole host on this instead of probing every profile (audit 2.4).
#[derive(Debug, Clone)]
pub struct ModbusConnectError {
    pub endpoint: String,
    pub timed_out: bool,
    pub kind: Option<std::io::ErrorKind>,
}
impl std::fmt::Display for ModbusConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.timed_out {
            write!(f, "Timeout connecting {}", self.endpoint)
        } else {
            write!(f, "Failed connecting {} ({:?})", self.endpoint, self.kind)
        }
    }
}
impl std::error::Error for ModbusConnectError {}
pub fn is_modbus_connect_error(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|c| c.downcast_ref::<ModbusConnectError>().is_some())
}
/// The per-endpoint circuit breaker is open: recent transport
/// failures mean we fail fast instead of reconnecting every poll.
#[derive(Debug, Clone)]
pub struct ModbusCircuitOpen {
    pub endpoint: String,
    pub retry_after_ms: u64,
}
impl std::fmt::Display for ModbusCircuitOpen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Modbus circuit open for {} after repeated transport failures; retry in {}ms",
            self.endpoint, self.retry_after_ms
        )
    }
}
impl std::error::Error for ModbusCircuitOpen {}
pub fn is_modbus_circuit_open(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|c| c.downcast_ref::<ModbusCircuitOpen>().is_some())
}
/// Consecutive transport failures before the circuit opens. Below
/// the threshold a transient drop still reconnects on the next poll.
pub const CIRCUIT_FAILURE_THRESHOLD: u32 = 3;

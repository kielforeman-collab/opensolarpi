/// Standard Modbus RTU CRC-16 (polynomial 0xA001, initial value 0xFFFF).
/// Transmitted little-endian (low byte first, high byte second).
pub fn modbus_crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= byte as u16;
        for _ in 0..8 {
            if crc & 0x0001 != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

pub fn append_crc16(frame: &mut Vec<u8>) {
    let crc = modbus_crc16(frame);
    frame.push((crc & 0xFF) as u8);
    frame.push((crc >> 8) as u8);
}

pub fn verify_crc16(frame: &[u8]) -> bool {
    if frame.len() < 4 {
        return false;
    }
    let payload = &frame[..frame.len() - 2];
    let expected = modbus_crc16(payload);
    let actual = u16::from_le_bytes([frame[frame.len() - 2], frame[frame.len() - 1]]);
    expected == actual
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_modbus_rtu_read_holding_crc() {
        // Slave 0x01, FC 0x03, Start 0x0000, Count 0x000A -> CRC = 0xCDC5 (C5 CD on wire)
        let mut req = vec![0x01, 0x03, 0x00, 0x00, 0x00, 0x0A];
        assert_eq!(modbus_crc16(&req), 0xCDC5);
        append_crc16(&mut req);
        assert_eq!(req[6], 0xC5);
        assert_eq!(req[7], 0xCD);
        assert!(verify_crc16(&req));
        req[3] ^= 0x01;
        assert!(!verify_crc16(&req));
    }
}

//! Persistent panel settings (NVS on ESP32-P4, compact 24-byte binary file on desktop simulator).
//!
//! Persists exactly what PLAN.md §4 specifies:
//! - Ethernet config: DHCP on/off, static IP / subnet mask / gateway / DNS (no Wi-Fi/BT)
//! - Generator auto-start thresholds: start SOC, stop SOC, min run hours
//! - UI preferences: sound on/off, light/dark theme
//!
//! Uses a fixed 24-byte versioned binary encoding with CRC-16 integrity check — zero `serde`,
//! zero JSON parser overhead, zero dynamic allocation on the MCU.

use crate::modbus::crc16_modbus;
use crate::safety::AutoStartThresholds;
use std::net::Ipv4Addr;
use std::path::Path;

const SETTINGS_MAGIC: [u8; 4] = *b"OSP1";
pub const SETTINGS_BLOB_LEN: usize = 26;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PersistentSettings {
    pub dhcp_enabled: bool,
    pub static_ip: [u8; 4],
    pub subnet_mask: [u8; 4],
    pub gateway: [u8; 4],
    pub dns: [u8; 4],
    pub gen: AutoStartThresholds,
    pub sound_on: bool,
    pub light_theme: bool,
}

impl Default for PersistentSettings {
    fn default() -> Self {
        // Preview defaults (PLAN.md §4, reference/gui-preview.html:868-878)
        Self {
            dhcp_enabled: true,
            static_ip: [192, 168, 1, 50],
            subnet_mask: [255, 255, 255, 0],
            gateway: [192, 168, 1, 1],
            dns: [192, 168, 1, 1],
            gen: AutoStartThresholds::default(),
            sound_on: true,
            light_theme: false,
        }
    }
}

impl PersistentSettings {
    /// Encode to a fixed 26-byte CRC-protected blob for NVS / flash persistence.
    pub fn to_bytes(&self) -> [u8; SETTINGS_BLOB_LEN] {
        let mut buf = [0u8; SETTINGS_BLOB_LEN];
        buf[0..4].copy_from_slice(&SETTINGS_MAGIC);
        let flags = (self.dhcp_enabled as u8)
            | ((self.sound_on as u8) << 1)
            | ((self.light_theme as u8) << 2);
        buf[4] = flags;
        buf[5..9].copy_from_slice(&self.static_ip);
        buf[9..13].copy_from_slice(&self.subnet_mask);
        buf[13..17].copy_from_slice(&self.gateway);
        buf[17..21].copy_from_slice(&self.dns);
        buf[21] = self.gen.start_soc_pct;
        buf[22] = self.gen.stop_soc_pct;
        buf[23] = self.gen.min_run_hours;
        let crc = crc16_modbus(&buf[0..24]);
        buf[24..26].copy_from_slice(&crc.to_le_bytes());
        buf
    }

    /// Decode and validate a 26-byte settings blob; returns `None` on magic/CRC mismatch.
    pub fn from_bytes(buf: &[u8]) -> Option<Self> {
        if buf.len() != SETTINGS_BLOB_LEN || buf[0..4] != SETTINGS_MAGIC {
            return None;
        }
        let expected_crc = crc16_modbus(&buf[0..24]);
        let stored_crc = u16::from_le_bytes([buf[24], buf[25]]);
        if expected_crc != stored_crc {
            return None;
        }
        let flags = buf[4];
        let mut s = Self {
            dhcp_enabled: (flags & 0x01) != 0,
            sound_on: (flags & 0x02) != 0,
            light_theme: (flags & 0x04) != 0,
            static_ip: [buf[5], buf[6], buf[7], buf[8]],
            subnet_mask: [buf[9], buf[10], buf[11], buf[12]],
            gateway: [buf[13], buf[14], buf[15], buf[16]],
            dns: [buf[17], buf[18], buf[19], buf[20]],
            gen: AutoStartThresholds {
                start_soc_pct: buf[21],
                stop_soc_pct: buf[22],
                min_run_hours: buf[23],
            },
        };
        s.gen = s.gen.sanitized();
        Some(s)
    }

    pub fn load_from_file(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| Self::from_bytes(&bytes))
            .unwrap_or_default()
    }

    pub fn save_to_file(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(path, self.to_bytes())
    }
}

pub fn format_ipv4(octets: [u8; 4]) -> String {
    format!("{}.{}.{}.{}", octets[0], octets[1], octets[2], octets[3])
}

pub fn parse_ipv4(text: &str) -> Option<[u8; 4]> {
    text.trim().parse::<Ipv4Addr>().ok().map(|ip| ip.octets())
}

/// Validates that a subnet mask is a contiguous prefix mask (e.g. 255.255.255.0).
pub fn is_valid_subnet_mask(octets: [u8; 4]) -> bool {
    let bits = u32::from_be_bytes(octets);
    if bits == 0 || bits == u32::MAX {
        return false;
    }
    let inv = !bits;
    (inv & inv.wrapping_add(1)) == 0
}

/// Draft editor state for the on-screen Settings numeric keypad.
#[derive(Debug, Clone)]
pub struct IpDraftEditor {
    pub fields: [String; 4], // 0=IP, 1=Mask, 2=GW, 3=DNS
    pub active_idx: usize,
}

impl IpDraftEditor {
    pub fn from_settings(s: &PersistentSettings) -> Self {
        Self {
            fields: [
                format_ipv4(s.static_ip),
                format_ipv4(s.subnet_mask),
                format_ipv4(s.gateway),
                format_ipv4(s.dns),
            ],
            active_idx: 0,
        }
    }

    pub fn field_valid(&self, idx: usize) -> bool {
        match parse_ipv4(&self.fields[idx]) {
            Some(octets) if idx == 1 => is_valid_subnet_mask(octets),
            Some(_) => true,
            None => false,
        }
    }

    pub fn all_valid(&self) -> bool {
        (0..4).all(|i| self.field_valid(i))
    }

    /// Process a keypad press (`"0"`..=`"9"`, `"."`, `"back"`, `"next"`).
    pub fn press(&mut self, key: &str) {
        match key {
            "back" => {
                self.fields[self.active_idx].pop();
            }
            "next" => {
                self.active_idx = (self.active_idx + 1) % 4;
            }
            k if k.len() == 1 => {
                let ch = k.as_bytes()[0] as char;
                if (ch.is_ascii_digit() || ch == '.') && self.fields[self.active_idx].len() < 15 {
                    self.fields[self.active_idx].push(ch);
                }
            }
            _ => {}
        }
    }

    /// Apply valid draft fields into `settings`; returns `Err` message if any field is invalid.
    pub fn apply_to(&self, settings: &mut PersistentSettings) -> Result<(), &'static str> {
        let ip = parse_ipv4(&self.fields[0]).ok_or("Invalid IP address (use A.B.C.D)")?;
        let mask = parse_ipv4(&self.fields[1])
            .filter(|m| is_valid_subnet_mask(*m))
            .ok_or("Invalid subnet mask (e.g. 255.255.255.0)")?;
        let gw = parse_ipv4(&self.fields[2]).ok_or("Invalid gateway address")?;
        let dns = parse_ipv4(&self.fields[3]).ok_or("Invalid DNS address")?;

        settings.static_ip = ip;
        settings.subnet_mask = mask;
        settings.gateway = gw;
        settings.dns = dns;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_binary_roundtrip_and_crc_tamper_rejection() {
        let mut s = PersistentSettings {
            dhcp_enabled: false,
            static_ip: [10, 0, 20, 42],
            sound_on: false,
            light_theme: true,
            ..Default::default()
        };
        s.gen.set_start_soc(25);
        s.gen.set_stop_soc(85);
        s.gen.set_min_run_hours(2);

        let mut blob = s.to_bytes();
        assert_eq!(PersistentSettings::from_bytes(&blob), Some(s));

        // Single bit flip must fail CRC check
        blob[10] ^= 0x01;
        assert_eq!(PersistentSettings::from_bytes(&blob), None);
    }

    #[test]
    fn keypad_editor_edits_and_validates_ipv4() {
        let mut s = PersistentSettings::default();
        let mut ed = IpDraftEditor::from_settings(&s);
        ed.press("back");
        ed.press("back");
        ed.press("9");
        ed.press("9");
        assert_eq!(ed.fields[0], "192.168.1.99");
        assert!(ed.all_valid());
        ed.apply_to(&mut s).unwrap();
        assert_eq!(s.static_ip, [192, 168, 1, 99]);

        // Reject non-contiguous mask
        ed.active_idx = 1;
        ed.fields[1] = "255.0.255.0".into();
        assert!(!ed.field_valid(1));
        assert!(ed.apply_to(&mut s).is_err());
    }
}

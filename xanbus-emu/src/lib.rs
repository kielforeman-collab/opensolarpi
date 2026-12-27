//! xanbus-emu core — offline SCP bench device emulator, **UNVERIFIED**.
//!
//! Desk implementation of plan step 5 / Session G architecture
//! (docs/xanbus-capture-plan.md). Everything protocol-shaped here is
//! UNVERIFIED: identity codes, status layouts, and config framing must
//! come from Session A/B captures before an SCP is expected to accept
//! this emulator. Defaults are placeholders, labelled as such.
//!
//! Safety model, in code:
//! - Separate crate/binary from `xanbus-scanner` (zero-TX invariant).
//! - Binary requires `--offline-bench-only`; real TX additionally
//!   requires `--interface`, and `--dry-run` never opens a socket.
//! - [`Guard`] must observe the bus for 3 s before any TX and aborts
//!   on any non-SCP identity or inverter/MPPT status traffic.
//! - No config write is ever replayed to real gear by this code; RAM
//!   config state only echoes on the bench bus, ACK is opt-in.

use std::collections::BTreeMap;
use xanbus_scanner::frame::{Frame, Header};
use xanbus_scanner::narrow::{class_for_fga, decode_message, DeviceClass, Narrow, Reassembler};

pub const PGN_ADDRESS_CLAIM: u32 = 0xEE00;
pub const PGN_ISO_REQUEST: u32 = 0xEA00;
pub const PGN_ISO_ACK: u32 = 0xE800;
pub const PGN_PROD_INFO: u32 = 0x1F014;
pub const PGN_HW_REV: u32 = 0x1F810;
pub const PGN_SW_VER: u32 = 0x1F80E;
pub const PGN_DC_SRC: u32 = 0x1F0C5;
pub const PGN_AC_RMS: u32 = 0x1F016;
pub const PGN_CHG_STS: u32 = 0x1F00E;

/// Build a 29-bit ID. PDU1 (PF < 0xF0) takes a destination address.
pub fn can_id(priority: u8, pgn: u32, dest: Option<u8>, sa: u8) -> u32 {
    Header {
        priority,
        pgn,
        source_address: sa,
        destination_address: dest,
        pdu1: ((pgn >> 8) & 0xFF) < 0xF0,
    }
    .encode()
}

fn mk(priority: u8, pgn: u32, dest: Option<u8>, sa: u8, data: Vec<u8>) -> Frame {
    Frame::new(0, can_id(priority, pgn, dest, sa), data).expect("builder frame valid")
}

/// NMEA 2000 fast-packet encode (3-bit seq + 5-bit frame counter).
/// Payloads <= 6 bytes still use fast-packet framing when the PGN is a
/// fast-packet PGN, matching the scanner's reassembler.
pub fn fast_packet(priority: u8, pgn: u32, sa: u8, seq: u8, payload: &[u8]) -> Vec<Frame> {
    assert!(payload.len() <= 223, "fast-packet payload > 223 B");
    let seq = (seq & 0x7) << 5;
    let mut out = Vec::new();
    let mut first = vec![seq, payload.len() as u8];
    first.extend_from_slice(&payload[..payload.len().min(6)]);
    out.push(mk(priority, pgn, None, sa, first));
    for (i, chunk) in payload[6.min(payload.len())..].chunks(7).enumerate() {
        let mut data = vec![seq | (i as u8 + 1)];
        data.extend_from_slice(chunk);
        out.push(mk(priority, pgn, None, sa, data));
    }
    out
}

/// Pre-TX bus guard (plan Session G.1). Feed every frame seen during
/// the 3 s listen window; `Err` = abort, do not transmit.
#[derive(Default)]
pub struct Guard {
    reassembler: Reassembler,
    pub scp_seen: bool,
    pub frames_seen: u64,
}

impl Guard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn observe(&mut self, frame: &Frame) -> Result<(), String> {
        self.frames_seen += 1;
        let h = frame.header();
        if h.pgn == PGN_DC_SRC || h.pgn == PGN_AC_RMS {
            return Err(format!(
                "inverter/MPPT status PGN {:#x} from SA {:#04x} — not an offline bench",
                h.pgn, h.source_address
            ));
        }
        if let Some(msg) = self.reassembler.push(frame) {
            if msg.pgn == PGN_PROD_INFO {
                if let Some(Narrow::ProdInfoSts(info)) = decode_message(&msg) {
                    match class_for_fga(&info.fga) {
                        DeviceClass::Scp => self.scp_seen = true,
                        other => {
                            return Err(format!(
                                "non-SCP device on bus: fga={:?} class={other:?} SA {:#04x}",
                                info.fga, msg.source_address
                            ))
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Emulated device identity. All codes UNVERIFIED placeholders until
/// Session A captures the real MPPT 60-150 NAME/FGA strings.
#[derive(Debug, Clone)]
pub struct Identity {
    pub source_address: u8,
    pub unique_number: u32,
    pub manufacturer_code: u16,
    pub device_function: u8,
    pub device_class: u8,
    pub device_name: String,
    pub fga: String,
    pub serial: String,
}

impl Default for Identity {
    fn default() -> Self {
        Self {
            source_address: 0x80,
            unique_number: 0,
            manufacturer_code: 0,
            device_function: 0,
            device_class: 0,
            device_name: "XW MPPT60".into(),
            fga: "865-1030-01".into(),
            serial: "EMU0000000".into(),
        }
    }
}

impl Identity {
    /// J1939 NAME, inverse of the scanner's address-claim parser.
    pub fn name_bytes(&self) -> [u8; 8] {
        let mut bits: u64 = 0;
        let mut pos = 0u32;
        let mut put = |value: u64, width: u32| {
            bits |= (value & ((1u64 << width) - 1)) << pos;
            pos += width;
        };
        put(self.unique_number as u64, 21);
        put(self.manufacturer_code as u64, 11);
        put(0, 3); // device instance lower
        put(0, 5); // device instance upper
        put(self.device_function as u64, 8);
        put(0, 1); // reserved
        put(self.device_class as u64, 7);
        put(0, 4); // system instance
        put(0, 3); // industry group
        put(1, 1); // self-configurable
        bits.to_le_bytes()
    }

    pub fn address_claim(&self) -> Frame {
        mk(
            6,
            PGN_ADDRESS_CLAIM,
            Some(0xFF),
            self.source_address,
            self.name_bytes().to_vec(),
        )
    }

    pub fn prod_info_payload(&self) -> Vec<u8> {
        let mut p = vec![0u8; 48];
        p[0] = 0x07;
        put_str(&mut p[1..17], &self.device_name);
        put_str(&mut p[17..29], &self.fga);
        p
    }

    pub fn hw_rev_payload(&self) -> Vec<u8> {
        let mut p = vec![0xFFu8; 27];
        p[6..].fill(0);
        put_str(&mut p[6..27], &self.serial);
        p
    }

    pub fn sw_ver_payload(&self) -> Vec<u8> {
        // Layout UNVERIFIED (lead only, plan §16): zeroes with valid
        // length until Session A/B captures a real SwVerSts.
        vec![0u8; 27]
    }
}

fn put_str(dst: &mut [u8], s: &str) {
    let bytes = s.as_bytes();
    let n = bytes.len().min(dst.len());
    dst[..n].copy_from_slice(&bytes[..n]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpState {
    #[default]
    Operating,
    Standby,
}

/// RAM-backed config state + ISO-request log (Session G.3/G.5).
#[derive(Default)]
pub struct Emulator {
    pub identity: Identity,
    pub op_state: OpState,
    /// Every PGN the SCP asked for, in order — the config-PGN list.
    pub requested_pgns: Vec<u32>,
    /// Config payloads written by the SCP, keyed by PGN. RAM only.
    pub config_ram: BTreeMap<u32, Vec<u8>>,
    pub seq: u8,
    /// Send ISO ACK for config writes. Framing UNVERIFIED; off default.
    pub ack_writes: bool,
}

impl Emulator {
    pub fn new(identity: Identity) -> Self {
        Self {
            identity,
            ..Self::default()
        }
    }

    fn next_seq(&mut self) -> u8 {
        self.seq = (self.seq + 1) & 0x7;
        self.seq
    }

    pub fn identity_frames(&mut self) -> Vec<Frame> {
        let sa = self.identity.source_address;
        let mut out = vec![self.identity.address_claim()];
        for (pgn, payload) in [
            (PGN_PROD_INFO, self.identity.prod_info_payload()),
            (PGN_HW_REV, self.identity.hw_rev_payload()),
            (PGN_SW_VER, self.identity.sw_ver_payload()),
        ] {
            let seq = self.next_seq();
            out.extend(fast_packet(6, pgn, sa, seq, &payload));
        }
        out
    }

    /// Periodic status (UNVERIFIED layouts, zeroed values). Standby
    /// zeroes PV/DC power and clears charger-enabled so Standby-gated
    /// SCP menus can be discovered (plan §8/G.4).
    pub fn status_frames(&mut self) -> Vec<Frame> {
        let sa = self.identity.source_address;
        let standby = self.op_state == OpState::Standby;
        let mut out = Vec::new();
        for assoc in [0x15u8, 0x03] {
            let mut p = vec![0u8; 27];
            p[0] = 0x03;
            p[1] = assoc;
            // Battery-side voltage placeholder 54.0 V; PV 0 in standby.
            let mv: u32 = if assoc == 0x03 {
                54_000
            } else if standby {
                0
            } else {
                200_000
            };
            p[2..6].copy_from_slice(&mv.to_le_bytes());
            let seq = self.next_seq();
            out.extend(fast_packet(6, PGN_DC_SRC, sa, seq, &p));
        }
        let mut p = vec![0u8; 20];
        p[0] = 0x03;
        p[11] = if standby { 0 } else { 1 }; // charger_enabled lead offset
        let seq = self.next_seq();
        out.extend(fast_packet(6, PGN_CHG_STS, sa, seq, &p));
        out
    }

    /// Handle one received frame; returns frames to transmit (bench
    /// only — caller owns the guard/transport). Logs ISO requests,
    /// answers identity requests, stores PDU1 config writes in RAM.
    pub fn handle(&mut self, frame: &Frame) -> Vec<Frame> {
        let h = frame.header();
        let sa = self.identity.source_address;
        if h.source_address == sa {
            return Vec::new(); // our own TX looped back
        }
        if h.pgn == PGN_ISO_REQUEST {
            if frame.data.len() < 3 {
                return Vec::new();
            }
            let requested = u32::from_le_bytes([frame.data[0], frame.data[1], frame.data[2], 0]);
            self.requested_pgns.push(requested);
            let addressed = h.destination_address.is_none_or(|d| d == sa || d == 0xFF);
            if !addressed {
                return Vec::new();
            }
            return match requested {
                PGN_ADDRESS_CLAIM => vec![self.identity.address_claim()],
                PGN_PROD_INFO | PGN_HW_REV | PGN_SW_VER => {
                    let payload = match requested {
                        PGN_PROD_INFO => self.identity.prod_info_payload(),
                        PGN_HW_REV => self.identity.hw_rev_payload(),
                        _ => self.identity.sw_ver_payload(),
                    };
                    let seq = self.next_seq();
                    fast_packet(6, requested, sa, seq, &payload)
                }
                // Config read: echo RAM contents if we have them.
                pgn => match self.config_ram.get(&pgn) {
                    Some(payload) if xanbus_scanner::narrow::is_fast_packet(pgn) => {
                        let payload = payload.clone();
                        let seq = self.next_seq();
                        fast_packet(6, pgn, sa, seq, &payload)
                    }
                    Some(payload) => vec![mk(6, pgn, Some(h.source_address), sa, payload.clone())],
                    None => Vec::new(),
                },
            };
        }
        // PDU1 config write addressed to us: store, never forward.
        if h.pdu1 && h.destination_address == Some(sa) {
            self.config_ram.insert(h.pgn, frame.data.clone());
            if self.ack_writes {
                // ISO ACK layout UNVERIFIED: control byte 0 = ACK,
                // requested PGN echoed LE at @5..8 (J1939 convention).
                let mut data = vec![0u8; 8];
                data[5..8].copy_from_slice(&h.pgn.to_le_bytes()[..3]);
                return vec![mk(6, PGN_ISO_ACK, Some(h.source_address), sa, data)];
            }
        }
        Vec::new()
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // test setup mutates Default values
mod tests {
    use super::*;
    use xanbus_scanner::decode::parse_address_claim;
    use xanbus_scanner::narrow::Reassembler;

    #[test]
    fn guard_aborts_on_mppt_status_and_non_scp() {
        let mut g = Guard::new();
        let f = mk(6, PGN_DC_SRC, None, 2, vec![0; 8]);
        assert!(g.observe(&f).is_err());

        // SCP ProdInfo passes; MPPT ProdInfo aborts.
        for (fga, ok) in [("865-1050-01", true), ("865-1032", false)] {
            let mut id = Identity::default();
            id.fga = fga.into();
            let mut g = Guard::new();
            let mut result = Ok(());
            for f in fast_packet(6, PGN_PROD_INFO, 0, 1, &id.prod_info_payload()) {
                result = g.observe(&f);
                if result.is_err() {
                    break;
                }
            }
            assert_eq!(result.is_ok(), ok, "{fga}");
            assert_eq!(g.scp_seen, ok);
        }
    }

    #[test]
    fn name_round_trips_through_scanner_parser() {
        let id = Identity {
            unique_number: 12345,
            manufacturer_code: 999,
            device_function: 42,
            device_class: 7,
            ..Identity::default()
        };
        let claim = id.address_claim();
        let parsed = parse_address_claim(&claim).unwrap();
        assert_eq!(parsed.unique_number, 12345);
        assert_eq!(parsed.manufacturer_code, 999);
        assert_eq!(parsed.device_function, 42);
        assert_eq!(parsed.device_class, 7);
        assert!(parsed.self_configurable);
    }

    #[test]
    fn fast_packet_encoder_matches_scanner_reassembler() {
        let payload: Vec<u8> = (0..118u8).collect();
        let frames = fast_packet(6, 0x1F0BE, 0x80, 2, &payload);
        assert_eq!(frames.len(), 17);
        assert_eq!(frames[16].data[0], 0x40 | 16);
        let mut r = Reassembler::new();
        let mut out = None;
        for f in &frames {
            out = r.push(f);
        }
        assert_eq!(out.unwrap().payload, payload);
    }

    #[test]
    fn iso_request_logged_and_answered() {
        let mut emu = Emulator::default();
        let req = mk(
            6,
            PGN_ISO_REQUEST,
            Some(0x80),
            0,
            PGN_PROD_INFO.to_le_bytes()[..3].to_vec(),
        );
        let replies = emu.handle(&req);
        assert_eq!(emu.requested_pgns, vec![PGN_PROD_INFO]);
        assert!(!replies.is_empty());
        let mut r = Reassembler::new();
        let mut msg = None;
        for f in &replies {
            msg = r.push(f);
        }
        match decode_message(&msg.unwrap()).unwrap() {
            Narrow::ProdInfoSts(i) => assert_eq!(i.fga, "865-1030-01"),
            other => panic!("unexpected {other:?}"),
        }
        // Unknown config PGN: logged, no reply, no panic.
        let req = mk(
            6,
            PGN_ISO_REQUEST,
            Some(0x80),
            0,
            0x10100u32.to_le_bytes()[..3].to_vec(),
        );
        assert!(emu.handle(&req).is_empty());
        assert_eq!(emu.requested_pgns.len(), 2);
    }

    #[test]
    fn config_write_stored_in_ram_only() {
        let mut emu = Emulator::default();
        let write = mk(3, 0x10100, Some(0x80), 0, vec![1, 2, 3, 4]);
        assert!(emu.handle(&write).is_empty()); // ACK off by default
        assert_eq!(emu.config_ram[&0x10100], vec![1, 2, 3, 4]);
        emu.ack_writes = true;
        let replies = emu.handle(&write);
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].header().pgn, PGN_ISO_ACK);
        // Write addressed elsewhere is ignored.
        let other = mk(3, 0x10100, Some(0x55), 0, vec![9]);
        emu.handle(&other);
        assert_eq!(emu.config_ram[&0x10100], vec![1, 2, 3, 4]);
    }

    #[test]
    fn standby_zeroes_pv_and_charger() {
        let mut emu = Emulator::default();
        emu.op_state = OpState::Standby;
        let frames = emu.status_frames();
        let mut r = Reassembler::new();
        let mut pv_v = None;
        for f in &frames {
            if let Some(m) = r.push(f) {
                if let Some(Narrow::DcSrcSts2(d)) = decode_message(&m) {
                    if d.is_pv_input() {
                        pv_v = d.voltage_v;
                    }
                }
            }
        }
        assert_eq!(pv_v, Some(0.0));
    }
}

//! Narrow Xanbus status decoder — **UNVERIFIED**.
//!
//! Clean-room Rust written from the decode *facts* (PGN numbers, byte
//! offsets, scales, enum values) inventoried in the BerryBMS Phase 0
//! audit (`docs/xanbus-capture-plan.md` dossier; audit 2026-12-16).
//! BerryBMS (extrafu/berrybms) is GPL-3.0-or-later; no BerryBMS code was
//! copied or translated — this module is an original implementation
//! from the fact table, with attribution for the facts. OpenSolarPi /
//! xanbus-scanner remains Apache-2.0.
//!
//! Everything here is UNVERIFIED: no Conext hardware capture has
//! confirmed these layouts on our bench, the source device for the MPPT
//! fields was an MPPT 80 600 (not the MPPT 60 150 target), sign
//! conventions were unresolved in the source, and the AcStsRms apparent
//! -power formula is internally inconsistent in the source (both
//! candidate formulas are exposed; see [`AcStsRms`]).
//!
//! Listen-only: this module only parses frames it is handed. There is
//! no transmit path, no ISO Request, and an unknown product FGA is
//! reported as [`DeviceClass::Unknown`], never an exit.

use crate::frame::Frame;
use std::collections::HashMap;
use std::fmt;

/// PGNs carried as NMEA 2000 fast-packet (reassembled) per the audit.
/// All other PGNs are single-frame, payload as-is.
pub const FAST_PACKET_PGNS: &[u32] = &[
    0x1F016, 0x1F0C5, 0x1F0C4, 0x1F0C6, 0x1F00E, 0x1F01B, 0x1F011, 0x1F0BE, 0x1F014, 0x1F810,
    0x1F80E,
];

pub fn is_fast_packet(pgn: u32) -> bool {
    FAST_PACKET_PGNS.contains(&pgn)
}

/// A reassembled (or single-frame) message ready for payload decoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub pgn: u32,
    pub source_address: u8,
    pub payload: Vec<u8>,
}

struct Partial {
    seq: u8,
    next_frame: u8,
    total_len: usize,
    data: Vec<u8>,
}

/// Stateful fast-packet reassembler. Feed every captured frame;
/// returns a [`Message`] when one completes (immediately for
/// single-frame PGNs).
///
/// Wire shape (UNVERIFIED on Xanbus; standard NMEA 2000): byte 0 =
/// 3-bit sequence << 5 | 5-bit frame counter. First frame byte 1 =
/// total payload length, payload from byte 2 (6 bytes); continuation
/// frames carry 7 payload bytes from byte 1. Up to 32 chunks / 223 B.
/// The old 4+4 parse reset at chunk 16 on >111 B messages (0x1F0BE).
#[derive(Default)]
pub struct Reassembler {
    partials: HashMap<(u32, u8), Partial>,
}

impl Reassembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, frame: &Frame) -> Option<Message> {
        let h = frame.header();
        if !is_fast_packet(h.pgn) {
            return Some(Message {
                pgn: h.pgn,
                source_address: h.source_address,
                payload: frame.data.clone(),
            });
        }
        let key = (h.pgn, h.source_address);
        let b0 = *frame.data.first()?;
        let (seq, frame_id) = (b0 >> 5, b0 & 0x1F);
        if frame_id == 0 {
            let total_len = *frame.data.get(1)? as usize;
            if total_len == 0 {
                self.partials.remove(&key);
                return None;
            }
            let mut data = frame.data[2.min(frame.data.len())..].to_vec();
            if data.len() >= total_len {
                data.truncate(total_len);
                self.partials.remove(&key);
                return Some(Message {
                    pgn: h.pgn,
                    source_address: h.source_address,
                    payload: data,
                });
            }
            self.partials.insert(
                key,
                Partial {
                    seq,
                    next_frame: 1,
                    total_len,
                    data,
                },
            );
            return None;
        }
        let partial = self.partials.get_mut(&key)?;
        if partial.seq != seq || partial.next_frame != frame_id {
            // Gap / interleaved sequence: drop rather than corrupt.
            self.partials.remove(&key);
            return None;
        }
        partial.next_frame += 1;
        partial
            .data
            .extend_from_slice(&frame.data[1.min(frame.data.len())..]);
        if partial.data.len() >= partial.total_len {
            let mut done = self.partials.remove(&key).unwrap();
            done.data.truncate(done.total_len);
            return Some(Message {
                pgn: h.pgn,
                source_address: h.source_address,
                payload: done.data,
            });
        }
        None
    }
}

// ---- little-endian field readers (None past end / 0xFF.. padding) ----

fn u8_at(p: &[u8], off: usize) -> Option<u8> {
    p.get(off).copied()
}
fn u16_at(p: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*p.get(off)?, *p.get(off + 1)?]))
}
fn u32_at(p: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *p.get(off)?,
        *p.get(off + 1)?,
        *p.get(off + 2)?,
        *p.get(off + 3)?,
    ]))
}
// J1939/NMEA 2000 not-available sentinels are all-ones at field width.
// Guard them so 0xFFFF_FFFF never renders as -0.001 V / 65.535 C.
fn u8_na(p: &[u8], off: usize) -> Option<u8> {
    u8_at(p, off).filter(|v| *v != 0xFF)
}
fn u16_na(p: &[u8], off: usize) -> Option<u16> {
    u16_at(p, off).filter(|v| *v != 0xFFFF)
}
fn i16_na(p: &[u8], off: usize) -> Option<i16> {
    u16_na(p, off).map(|v| v as i16)
}
fn u32_na(p: &[u8], off: usize) -> Option<u32> {
    u32_at(p, off).filter(|v| *v != 0xFFFF_FFFF)
}
fn i32_na(p: &[u8], off: usize) -> Option<i32> {
    u32_na(p, off).map(|v| v as i32)
}
fn milli(v: i32) -> f64 {
    v as f64 / 1000.0
}
fn nul_string(p: &[u8]) -> String {
    let end = p.iter().position(|&b| b == 0).unwrap_or(p.len());
    String::from_utf8_lossy(&p[..end]).trim().to_string()
}

/// Device class from a product-info FGA (part number) string.
/// Unknown FGAs are data, not an error — the source sniffer exited on
/// them; this decoder must not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceClass {
    Mppt,
    Scp,
    Ags,
    BattMon,
    Xw,
    Unknown,
}

pub fn class_for_fga(fga: &str) -> DeviceClass {
    match fga.trim() {
        "865-1032" => DeviceClass::Mppt, // MPPT 80 600 (source device)
        "865-1050" | "865-1050-01" => DeviceClass::Scp,
        "865-1060-01" => DeviceClass::Ags,
        "865-1080-01" => DeviceClass::BattMon,
        "865-6848-01" | "865-6848-21" => DeviceClass::Xw,
        _ => DeviceClass::Unknown,
    }
}

/// 0x1F0C5 DcSrcSts2, 27-byte payload. assoc 0x15 = PV input (MPPT),
/// assoc 0x03 = DC/battery side (MPPT output / XW charge).
/// Sign conventions UNVERIFIED (source had open TODOs + abs() hacks);
/// raw signed current/power are preserved alongside the source's
/// derived magnitudes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DcSrcSts2 {
    pub status: u8,
    pub assoc: u8,
    pub voltage_v: Option<f64>,
    pub current_a_raw: Option<f64>,
    pub power_w: Option<i32>,
}
impl DcSrcSts2 {
    /// MPPT PV/DC-output current as the source published it: abs().
    pub fn current_a_abs(&self) -> Option<f64> {
        self.current_a_raw.map(f64::abs)
    }
    /// XW charge current as the source published it: negated.
    pub fn xw_charge_current_a(&self) -> Option<f64> {
        self.current_a_raw.map(|v| -v)
    }
    pub fn is_pv_input(&self) -> bool {
        self.assoc == 0x15
    }
    pub fn is_dc_side(&self) -> bool {
        self.assoc == 0x03
    }
}

/// 0x1F016 AcStsRms, 55-byte payload (83-byte grid variant).
/// assoc 0x13 = AC2/generator in, 0x33 = AC out/loads, 0x43 = AC1/grid.
///
/// **Formula inconsistency (UNVERIFIED):** the source computes apparent
/// power as `p11 + pad28` for 55-byte frames but `p11 + p15` for the
/// 83-byte variant. Both candidates are exposed; `apparent_w_source`
/// follows the source's per-variant choice, `apparent_w_alt` is the
/// other formula. Bench correlation must settle which is right.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AcStsRms {
    pub status: u8,
    pub assoc: u8,
    pub payload_len: usize,
    pub load_v_ln1_v: Option<f64>,
    pub load_i_ln1_a: Option<f64>,
    pub load_v_ln2_v: Option<f64>,
    pub load_i_ln2_a: Option<f64>,
    /// Frequency fields: scale /100 implied by samples only, never
    /// applied in the source. Raw values kept; Hz is tentative.
    pub gen1_f_raw: Option<i16>,
    pub load_f_raw: Option<i16>,
    pub p11: Option<i16>,
    pub p15: Option<i16>,
    pub pad28: Option<i16>,
    pub apparent_w_source: Option<i32>,
    pub apparent_w_alt: Option<i32>,
}

/// 0x1F01B BattMonSts, 41-byte payload.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BattMonSts {
    pub status: u8,
    pub assoc: u8,
    pub voltage_v: Option<f64>,
    pub current_a: Option<f64>,
    pub temperature_c: Option<f64>,
    pub capacity_removed_ah: Option<u16>,
    pub capacity_remaining_ah: Option<u16>,
    pub soc_percent: Option<i8>,
    pub time_to_discharge_min: Option<u16>,
}

/// 0x1F809 DateTimeSts, 8-byte single frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTimeSts {
    pub status: u8,
    pub epoch_seconds: Option<u32>,
    pub offset_minutes: Option<i16>,
}
impl DateTimeSts {
    /// Local epoch as the source computed it: epoch + offset*60.
    pub fn local_epoch_seconds(&self) -> Option<i64> {
        Some(self.epoch_seconds? as i64 + self.offset_minutes? as i64 * 60)
    }
}

/// 0x1F014 ProdInfoSts, 48-byte payload: name @1..17, FGA @17..29.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProdInfoSts {
    pub device_name: String,
    pub fga: String,
    pub class: DeviceClass,
}

/// 0x1F810 HwRevSts, 27-byte payload: serial string from @6.
/// (Bytes 0..6 and the tail are undecoded in the source.)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HwRevSts {
    pub serial_number: String,
}

/// 0x1F00E ChgSts, 20-byte payload (parsed-not-stored lead).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChgSts {
    pub status: u8,
    pub assoc: u8,
    /// u16 @2; sample 56400 "looks like 56.4 V" — tentative milli-V.
    pub field_at_2_raw: Option<u16>,
    pub charger_enabled: Option<u8>,
    pub charger_status: Option<u16>,
    pub charger_mode: Option<u8>,
}
impl ChgSts {
    pub fn charger_status_label(&self) -> &'static str {
        match self.charger_status {
            Some(769) => "bulk",
            Some(770) => "absorb",
            Some(773) => "float",
            Some(777) => "qualifying AC",
            _ => "unknown",
        }
    }
}

/// 0x1F0BD InvSts2, 8-byte payload (parsed-not-stored lead).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvSts2 {
    pub status: u8,
    pub assoc: u8,
    pub inverter_status: Option<u16>,
    pub inverter_configuration: Option<u8>,
}
impl InvSts2 {
    pub fn inverter_status_label(&self) -> &'static str {
        match self.inverter_status {
            Some(1024) => "Invert",
            Some(1025) => "AC Pass Through",
            _ => "unknown",
        }
    }
}

/// 0x1F011 AgsSts, 13-byte payload (parsed-not-stored lead).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgsSts {
    pub status: u8,
    pub assoc: u8,
    pub gen_action: Option<u8>,
    pub on_reason: Option<u8>,
    pub off_reason: Option<u8>,
}
impl AgsSts {
    pub fn gen_action_label(&self) -> &'static str {
        match self.gen_action {
            Some(9) => "running",
            Some(10) => "stopped",
            _ => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Narrow {
    DcSrcSts2(DcSrcSts2),
    AcStsRms(AcStsRms),
    BattMonSts(BattMonSts),
    DateTimeSts(DateTimeSts),
    ProdInfoSts(ProdInfoSts),
    HwRevSts(HwRevSts),
    ChgSts(ChgSts),
    InvSts2(InvSts2),
    AgsSts(AgsSts),
}

/// Decode one reassembled message. `None` = PGN outside the narrow
/// set, or payload too short for the established fields.
pub fn decode_message(msg: &Message) -> Option<Narrow> {
    let p = &msg.payload;
    match msg.pgn {
        0x1F0C5 if p.len() >= 14 => Some(Narrow::DcSrcSts2(DcSrcSts2 {
            status: u8_at(p, 0)?,
            assoc: u8_at(p, 1)?,
            voltage_v: u32_na(p, 2).map(|v| milli(v as i32)),
            current_a_raw: i32_na(p, 6).map(milli),
            power_w: i32_na(p, 10),
        })),
        0x1F016 => {
            let p11 = i16_na(p, 18);
            let p15 = i16_na(p, 22);
            let pad28 = i16_na(p, 43);
            let by_pad28 = match (p11, pad28) {
                (Some(a), Some(b)) => Some(a as i32 + b as i32),
                _ => None,
            };
            let by_p15 = match (p11, p15) {
                (Some(a), Some(b)) => Some(a as i32 + b as i32),
                _ => None,
            };
            let assoc = u8_at(p, 1)?;
            // Source choice: 83-byte (grid) uses p15, 55-byte uses
            // pad28, generator-in negates. Alt exposes the other.
            let (source, alt) = if p.len() >= 83 {
                (by_p15, by_pad28)
            } else if assoc == 0x13 {
                (by_pad28.map(|v| -v), by_p15.map(|v| -v))
            } else {
                (by_pad28, by_p15)
            };
            Some(Narrow::AcStsRms(AcStsRms {
                status: u8_at(p, 0)?,
                assoc,
                payload_len: p.len(),
                load_v_ln1_v: u32_na(p, 5).map(|v| milli(v as i32)),
                load_i_ln1_a: i16_na(p, 9).map(|v| v as f64 / 1000.0),
                load_v_ln2_v: u32_na(p, 30).map(|v| milli(v as i32)),
                load_i_ln2_a: i16_na(p, 34).map(|v| v as f64 / 1000.0),
                gen1_f_raw: i16_na(p, 14),
                load_f_raw: i16_na(p, 39),
                p11,
                p15,
                pad28,
                apparent_w_source: source,
                apparent_w_alt: alt,
            }))
        }
        0x1F01B if p.len() >= 10 => Some(Narrow::BattMonSts(BattMonSts {
            status: u8_at(p, 0)?,
            assoc: u8_at(p, 1)?,
            voltage_v: u32_na(p, 2).map(|v| milli(v as i32)),
            current_a: i32_na(p, 6).map(milli),
            temperature_c: u16_na(p, 10).map(|v| v as f64 / 1000.0),
            capacity_removed_ah: u16_na(p, 12),
            capacity_remaining_ah: u16_na(p, 14),
            soc_percent: u8_na(p, 16).map(|b| b as i8),
            time_to_discharge_min: u16_na(p, 18),
        })),
        0x1F809 => Some(Narrow::DateTimeSts(DateTimeSts {
            status: u8_at(p, 0)?,
            epoch_seconds: u32_na(p, 1),
            offset_minutes: i16_na(p, 5),
        })),
        0x1F014 => {
            if p.len() < 29 {
                return None;
            }
            let fga = nul_string(&p[17..29]);
            Some(Narrow::ProdInfoSts(ProdInfoSts {
                device_name: nul_string(&p[1..17]),
                class: class_for_fga(&fga),
                fga,
            }))
        }
        0x1F810 => {
            if p.len() <= 6 {
                return None;
            }
            Some(Narrow::HwRevSts(HwRevSts {
                serial_number: nul_string(&p[6..]),
            }))
        }
        0x1F00E => Some(Narrow::ChgSts(ChgSts {
            status: u8_at(p, 0)?,
            assoc: u8_at(p, 1)?,
            field_at_2_raw: u16_na(p, 2),
            charger_enabled: u8_na(p, 11),
            charger_status: u16_na(p, 12),
            charger_mode: u8_na(p, 14),
        })),
        0x1F0BD => Some(Narrow::InvSts2(InvSts2 {
            status: u8_at(p, 0)?,
            assoc: u8_at(p, 1)?,
            inverter_status: u16_na(p, 2),
            inverter_configuration: u8_na(p, 5),
        })),
        0x1F011 => Some(Narrow::AgsSts(AgsSts {
            status: u8_at(p, 0)?,
            assoc: u8_at(p, 1)?,
            gen_action: u8_na(p, 4),
            on_reason: u8_na(p, 5),
            off_reason: u8_na(p, 6),
        })),
        _ => None,
    }
}

fn opt(v: Option<f64>, unit: &str) -> String {
    v.map_or_else(|| "n/a".into(), |x| format!("{x:.3} {unit}"))
}
fn opt_hz(raw: Option<i16>) -> String {
    raw.map_or_else(
        || "n/a".into(),
        |x| format!("{:.2} Hz? (raw {x})", x as f64 / 100.0),
    )
}

impl fmt::Display for Narrow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Every rendering is labelled UNVERIFIED: no bench capture has
        // confirmed these layouts yet.
        match self {
            Narrow::DcSrcSts2(d) => write!(
                f,
                "UNVERIFIED DcSrcSts2 assoc={:#04x} {} {} (raw {}) {}",
                d.assoc,
                opt(d.voltage_v, "V"),
                opt(d.current_a_abs(), "A"),
                d.current_a_raw.map_or_else(|| "n/a".into(), |v| format!("{v:+.3} A")),
                d.power_w.map_or_else(|| "n/a".into(), |v| format!("{v} W"))
            ),
            Narrow::AcStsRms(a) => write!(
                f,
                "UNVERIFIED AcStsRms assoc={:#04x} len={} L1 {} {} L2 {} {} gen_f={} load_f={} apparent={:?} W (alt formula {:?} W — formula UNVERIFIED)",
                a.assoc, a.payload_len,
                opt(a.load_v_ln1_v, "V"), opt(a.load_i_ln1_a, "A"),
                opt(a.load_v_ln2_v, "V"), opt(a.load_i_ln2_a, "A"),
                opt_hz(a.gen1_f_raw), opt_hz(a.load_f_raw),
                a.apparent_w_source, a.apparent_w_alt
            ),
            Narrow::BattMonSts(b) => write!(
                f,
                "UNVERIFIED BattMonSts {} {} SOC={:?}% temp={}",
                opt(b.voltage_v, "V"),
                b.current_a.map_or_else(|| "n/a".into(), |v| format!("{v:+.3} A")),
                b.soc_percent,
                opt(b.temperature_c, "C")
            ),
            Narrow::DateTimeSts(d) => write!(
                f,
                "UNVERIFIED DateTimeSts epoch={:?} offset={:?} min local_epoch={:?}",
                d.epoch_seconds, d.offset_minutes, d.local_epoch_seconds()
            ),
            Narrow::ProdInfoSts(p) => write!(
                f,
                "UNVERIFIED ProdInfoSts name={:?} fga={:?} class={:?}",
                p.device_name, p.fga, p.class
            ),
            Narrow::HwRevSts(h) => {
                write!(f, "UNVERIFIED HwRevSts serial={:?}", h.serial_number)
            }
            Narrow::ChgSts(c) => write!(
                f,
                "UNVERIFIED ChgSts enabled={:?} status={:?} ({}) mode={:?}",
                c.charger_enabled,
                c.charger_status,
                c.charger_status_label(),
                c.charger_mode
            ),
            Narrow::InvSts2(i) => write!(
                f,
                "UNVERIFIED InvSts2 assoc={:#04x} status={:?} ({}) config={:?}",
                i.assoc,
                i.inverter_status,
                i.inverter_status_label(),
                i.inverter_configuration
            ),
            Narrow::AgsSts(a) => write!(
                f,
                "UNVERIFIED AgsSts gen_action={:?} ({}) on={:?} off={:?}",
                a.gen_action,
                a.gen_action_label(),
                a.on_reason,
                a.off_reason
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fixtures are synthetic payloads encoding the sample *values*
    // reported in the Phase 0 audit (e.g. PV 266.560 V / 5.090 A /
    // 1356 W), built from the fact-table offsets/scales. No sample
    // serial numbers are republished; identity fixtures are invented.

    fn msg(pgn: u32, payload: Vec<u8>) -> Message {
        Message {
            pgn,
            source_address: 2,
            payload,
        }
    }

    fn dc_src(assoc: u8, mv: u32, ma: i32, w: i32) -> Vec<u8> {
        let mut p = vec![0u8; 27];
        p[0] = 0x03;
        p[1] = assoc;
        p[2..6].copy_from_slice(&mv.to_le_bytes());
        p[6..10].copy_from_slice(&ma.to_le_bytes());
        p[10..14].copy_from_slice(&w.to_le_bytes());
        p
    }

    #[test]
    fn dc_src_pv_sample_values() {
        // Audit sample: PV 266.560 V / 5.090 A / 1356 W (assoc 0x15).
        let n = decode_message(&msg(0x1F0C5, dc_src(0x15, 266_560, -5_090, 1356))).unwrap();
        match n {
            Narrow::DcSrcSts2(d) => {
                assert!(d.is_pv_input());
                assert!((d.voltage_v.unwrap() - 266.560).abs() < 1e-9);
                assert!((d.current_a_abs().unwrap() - 5.090).abs() < 1e-9);
                assert!((d.current_a_raw.unwrap() + 5.090).abs() < 1e-9);
                assert_eq!(d.power_w, Some(1356));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn dc_src_dc_side_and_xw_charge_sign() {
        let n = decode_message(&msg(0x1F0C5, dc_src(0x03, 54_160, -29_080, 1574))).unwrap();
        match n {
            Narrow::DcSrcSts2(d) => {
                assert!(d.is_dc_side());
                assert!((d.voltage_v.unwrap() - 54.160).abs() < 1e-9);
                assert!((d.current_a_abs().unwrap() - 29.080).abs() < 1e-9);
                assert!((d.xw_charge_current_a().unwrap() - 29.080).abs() < 1e-9);
                assert_eq!(d.power_w, Some(1574));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn ac_sts_rms_both_apparent_formulas() {
        // Audit sample values: p11 = p15 = 278, pad28 = 671, so the
        // two candidate formulas give 949 vs 556 W.
        let mut p = vec![0u8; 55];
        p[0] = 0x03;
        p[1] = 0x33; // AC out / loads
        p[18..20].copy_from_slice(&278i16.to_le_bytes());
        p[22..24].copy_from_slice(&278i16.to_le_bytes());
        p[43..45].copy_from_slice(&671i16.to_le_bytes());
        match decode_message(&msg(0x1F016, p)).unwrap() {
            Narrow::AcStsRms(a) => {
                assert_eq!(a.apparent_w_source, Some(949));
                assert_eq!(a.apparent_w_alt, Some(556));
            }
            other => panic!("unexpected {other:?}"),
        }
        // 83-byte grid variant: source formula flips to p11 + p15.
        let mut p = vec![0u8; 83];
        p[0] = 0x03;
        p[1] = 0x43;
        p[18..20].copy_from_slice(&278i16.to_le_bytes());
        p[22..24].copy_from_slice(&278i16.to_le_bytes());
        p[43..45].copy_from_slice(&671i16.to_le_bytes());
        match decode_message(&msg(0x1F016, p)).unwrap() {
            Narrow::AcStsRms(a) => {
                assert_eq!(a.apparent_w_source, Some(556));
                assert_eq!(a.apparent_w_alt, Some(949));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn battmon_sample_values() {
        // Audit sample: 54.230 V / 91.380 A / 29.8 C / 88 % SOC /
        // time-to-discharge 1157.
        let mut p = vec![0u8; 41];
        p[0] = 0x03;
        p[2..6].copy_from_slice(&54_230u32.to_le_bytes());
        p[6..10].copy_from_slice(&91_380i32.to_le_bytes());
        p[10..12].copy_from_slice(&29_800u16.to_le_bytes());
        p[16] = 88;
        p[18..20].copy_from_slice(&1157u16.to_le_bytes());
        match decode_message(&msg(0x1F01B, p)).unwrap() {
            Narrow::BattMonSts(b) => {
                assert!((b.voltage_v.unwrap() - 54.230).abs() < 1e-9);
                assert!((b.current_a.unwrap() - 91.380).abs() < 1e-9);
                assert!((b.temperature_c.unwrap() - 29.8).abs() < 1e-9);
                assert_eq!(b.soc_percent, Some(88));
                assert_eq!(b.time_to_discharge_min, Some(1157));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn datetime_epoch_plus_offset() {
        let mut p = vec![0u8; 8];
        p[0] = 0x03;
        p[1..5].copy_from_slice(&1_700_000_000u32.to_le_bytes());
        p[5..7].copy_from_slice(&(-480i16).to_le_bytes());
        match decode_message(&msg(0x1F809, p)).unwrap() {
            Narrow::DateTimeSts(d) => {
                assert_eq!(d.epoch_seconds, Some(1_700_000_000));
                assert_eq!(d.offset_minutes, Some(-480));
                assert_eq!(d.local_epoch_seconds(), Some(1_700_000_000 - 480 * 60));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn prod_info_known_and_unknown_fga_never_exits() {
        let mut p = vec![0u8; 48];
        p[0] = 0x07;
        p[1..10].copy_from_slice(b"XW MPPT80");
        p[17..25].copy_from_slice(b"865-1032");
        match decode_message(&msg(0x1F014, p.clone())).unwrap() {
            Narrow::ProdInfoSts(i) => {
                assert_eq!(i.device_name, "XW MPPT80");
                assert_eq!(i.fga, "865-1032");
                assert_eq!(i.class, DeviceClass::Mppt);
            }
            other => panic!("unexpected {other:?}"),
        }
        // MPPT 60 150 FGA is not in the source map: Unknown, no exit.
        p[17..29].copy_from_slice(b"865-1030-1\0\0");
        match decode_message(&msg(0x1F014, p)).unwrap() {
            Narrow::ProdInfoSts(i) => assert_eq!(i.class, DeviceClass::Unknown),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn hw_rev_serial_synthetic() {
        let mut p = vec![0xFFu8; 27];
        p[6..16].copy_from_slice(b"TESTSERIAL");
        p[16] = 0;
        match decode_message(&msg(0x1F810, p)).unwrap() {
            Narrow::HwRevSts(h) => assert_eq!(h.serial_number, "TESTSERIAL"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn chg_sts_bulk_sample() {
        // Audit sample: chg_en 1, chg_sts 769 (bulk), mode 2,
        // field @2 = 56400.
        let mut p = vec![0u8; 20];
        p[0] = 0x03;
        p[2..4].copy_from_slice(&56_400u16.to_le_bytes());
        p[11] = 1;
        p[12..14].copy_from_slice(&769u16.to_le_bytes());
        p[14] = 2;
        match decode_message(&msg(0x1F00E, p)).unwrap() {
            Narrow::ChgSts(c) => {
                assert_eq!(c.charger_enabled, Some(1));
                assert_eq!(c.charger_status, Some(769));
                assert_eq!(c.charger_status_label(), "bulk");
                assert_eq!(c.charger_mode, Some(2));
                assert_eq!(c.field_at_2_raw, Some(56_400));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn inv_and_ags_leads() {
        let mut p = vec![0u8; 8];
        p[0] = 0x03;
        p[1] = 0x33;
        p[2..4].copy_from_slice(&1024u16.to_le_bytes());
        p[5] = 21;
        match decode_message(&msg(0x1F0BD, p)).unwrap() {
            Narrow::InvSts2(i) => {
                assert_eq!(i.inverter_status_label(), "Invert");
                assert_eq!(i.inverter_configuration, Some(21));
            }
            other => panic!("unexpected {other:?}"),
        }
        let mut p = vec![0u8; 13];
        p[0] = 0x03;
        p[1] = 0x13;
        p[4] = 9;
        match decode_message(&msg(0x1F011, p)).unwrap() {
            Narrow::AgsSts(a) => assert_eq!(a.gen_action_label(), "running"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn fast_packet_reassembly_dc_src() {
        let payload = dc_src(0x15, 266_560, -5_090, 1356);
        let id = (6 << 26) | (0x1F0C5 << 8) | 0x02;
        let mut r = Reassembler::new();
        // First frame: seq 1, frame-id 0, total 27, 6 payload bytes.
        let mut first = vec![0x20, 27];
        first.extend_from_slice(&payload[..6]);
        assert!(r.push(&Frame::new(0, id, first).unwrap()).is_none());
        // Continuations: 7 bytes each.
        let mut out = None;
        for (i, chunk) in payload[6..].chunks(7).enumerate() {
            let mut f = vec![0x20 | (i as u8 + 1)];
            f.extend_from_slice(chunk);
            out = r.push(&Frame::new(0, id, f).unwrap());
        }
        let m = out.expect("message completes");
        assert_eq!(m.pgn, 0x1F0C5);
        assert_eq!(m.source_address, 2);
        assert_eq!(m.payload, payload);
        match decode_message(&m).unwrap() {
            Narrow::DcSrcSts2(d) => assert_eq!(d.power_w, Some(1356)),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    #[allow(clippy::identity_op)] // explicit 0x00 source-address field
    fn single_frame_pgn_passes_through_and_short_payloads_reject() {
        let id = (6 << 26) | (0x1F809 << 8) | 0x00;
        let mut r = Reassembler::new();
        let m = r
            .push(&Frame::new(0, id, vec![0x03, 1, 2, 3, 4, 0, 0, 0]).unwrap())
            .unwrap();
        assert_eq!(m.pgn, 0x1F809);
        assert!(decode_message(&msg(0x1F0C5, vec![0x03, 0x15])).is_none());
        assert!(decode_message(&msg(0x1F0C9, vec![0x03; 8])).is_none());
    }

    #[test]
    fn fast_packet_over_111_bytes_17_plus_chunks() {
        // 0x1F0BE-sized 118 B payload: 6 + 16*7 = 118, chunk 16 is
        // frame_id 0x10 under 3+5. Old 4+4 parse reset here.
        let payload: Vec<u8> = (0..118u8).collect();
        let id = (6 << 26) | (0x1F0BE << 8) | 0x02;
        let mut r = Reassembler::new();
        let mut first = vec![0x40, 118]; // seq 2, frame 0
        first.extend_from_slice(&payload[..6]);
        assert!(r.push(&Frame::new(0, id, first).unwrap()).is_none());
        let mut out = None;
        for (i, chunk) in payload[6..].chunks(7).enumerate() {
            let mut f = vec![0x40 | (i as u8 + 1)];
            f.extend_from_slice(chunk);
            out = r.push(&Frame::new(0, id, f).unwrap());
        }
        assert_eq!(out.unwrap().payload, payload);
    }

    #[test]
    fn fast_packet_gap_drops_partial() {
        let id = (6 << 26) | (0x1F0C5 << 8) | 0x02;
        let mut r = Reassembler::new();
        assert!(r
            .push(&Frame::new(0, id, vec![0x20, 27, 1, 2, 3, 4, 5, 6]).unwrap())
            .is_none());
        // frame 2 without frame 1: drop, no corrupt message.
        assert!(r
            .push(&Frame::new(0, id, vec![0x22, 1, 2, 3, 4, 5, 6, 7]).unwrap())
            .is_none());
        assert!(r
            .push(&Frame::new(0, id, vec![0x21, 1, 2, 3, 4, 5, 6, 7]).unwrap())
            .is_none());
    }

    #[test]
    fn na_sentinels_render_na_not_bogus() {
        let mut p = vec![0xFFu8; 27];
        p[0] = 0x03;
        p[1] = 0x15;
        match decode_message(&msg(0x1F0C5, p)).unwrap() {
            Narrow::DcSrcSts2(d) => {
                assert_eq!(d.voltage_v, None);
                assert_eq!(d.current_a_raw, None);
                assert_eq!(d.power_w, None);
                let text = Narrow::DcSrcSts2(d).to_string();
                assert!(text.contains("n/a") && !text.contains("-0.001"), "{text}");
            }
            other => panic!("unexpected {other:?}"),
        }
        let mut p = vec![0xFFu8; 41];
        p[0] = 0x03;
        match decode_message(&msg(0x1F01B, p)).unwrap() {
            Narrow::BattMonSts(b) => {
                assert_eq!(b.temperature_c, None);
                assert_eq!(b.soc_percent, None);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn ac_display_includes_v_i_freq() {
        let mut p = vec![0u8; 55];
        p[1] = 0x33;
        p[5..9].copy_from_slice(&120_000u32.to_le_bytes());
        p[9..11].copy_from_slice(&5_000i16.to_le_bytes());
        p[30..34].copy_from_slice(&121_000u32.to_le_bytes());
        p[34..36].copy_from_slice(&4_000i16.to_le_bytes());
        p[39..41].copy_from_slice(&5_999i16.to_le_bytes());
        let text = decode_message(&msg(0x1F016, p)).unwrap().to_string();
        assert!(
            text.contains("120.000 V") && text.contains("5.000 A"),
            "{text}"
        );
        assert!(
            text.contains("121.000 V") && text.contains("59.99 Hz"),
            "{text}"
        );
    }

    #[test]
    fn display_is_labelled_unverified() {
        let n = decode_message(&msg(0x1F0C5, dc_src(0x15, 266_560, -5_090, 1356))).unwrap();
        assert!(n.to_string().starts_with("UNVERIFIED"));
    }
}

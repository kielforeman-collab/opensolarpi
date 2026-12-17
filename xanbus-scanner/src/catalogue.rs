//! The 20-PGN catalogue recovered from PDLite (dossier §15).
//!
//! Honesty rule: field *names* and some scaling are established; exact
//! bit offsets are NOT, except for the standard J1939 NAME in the
//! address-claim PGN. Unknown offsets are represented as `None` and the
//! decoder passes those payloads through as named raw hex. Do not fill
//! in offsets from guesswork — they get established by matching the
//! decompiled read order against live captures.

/// One named field inside a PGN payload.
#[derive(Debug, Clone, Copy)]
pub struct FieldDef {
    pub name: &'static str,
    /// Bit offset from payload start, when established. `None` = unknown.
    pub bit_offset: Option<u32>,
    /// Field width in bits, when established.
    pub bit_len: Option<u32>,
    /// Scale to engineering units, when established (e.g. 0.001 = milli).
    pub scale: Option<f64>,
    pub note: &'static str,
}

const fn unknown(name: &'static str) -> FieldDef {
    FieldDef {
        name,
        bit_offset: None,
        bit_len: None,
        scale: None,
        note: "",
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PgnDef {
    pub pgn: u32,
    pub name: &'static str,
    pub fields: &'static [FieldDef],
    /// What is known about the wire layout, verbatim from the dossier.
    pub layout_note: &'static str,
}

macro_rules! fields {
    ($($n:literal),+ $(,)?) => { &[$(unknown($n)),+] };
}

pub const CATALOGUE: &[PgnDef] = &[
    PgnDef {
        pgn: 0xEE00,
        name: "ISO Address Claim",
        fields: &[
            FieldDef { name: "UniqueNumber", bit_offset: Some(0), bit_len: Some(21), scale: None, note: "J1939 NAME" },
            FieldDef { name: "ManufacturerCode", bit_offset: Some(21), bit_len: Some(11), scale: None, note: "J1939 NAME" },
            FieldDef { name: "DeviceInstanceLower", bit_offset: Some(32), bit_len: Some(3), scale: None, note: "J1939 NAME" },
            FieldDef { name: "DeviceInstanceUpper", bit_offset: Some(35), bit_len: Some(5), scale: None, note: "J1939 NAME" },
            FieldDef { name: "DeviceFunction", bit_offset: Some(40), bit_len: Some(8), scale: None, note: "code values per product unknown" },
            FieldDef { name: "Reserved", bit_offset: Some(48), bit_len: Some(1), scale: None, note: "J1939 NAME" },
            FieldDef { name: "DeviceClass", bit_offset: Some(49), bit_len: Some(7), scale: None, note: "code values per product unknown" },
            FieldDef { name: "SystemInstance", bit_offset: Some(56), bit_len: Some(4), scale: None, note: "J1939 NAME" },
            FieldDef { name: "IndustryGroup", bit_offset: Some(60), bit_len: Some(3), scale: None, note: "J1939 NAME" },
            FieldDef { name: "SelfCfgAddr", bit_offset: Some(63), bit_len: Some(1), scale: None, note: "J1939 NAME" },
        ],
        layout_note: "Standard J1939 NAME, 8 bytes, little-endian bit packing.",
    },
    PgnDef { pgn: 0x10100, name: "DC Source Configuration - Under Voltage",
        fields: fields!["DcSrcId","UvLvl","UvLvlMin","UvLvlMax","UvIntvl","UvIntvlMin","UvIntvlMax","EvtId","RefEvtId","ConcurAccCtr"],
        layout_note: "PDU1 config message; offsets unknown." },
    PgnDef { pgn: 0x10200, name: "DC Source Configuration - Over Voltage",
        fields: fields!["DcSrcId","OvLvl","OvLvlMin","OvLvlMax","OvIntvl","OvIntvlMin","OvIntvlMax","EvtId","RefEvtId","ConcurAccCtr"],
        layout_note: "PDU1 config message; same field set as 0x10100; offsets unknown." },
    PgnDef { pgn: 0x1DD00, name: "String Configuration",
        fields: fields!["StringId","CfgType","CharType","Byte","ConcurAccCtr"],
        layout_note: "PDU1; multi-segment transport likely; offsets unknown." },
    PgnDef { pgn: 0x1F003, name: "AC Input Status - RMS",
        fields: fields!["AcSrcId","L1Voltage","L2Voltage","L3Voltage","L1Current","L2Current","L3Current","Freq","RealPwr","ApparentPwr","Quality","BreakerSz"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F006, name: "AC Output Status - RMS",
        fields: fields!["AcSrcId","GridL1Voltage","GridL2Voltage","GridL1Current","GridL2Current","GridRealPwr","GridApparentPwr","L1RealPwrPer","L2RealPwrPer","CurrentPer","Freq","BreakerSz","Waveform","TotalFlag"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F00E, name: "Charger Status",
        fields: fields!["DcSrcId","CtrlV","CtrlI","CtrlIPer","ChgMode","ChgAlgorithm","ChgEnDis","OpState","EqlzPending","EqlzTimeRemain","BattTempSensorPresent"],
        layout_note: "Read sequence starts Int16, UInt8, Int32x0.001, Int32x0.001 (dossier §15); field mapping unconfirmed." },
    PgnDef { pgn: 0x1F00F, name: "Status",
        fields: fields!["CurrentMode","DesiredMode","LastMode","NetworkState","FaultFlags","WarnFlags","FaultChangedFlags","WarnChangedFlags","FaultNewFlags","WarnNewFlags","PerTxEnDis"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F011, name: "AGS Status",
        fields: fields!["AcSrcId","GenState","GenOnReason","GenOffReason","GenSig","OpState","TimeInt"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F01C, name: "User Interface Status",
        fields: fields!["OpState"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F01F, name: "Inverter Statistics - Internal Temperature",
        fields: fields!["TempSensId","TempMax"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F022, name: "Charger Statistics - Internal Temperature",
        fields: fields!["TempSensId","TempMax"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F0BD, name: "Inverter Status (Deux)",
        fields: fields!["AcSrcId","InvMode","OpState","InvEnDis","GridEnDis","SellToGridEnDis","ForceSellEnDis","PeakLoadShavingEnDis","AntiIslandingEnDis","BattTempSensorPresent"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F0BE, name: "Charger Statistics - Battery (Deux)",
        fields: fields!["DcSrcId","VoltageMin","VoltageMax","CurrentMax","PeakPower","Energy","CapacityReturned","FloatTime","LastEqualized","PreviousPeriod","PreviousPeriodCount"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F0BF, name: "AC Transfer Switch Status",
        fields: fields!["XferSwMode","OpState"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F0C4, name: "Battery Status (Deux)",
        fields: fields!["DcSrcId","Voltage","Current","Pwr","Soc","Soh","BattCapPer","BattCapRemain","EnergyRemain","TimeRemain","TimeToFull","Temp","TempSensId","RippleVoltage","NomBattVoltage","BattType"],
        layout_note: "Read sequence: Int16, Int8, Int32x0.001, Int32x0.001, UInt32, UInt32x0.001, Int8, UInt16x0.01, ... milli-unit V/I/W (dossier §15); exact field mapping unconfirmed, multi-segment." },
    PgnDef { pgn: 0x1F0C5, name: "DC Source Status (Deux)",
        fields: fields!["DcSrcId","Voltage","Current","Pwr","RippleVoltage","DeratingReason"],
        layout_note: "Read sequence: Int8x3, Int32x0.001, Int32x0.001, Int32, bit fields, UInt16 (dossier §15); mapping unconfirmed." },
    PgnDef { pgn: 0x1F0C6, name: "Secondary Power Supply Status",
        fields: fields!["OutputId","Voltage","Current","OpState","OnReason","OffReason"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F0C9, name: "Maximum Power Point Tracker Status",
        fields: fields!["MpptMode"],
        layout_note: "Only MpptMode recovered; surely more fields on the wire. Offsets unknown." },
    PgnDef { pgn: 0x1F809, name: "Date and Time Status",
        fields: fields!["UtcTime","LocalOffsetMins","LocalDow"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F80E, name: "Software Version Status",
        fields: fields!["ProcessorInst","SwModId","SwVer","SwBldNum"],
        layout_note: "Offsets unknown." },
    PgnDef { pgn: 0x1F014, name: "Product Information Status",
        fields: fields!["DeviceName","Fga"],
        layout_note: "UNVERIFIED narrow decode (BerryBMS fact table): name @1..17, FGA @17..29, 48-byte fast-packet." },
    PgnDef { pgn: 0x1F016, name: "AC Status - RMS (AcStsRms)",
        fields: fields!["Assoc","LoadVLn1","LoadILn1","LoadVLn2","LoadILn2","ApparentPower"],
        layout_note: "UNVERIFIED narrow decode; apparent-power formula inconsistent in source, both candidates exposed." },
    PgnDef { pgn: 0x1F01B, name: "Battery Monitor Status",
        fields: fields!["Voltage","Current","Temperature","CapacityRemoved","CapacityRemaining","Soc","TimeToDischarge"],
        layout_note: "UNVERIFIED narrow decode (BerryBMS fact table), 41-byte fast-packet." },
    PgnDef { pgn: 0x1F810, name: "Hardware Revision Status",
        fields: fields!["SerialNumber"],
        layout_note: "UNVERIFIED narrow decode: serial string from byte 6, 27-byte fast-packet." },
];

pub fn lookup(pgn: u32) -> Option<&'static PgnDef> {
    CATALOGUE.iter().find(|d| d.pgn == pgn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_has_25_entries_no_duplicates() {
        // 21 PDLite rows (incl. 0xEE00) + 4 PGNs from the BerryBMS
        // Phase 0 fact table decoded by src/narrow.rs (UNVERIFIED).
        assert_eq!(CATALOGUE.len(), 25);
        for (i, a) in CATALOGUE.iter().enumerate() {
            for b in &CATALOGUE[i + 1..] {
                assert_ne!(a.pgn, b.pgn, "duplicate PGN {:#x}", a.pgn);
            }
        }
    }

    #[test]
    fn unknown_offsets_stay_unknown() {
        // Only the J1939 NAME layout is established. Everything else must
        // remain None until live capture proves it.
        for def in CATALOGUE.iter().filter(|d| d.pgn != 0xEE00) {
            assert!(
                def.fields.iter().all(|f| f.bit_offset.is_none()),
                "PGN {:#x} claims an offset the dossier does not establish",
                def.pgn
            );
        }
    }
}

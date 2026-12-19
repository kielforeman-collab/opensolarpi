# Xanbus research dossier & capture-program plan

Compiled Dec 16–19, 2026. Direction (Kiel, Dec 16, 2026): Xanbus scanning is a
**separate data-gathering program** (`xanbus-scanner/`), not part of
OpenSolarPi. Gather and verify the bus data first; incorporate it into
OpenSolarPi later as a profile/map. Do not depend on Schneider Conext/Insight
gateway hardware — it is discontinuing, and losing that box must not mean losing
monitoring or configuration access.

Confidence labels used throughout:
- **verified** — primary source (Schneider/Xantrex manual, datasheet, release
  notes) or multiple independent corroborations.
- **reported** — single secondary source (forum, blog, vendor page, or
  third-party implementation/binary).
- **inferred** — our reasoning from verified/reported facts; labelled as such.
- **unknown** — no source found; bench capture must settle it (SCP firmware
  mining is a dead end, §2 step 3).

---

## 1. Executive summary

- Xanbus is Xantrex's proprietary CAN-based peer-to-peer network for
  inverter/chargers, MPPT charge controllers, and accessories (SCP, AGS,
  battery monitor, gateways). **verified**
- Physically it is classical CAN 2.0B on CAT5/RJ45: pin 4 = CAN_L, pin 5 =
  CAN_H, other pins carry 15 V network power. Default bit rate **250 kbps**
  (125 kbps selectable). Daisy-chain, 120 Ω terminator at each end. **verified**
- Framing is **29-bit extended J1939-style IDs** carrying Priority + PGN +
  Source Address, little-endian payloads, `0xEE00` ISO Address Claim discovery,
  and **NMEA 2000 fast-packet** multi-frame reassembly for long messages.
  **verified** (PGN naming in Schneider release notes) / **reported** (two
  independent third-party decoders: PDLite §15 and BerryBMS §16; bench capture
  still required to mark verified).
- **25 PGNs are now catalogued** in `xanbus-scanner/src/catalogue.rs` (21 from
  PDLite + 4 from the BerryBMS Phase 0 clean-room audit), and `xanbus-scanner`
  already includes an **UNVERIFIED** narrow field-level decoder for 9 status
  PGNs plus fast-packet reassembly for 11 PGNs (`xanbus-scanner/src/narrow.rs`).
- Schneider publishes full Modbus register maps for every Xanbus device (the
  maps ComBox/Gateway/Insight expose over Modbus TCP/RS485). That is the target
  vocabulary and ground-truth cross-check for decoding captured frames.
  **verified**
- The Conext gateway line is being discontinued: Conext Gateway discontinued
  2019 (rebranded InsightFacility), InsightFacility "to be discontinued Jul 1,
  2025", ComBox has an unpatched exposed-credentials CVE with no fix coming.
  This validates Kiel's no-gateway-dependency direction. **verified**
- Prior art: Dan Lenox deciphered Xanbus circa 2009 (archived `PDLite` binary
  now decompiled, §15); Tom Lightfoot built the original protocol at Xantrex
  (architecture described, no spec); **BerryBMS (`extrafu/berrybms`, GPL-3.0)**
  published an open Python sniffer with field layouts for 9 status PGNs (§16);
  **Gather Energy (2026)** claims commercially to read AND write Xanbus
  directly from a Victron Cerbo GX with no ComBox/Gateway. Vendor claim, not
  independent proof. **reported**
- **Gap, exact:** BerryBMS covers exactly **6 MPPT status fields** (PV V/A/W,
  DC-out V/A/W), **0 of 53** writable MPPT 60-150 settings, ~**44 of ~55**
  status fields still missing. Settings sweep: ~**212 probes/model**
  (3–5/setting), ~**35 min** automated capture/model, analysis after. Its
  source MPPT was an 80 600, not the 60-150 target. **reported**
- **SCP firmware mining is done and is a dead end** (Dec 16): the `.xf0` image
  is encrypted (8-byte ECB-like blocks, entropy ~7.99, no strings/tables); no
  published key, unpacker, or flash-dump writeup exists. Ghidra on the blob
  yields nothing. Do not spend more time there without a key or a hardware
  flash dump. **verified** (local analysis) / **reported** (no key found)
- **Adapter candidate:** DSD TECH SH-C30G at **$29.99** as shown to Kiel
  (galvanic isolation, candleLight/gs_usb SocketCAN, 120 Ω switch) —
  **purchase not confirmed**. INNOMAKER direct checked at $134.99 delivered
  to Vancouver ($34.99 + $100 shipping, duty/tax excluded): non-starter.
  Waveshare USB-CAN-A/B: not isolated / not native SocketCAN — skip (§12).
- Encryption: one forum claim of serial-keyed encryption for config/control;
  against it: PDLite read the bus with a generic Apox adapter in 2009, BerryBMS
  decodes live frames in the clear, warranty-void language was policy, and
  Gather Energy claims to write settings today with read-back confirmation
  (vendor-reported). Status
  frames are clearly unencrypted; config-write transactions remain **unknown**
  until captured on the bench.

---

## 2. Plan, current status & promotion gates

### Build & capture order

| Step | Scope | Status (Dec 19, 2026) | Exit criterion |
|---|---|---|---|
| 1. Research & prior-art mining | Manuals, Modbus maps, Wayback PDLite decompile (§15), BerryBMS Phase 0 clean-room fact table (§16) | **Done** | 25 PGNs catalogued; clean-room fact table recorded |
| 2. Standalone listen-only capture tool | `xanbus-scanner/` (SocketCAN + SLCAN capture, `--guided` event markers, `candump -L` log format, `decode`, `catalogue`, UNVERIFIED narrow decoder + fast-packet reassembly) | **Done** (PRs #123, #124 on `main`) | Builds standalone, zero transmit path, unit tests pass |
| 3. SCP firmware mining | Conext SCP firmware zip unpacked on Kiel's HP (`.xf0`, 1,149,832 B) | **Done — dead end** | Encrypted image (ECB-like 8-byte blocks, entropy ~7.99, no strings); no published key/tool. Closed unless key or flash dump appears |
| 3a. Fix `slcan.rs` listen-only | `xanbus-scanner/src/slcan.rs` sends `O\r` (ACKing open), not Lawicel `L\r` (listen-only) | **Prerequisite, not done** | `L\r` default for capture; `O\r` only behind explicit transmit flag; test asserts init string. Until then: SocketCAN `listen-only on` only on live bus |
| 4. Live-bus snoop (Sessions A/B/E) | Listen-only capture on real bus, paired SCP/Modbus ground truth | **Next (needs adapter + bus access)** | Identity/status layouts, sign/formula answers, per-FGA PGN histogram |
| 5. Device emulator (Session G) | Spoof an MPPT (address claim + identity + status broadcasts) so SCP offers full config menus | **Pending Step 4** | SCP configures the emulator; no real device at risk |
| 6. SCP bench write capture (Sessions C/D/F on emulator) | SCP + adapter + emulator only, offline; exercise every setting, capture write frames | **Pending Step 5** | 53-setting map or exact subset captured, with ACK/read-back framing |
| 7. Differential decode & verification | Reconcile UNVERIFIED fields/formulas (§16) against ground truth; resolve config-write framing | **Pending Steps 4–6** | Verified PGN spec, ≥2 operating points/field, per model |
| 8. OpenSolarPi integration | Read-only Xanbus driver/profile first; writes gated separately | **Pending Step 7** | Live-confirmed profile passing OpenSolarPi validation rules |

### Gap counts (what remains, MPPT 60-150 target)

| Area | Covered | Missing |
|---|---|---|
| MPPT status fields (~55 in Modbus map 503-0248) | 6 published (PV/DC V/A/W); 11 counting parsed-not-stored leads | ~44 |
| Writable settings (53, +4 identity) | 0 | 53 |
| Settings sweep | — | ~212 probes/model, ~35 min automated capture/model |
| PGNs catalogued / narrow-decoded | 25 / 9 | config PGNs undecoded |
| Models verified on hardware | 0 | 60-150 first; 80 600 / XW separately |

### Decision log

| Date | Decision | Why |
|---|---|---|
| Dec 16, 2026 | Separate capture program, not in OpenSolarPi | Verify data before incorporating; no gateway dependency |
| Dec 16, 2026 | Clean-room from BerryBMS facts, no code | GPL-3.0 vs Apache-2.0 |
| Dec 16, 2026 | SCP firmware mining closed | `.xf0` encrypted, no key |
| Dec 17, 2026 | Snoop → emulator → SCP bench sequence | Capture write frames with no real hardware at risk |
| Dec 17, 2026 | SH-C30G is adapter candidate ($29.99) | Isolated + SocketCAN; INNOMAKER $134.99 delivered, Waveshare not isolated/SocketCAN. Purchase unconfirmed |

### Safety rules for capture work

- **Listen-only until decoding is understood; never transmit onto a live system
  powering loads.** `xanbus-scanner` has no transmit path by design — except
  the `slcan.rs` `O\r` bug (step 3a), which ACKs. Fix before any SLCAN use on
  a live bus. **verified** (code) / **inferred** (practice)
- **Emulator exception (Session G only):** the emulator must ACK and claim an
  address, so it is not listen-only. Gates: bench bus only (inverter/MPPT
  offline and disconnected), SCP powered from bench supply on pins 1/2/7
  (15 V, current-limited), termination both ends, adapter termination state
  deliberate, no loads, current limit set before power-on. Never run the
  emulator on a production bus.
- **Firmware-update traffic is out of scope for replay:** devices enter standby
  and stop power conversion during updates. **verified**
- **15 V power hazard on RJ45:** non-CAN pins carry 15 VDC network power; a
  miswired tap or plugging Xanbus into an Ethernet port can destroy the port.
  Use a sacrificial tap cable (pins 4/5 only) and a galvanically isolated CAN
  adapter (§12). **verified** (power) / **inferred** (isolation)

### Clean-room IP & log-redaction policy

- **Clean-room boundary:** OpenSolarPi and `xanbus-scanner` are Apache-2.0.
  BerryBMS (`extrafu/berrybms`) is GPL-3.0-or-later; `PDLite` and SCP firmware
  are proprietary. Only **protocol facts** (PGN numbers, byte offsets, scales,
  enum values) are recorded and re-implemented from scratch; never copy code
  from GPL or proprietary sources, and never commit vendor binaries, firmware
  zips, or decompiled listings to the repository.
- **Privacy / serial redaction:** Raw capture logs contain hardware serial
  numbers in `0x1F810` (`HwRevSts`) and unique device IDs in `0xEE00`
  (`UniqueNumber`). Keep raw bench logs local (or redacted) — anonymize serial
  and unique-number bytes before committing any test fixture to git.

### Promotion gates (when UNVERIFIED becomes verified)

1. **Read-only status promotion:** A status PGN may only move from `UNVERIFIED`
   to verified once bench logs confirm: (a) observed payload length and
   fast-packet framing on the target FGA, (b) every field matches simultaneous
   SCP or Modbus ground-truth readings across at least **two distinct operating
   points** (e.g., idle vs loaded, low vs high PV) within quantization error,
   and (c) sign conventions and scaling are unambiguous.
2. **Write-path promotion (separate gate):** No write/config PGN is added to
   OpenSolarPi until emulator-bench captures prove request/ACK/error PGN
   framing, `ConcurAccCtr` (or equivalent) behaviour, bounds enforcement, and
   safe read-back verification. Never write a frame not first observed from
   SCP/Insight. Settings backup/rollback required before any real-device write.
3. **Per-model gate:** verification on MPPT 80 600 does not verify 60-150, and
   vice versa. Each FGA needs its own Session A/B pass and field check.

---

## 3. History

- Xantrex founded 1983, headquartered in Burnaby/Vancouver, BC, Canada;
  acquired Trace Engineering (1999) and Statpower (2000) per Schneider's own
  solar handbook timeline. **verified**
- Schneider Electric acquired Xantrex in 2008 for about CAD 415M enterprise
  value (CAD 15/share; ~CAD 498M including programmable-business proceeds).
  **verified**
- Xanbus development at Xantrex predates the acquisition: Tom Lightfoot
  contracted there from Sept 2002, first project helping develop XanBus.
  **reported** (his own page)
- The mobile/RV side of Xantrex was later sold by Schneider to Mission
  Critical Electronics (MCE), announced early Dec 2018 / integrated 2019;
  Xantrex LLC still sells Freedom SW and Xanbus SCPs (809-xxxx) for RV/marine.
  **verified** — note this means two companies now ship Xanbus gear:
  Schneider (Conext, 865-xxxx) and Xantrex LLC (Freedom, 809-/815-xxxx).
- Conext Gateway (865-0329) discontinued 2019, rebranded InsightFacility
  (865-0335); InsightHome is 865-0330. InsightFacility datasheet: "To be
  discontinued on Jul 1, 2025; end-of-service Apr 4, 2035." EMEA and Australia
  pages already mark InsightHome/Facility/Gateway discontinued. **verified**
- Conext ComBox (865-1058): security notification SEVD-2021-257-04 states no
  firmware update will be provided for exposed-credentials flaw
  CVE-2021-22798. **verified** (via Gather Energy citation of Schneider docs)
- Gateway/InsightHome/Facility had CVE-2023-29410 (authenticated RCE/backdoor,
  CVSS 7.2), fixed in v1.17 build 079; current firmware v1.18-BN41. **verified**
- Gather Energy (NL) states Schneider is exiting off-grid solar; discontinued
  list covers XW+, MPPT 60/80, Gateway, ComBox, and even replacements XW Pro
  and InsightHome/Facility. **reported**

---

## 4. Device catalogue (Xanbus-enabled)

Schneider Conext (865-xxxx), from datasheets/owner's guides **verified**:

| Device | Part number(s) / FGA | Notes |
|---|---|---|
| Conext XW (orig) | 865-1000 (XW6048-NA), 865-1005 (XW4548), 865-1010 (XW4024) | 2007-era; firmware release notes 975-0604 |
| Conext XW+ | 865-6848-01 (6848 NA), 865-5548-01, 865-7048-61 / 865-8548-61 (IEC) | Seen in BerryBMS FGA map |
| Conext XW Pro | 865-6848-21 (6848 NA), 865-8548-55 (IEC) | Quick Fit variants -21HPS/-21LPS/-21QF |
| Conext SW | 865-2524 / 865-4024 / 865-4048 (UL), -55/-61 suffixes (IEC) | |
| Conext MPPT 60 150 | 865-1030-1 (also printed 865-1030-01) | 3500 W @48 V, 150 Voc max; 12–60 V battery (**target device**; FGA not in BerryBMS table yet) |
| Conext MPPT 80 600 | 865-1032 | 4800 W @48 V, 600 Voc max (BerryBMS source MPPT) |
| Conext MPPT 100 600 | 865-1034 | 6000 W @48 V |
| Conext SCP | 865-1050-01 (also 865-1050) | 128×64 LCD; draws max 3 W network power; discontinued per InsightFacility guide |
| Conext AGS | 865-1060-01 | Automatic generator start |
| Conext Battery Monitor | 865-1080-01 | |
| Conext ComBox | 865-1058 (also 865-1058-01) | Modbus gateway + web UI + firmware storage; up to 20 Xanbus devices per Schneider product page |
| Conext Gateway | 865-0329 | Discontinued 2019 → InsightFacility |
| InsightHome | 865-0330 | Residential edge device |
| InsightFacility | 865-0335 | Large residential/commercial; discontinuing Jul 2025 |
| Conext Configuration Tool | 865-1155-01 | PC software + USB dongle |
| MPPT Disconnect RS | (990-91313 guide) | Rapid-shutdown disconnect, Xanbus ports |
| Conext RL / TL / CL | various | Grid-tie; RL needs Gateway/ComBox system data per Gather Energy |

Xantrex LLC mobile line (809-/815-xxxx) **verified**:
- Freedom SW inverter/chargers 815-2000/3000 (gen 1), 815-2012/3012/2024/3024.
- Xanbus SCP 809-0910 (gen-1 Freedom SW 3000), 809-0921 (Freedom SW
  2012/3012), 809-0922 (new-gen Freedom SW; also compatible with Schneider SW
  and XW; "functionally identical to the discontinued Schneider SCP" per
  retailer). SCP variants use different firmware and are not interchangeable.
- Freedom SW ComBox 809-0918. Xanbus AGS 809-0915.
- Freedom XC Pro / XC: RV-C + J1939 variants (separate comms card), not
  Xanbus — see §7.

Terminators/connectors **verified**: network terminator male 2-pack 809-0901,
female 2-pack 809-0905, network connector 809-0903 (XW MPPT guide table).

---

## 5. Physical layer

- **Cable:** standard CAT5/CAT5e straight-through patch cable, RJ45, T568A.
  Do not use crossover. Minimum cable length 6 ft (1.8 m) per XW+ install
  guide. **verified**
- **Pinout** (Schneider tech note "Powering Xanbus network" + Discover LYNK II
  manual) **verified**:
  - Pin 4 = CAN_L (blue), pin 5 = CAN_H (white/blue)
  - Pins 1, 2, 7 = NET_S positive (+15 V network power)
  - Pins 3, 6, 8 = NET_C negative (network ground)
  - ⚠️ **Polarity conflict:** one RV forum report says pins 4(H)/5(L). Both the
    Schneider tech note and Discover manual state 4 = CAN_L, 5 = CAN_H. Verify
    in 10 seconds with a multimeter on first bench contact before plugging in
    the CAN adapter: relative to NET_C (pin 3/6/8), idle recessive CAN sits at
    ~2.5 V on both lines, while under active traffic **CAN_H averages > 2.5 V
    (≈2.6–3.0 V)** and **CAN_L averages < 2.5 V (≈2.0–2.4 V)**. A swapped
    adapter produces only error frames and zero valid packets.
- **Network power:** 15 VDC / 200 mA per device budget (SCP guide); SCP draws
  max 3 W. Charge controller embedded supply provides up to 7 W (one SCP +
  AGS). MPPT aux supply variant: configurable 5–13 V, up to 200 mA, cycles
  once every 24 h (tech note). Config Tool dongle is self-powered by Xanbus,
  with DC input for standalone devices like AGS. **verified**
  - Lenox-era warning: ~12–15 V present; plugging into a PC Ethernet port
    will likely blow the port. **reported**
- **Topology & tap stub rule:** daisy-chain (each device has two ports) or
  multi-drop backbone (original Xanbus System Installation Guide 975-0136). No
  rings/loops. Removing a daisy-chained device breaks the network until
  bridged. **verified**
  - When tapping mid-bus with a passive RJ45 breakout/splitter, keep the
    branch stub to the capture adapter **< 0.3 m (1 ft)** (ISO 11898-2 stub
    limit at 250 kbps) to avoid reflections. **inferred** (ISO 11898-2)
- **Termination:** 120 Ω terminator plug at each end of the chain; two
  required (~60 Ω measured across CAN_H–CAN_L with bus power off). One-
  terminator operation degrades signal quality and is "not supported"
  (Xantrex), though forum reports say it still works. **verified** / **reported**
  - Always ensure the capture adapter's onboard 120 Ω terminator is **OFF**
    when tapping a terminated live bus (adding a third 120 Ω drops bus
    impedance to 40 Ω and overloads transceivers). **verified** (CAN practice)
- **Length / device count — CONFLICT, flagged:**
  - MPPT 80/100 install guide: total cable length must not exceed 131 ft
    (40 m). **verified**
  - MPPT Disconnect RS guide: maximum 15 devices, "baud rate of 256 kbps",
    maximum length approximately 1000 m. **verified as printed** — but
    256 kbps contradicts every other source (250 kbps, §6) and 1000 m
    contradicts the 40 m limit. Treat the Disconnect RS numbers as a
    documentation error until bench-proven. **inferred**
  - ComBox product page: configure up to 20 Xanbus devices. **verified**
- **Hibernate:** original Xanbus System guide has a Hibernate Mode chapter;
  XW+ guide notes SCP/AGS lose power when Xanbus network power is off.
  Details **unknown** without the full guide text.

---

## 6. Bit rates

- Default **250 kbps**, selectable **125 kbps** (ComBox "Xanbus Bit Rate"
  parameter; Gateway application note 976-0216, Aug 2009). Changing requires
  reboot; GT grid-tie inverters needed a GTBaudRateConverter tool
  (155-0029-01-00), and at 125 kbps the Gateway could no longer firmware-
  upgrade GT inverters. **verified**
- ⚠️ **500 kbps is NOT Xanbus.** That figure is the separate BMS CAN port on
  Conext Gateway/InsightHome/Facility (Pylontech closed-loop etc., Schneider
  doc 990-6359A). The Gateway translates BMS CAN ↔ Xanbus. Many secondary
  sources conflate the two. **verified**
- ⚠️ 256 kbps in the MPPT Disconnect RS guide: see §5 conflict. **unknown**
- Capture implication: try `250000` first, `125000` second. Both PDLite (§15)
  and BerryBMS (§16) use 250 kbps. **reported** / **inferred**

---

## 7. Protocol architecture: PGNs, J1939, NMEA 2000 Fast-Packet, RV-C

- **Peer-to-peer broadcast:** all devices broadcast status to all others
  (Lightfoot). Message set defined in a database; Python scripts generated C
  headers/code for embedded devices; SCP screens/menus generated from XML +
  the same database. **reported** (first-hand account)
- **PGN naming verified:** XW software release notes (975-0604-01-01) state
  AC qualify time "is now adjustable (10s–655s) via Xantrex Xanbus PGN
  AcXferSwCfg". PGN = Parameter Group Number, J1939 terminology. Only named
  PGN found in public Schneider documents so far. **verified**
- **ID layout & framing (corroborated by PDLite §15 + BerryBMS §16):**
  - 29-bit extended CAN IDs: `[28:26]` Priority (3 bits), `[25]` Reserved,
    `[24]` Data Page, `[23:16]` PDU Format (PF), `[15:8]` PDU Specific (PS:
    Destination Address when `PF < 0xF0` [PDU1], Group Extension when
    `PF >= 0xF0` [PDU2]), `[7:0]` Source Address (SA).
  - Status broadcasts sit in the J1939 Proprietary-B / NMEA 2000 range
    (`0x1F000–0x1FFFF`); config messages use PDU1 (`0x10100`, `0x10200`,
    `0x1DD00`, masked with `0xFFF00`).
  - Payloads are **little-endian**, with milli-unit (`×0.001`) scaling on
    32-bit V/I/W fields.
  - Multi-frame messages (>8 bytes) use **NMEA 2000 Fast-Packet** framing:
    frame 0 carries `[seq<<4 | 0, total_len, data[0..6]]`, continuation frames
    carry `[seq<<4 | frame_id, data[..7]]`. **Critical quirk (§16):** PGN
    `0x1F0BE` sends more than 16 chunks and wraps the 4-bit frame counter, so
    reassemblers must not reject sequence/frame-counter wrap prematurely.
  - **reported** (two independent decoders) — confirm on first live bench log.
- **"Modbus over CAN"** (Lenox-era forum description) vs PGN naming: likely
  loose language for register-like fields over CAN, or PDU1 config
  transactions (`ConcurAccCtr` concurrent-access counter seen in PDLite config
  PGNs `0x10100`/`0x10200`/`0x1DD00`). Settle in Session C/F (§13). **unknown**
- **RV-C side channel:** Xantrex Freedom XC Pro / SW RV-C variants speak
  standard RV-C DGNs; RVIA publishes the DGN table (`INVERTER_STATUS` 1FFD4,
  `CHARGER_STATUS` 1FFC7, etc.). Open ESPHome decoder exists
  (`ngustas/esphome-xantrex-xc2000-can`) with hardware-validated layouts.
  Xanbus PGNs observed so far (`0x1F0xx`/`0x1F8xx`) do **not** match RV-C DGN
  numbers (`0x1FFxx`), though field concepts overlap. **verified** (RV-C side)
  / **reported** (Xanbus numbering)
- **SilverLeaf** (RV) commercially decodes Xanbus in RV-C networks (TM-102);
  Xantrex inverter on RJ45 does not speak RV-C, SilverLeaf translates.
  **reported**
- **Addressing & discovery:** Devices announce via standard J1939 `0xEE00` ISO
  Address Claim (64-bit NAME) and identify product/FGA/serial via `0x1F014`
  (`ProdInfoSts`), `0x1F810` (`HwRevSts`), and `0x1F80E` (`SwVerSts`). Modbus
  gateways map each Xanbus Source Address / Bus Address to a Modbus slave ID.
  **reported** / **inferred**
- **Device identity enforcement:** ClassicBridge found the ComBox dictates
  device identity and register map on its RS485/Modbus side; no dynamic
  device types; no MPPT device type exposed to third parties (only Conext RL
  with 3 PV registers). That is gateway-side behaviour; whether Xanbus itself
  enforces identity is **unknown**.

---

## 8. Modbus map pack (the decoding vocabulary)

Schneider publishes the maps the gateways expose. Zip:
`Conext-Gateway-InsightHome-InsightFacility-Modbus-Maps.zip` on solar.se.com.
Contents (Rev A.4) **verified**:

| Doc | Device |
|---|---|
| 503-0244-01-01 | Conext SW |
| 503-0245-01-01 | Freedom SW |
| 503-0246-01-01 | Conext XW |
| 503-0247-01-01 | AGS |
| 503-0248-01-01 | MPPT 60 |
| 503-0250-01-01 | GridTie |
| 503-0251-01-01 | SCP |
| 503-0252-01-01 | MPPT 80 (600) |
| 503-0253-01-01 | Converter/ComBox |
| 503-0261-01-01 | Battery Monitor |
| 503-0262-01-01 | Freedom Sequence |

Newer Insight-era spec PDFs use 990-xxxx numbers (e.g. Conext XW Modbus 503
spec 990-6268B, per HA forum script). **reported**

Map structure (from Battery Monitor map, modbusconnect mirror) **verified**:
identity block at `0x0000` (Device Name str16), `0x000A` FGA Number str20,
`0x0014` Unique ID str20, `0x001E` Firmware Version, `0x0028` Modbus Address,
`0x0029` Device Number; measurements as uint32/sint32 with `0.001` scaling
(matching the milli-unit scaling seen on Xanbus wire frames in §15/§16!);
config/status rows with type, units, scale, offset, access. Holding registers;
ComBox writes strings with FC 0x10. Byte order configurable (MSB first setting
noted in HA configs).

Gateway Modbus behaviour **reported**: TCP port 502 (ComBox default) and/or
503 (Gateway/Insight configs); unit IDs assigned per device type at install
(XW ~10/11, SW 90, MPPT60 30/31, MPPT100 170, ComBox 201, Gateway itself 1);
addresses must be read from the gateway's Modbus Address List. HA users do
read AND write (e.g. charger on/off) via gateway Modbus today.

---

## 9. Config tools & firmware updates

- **XWConfig / XWConfigPro** (free Windows software) + Config Tool dongle
  865-1155-01 (Apox CAN-USB; Lenox sold the same Apox hardware with DB9
  instead of RJ45, ~US$125; XWConfig talked to it). Firmware files staged in
  `%AppData%\XWConfig\Firmware` (or `CnxtCfgTool`). **verified** / **reported**
- **XDT**: internal-grade tool, "much more powerful and capable of causing
  havoc if not used correctly" (RE-wrenches, 2016). **reported**
- **PyXanBus**: internal Python wrapper Lightfoot built for automated Xanbus
  testing (2006), basis of XWConfig. Never public. **reported**
- **Conext View**: later monitoring/config tool by Lightfoot. **reported**
- **Firmware updates run over Xanbus only** (Battery Monitor guide): via
  Config Tool dongle or ComBox/Gateway/Insight. All devices stop power
  conversion and enter standby during upgrade; power down non-target devices
  to reduce traffic and speed it up; battery monitor upgrade 5+ minutes;
  full multi-device system ~15 minutes via ComBox. SCP cannot update
  firmware and has no web interface. **verified**
- Implication: firmware images traverse the bus in the clear at least at the
  transport level a capture can see — but capturing/replaying update traffic
  is explicitly out of scope (standby/safety). **inferred**

---

## 10. Prior work by others

### Dan Lenox / PowerDashboard / PDLite (~2009–2011)
Deciphered Xanbus, sold Apox CAN-USB adapters + RJ45 adapter, PowerDashboard
(paid, to v2.1.0.0) and free PDLite via briery.com/downloads.html; based in
West Virginia, own wind/solar system; forum presence as "dlenox" ends ~2011.
Closed source. **Update (Dec 17, 2026):** archived `PDLite21000.msi` was
recovered from the Wayback Machine and statically analyzed — full findings in
§15. **reported**

### BerryBMS (`extrafu/berrybms`, GPL-3.0-or-later) ⭐ key open finding
Open-source Python project containing a Xanbus sniffer/decoder built
against an XW+ / MPPT 80 600 / SCP / AGS / Battery Monitor system. Establishes
NMEA 2000 fast-packet framing for 11 PGNs and byte-level status layouts for 9
PGNs (`0x1F0C5`, `0x1F016`, `0x1F01B`, `0x1F809`, `0x1F014`, `0x1F810`, plus
leads for `0x1F00E`, `0x1F0BD`, `0x1F011`). **Not passive:** on first seeing a
source address it transmits 2 ISO Request frames (`0xEA00`) to elicit
`ProdInfoSts`/`HwRevSts`, and discards that device's traffic until identity
arrives. Whether identity is also broadcast periodically — i.e. whether pure
listen-only identification works — is **unknown** until Session A. Because
BerryBMS is GPL-3.0-or-later
while OpenSolarPi / `xanbus-scanner` are Apache-2.0, only **clean-room protocol
facts** were extracted and documented in §16; no code was copied. **reported**

### Tom Lightfoot
Xantrex contractor from 2002; helped develop XanBus; built message database +
Python code generation, PyXanBus, XWConfig, calibration tool, Modbus tester,
Conext View. Page confirms architecture; no protocol spec published.
**reported** (first-hand)

### Gather Energy — Dashboard Revival (2026) ⭐ commercial claim
Dutch company; Cerbo GX connects **straight to the Xanbus network**, replaces
ComBox/Gateway, auto-discovers inverters/chargers, publishes to Victron VRM,
remote settings changes "written, read back and confirmed against the
hardware". Supported: XW/XW+/XW Pro, MPPT 60/80/100, RL (with gateway for
system data). Two live demo sites. Closed/commercial, quote-based.
If the vendor claims hold, a third party has decoded Xanbus read+write in
2026 and no serial-keyed encryption blocks it in practice. Not independent
proof: no protocol documentation, no third-party verification found.
**reported** (vendor claims; live demos linked)

### ClassicBridge (MidNite forum)
ESP32 bridge presenting a MidNite Classic as a fake Conext RL to a ComBox
over RS485 using Schneider register format/scale/offsets. Gateway-side only;
did not decode Xanbus itself. **reported**

### SilverLeaf (RV)
Commercial Xanbus→RV-C translation in coaches. **reported**

### Home Assistant / DIY Solar Forum
Extensive Modbus-TCP YAML via ComBox/Gateway/Insight (unit IDs §8), a Python
script generating HA YAML from the Modbus map PDFs (Maxwell175, 2025), a
HACS integration claim (Smarter.Homes/csmadeit, Modbus via Gateway), Node-RED
flows. All gateway-dependent — useful as ground-truth cross-check during bench
capture, not as our runtime dependency. **reported**

### OpenEnergyMonitor community
Thread collecting cracking attempts; serial-keyed encryption claim (§11);
most participants settled for ComBox Modbus. **reported**

### Other GitHub leads
Adjacent open work: `ngustas/esphome-xantrex-xc2000-can` (RV-C), RV-C DGN
libraries, HA Modbus configs. **reported**

---

## 11. Encryption claims — for and against

**For:** Single OEM forum poster claims Schneider implemented encryption keyed
off device serial numbers to prevent third-party configuration/control, and
that cracking it voids warranty. **reported, single source, no detail**

**Against:**
- PDLite (§15) decoded 21 PGNs with a generic Apox adapter in 2009 with zero
  decryption code.
- BerryBMS (§16) decodes live status PGNs in the clear with no keys.
- Era statements framed third-party setting changes as warranty policy, which
  implies technical possibility.
- Gather Energy claims to write settings over raw Xanbus in 2026 with
  read-back (vendor-reported, §10).
- Firmware updates traverse Xanbus from a generic dongle.
- PDLite config PGNs (`0x10100`, `0x10200`, `0x1DD00`) include a
  `ConcurAccCtr` (concurrent-access counter) field — a state/lock counter that
  makes naive static frame replay fail and can easily be mistaken for
  "encryption" from outside.

**Verdict:** Status traffic is confirmed plain (reported by two independent
decoders). Config-write framing remains **unknown** until captured; Session D
(3-point value sweep, §13) settles encryption definitively in minutes.

---

## 12. Capture hardware, wiring & bench pre-flight checklist

### Adapter options

Requirements: classical CAN 2.0B, 250/125 kbps, hardware **listen-only** mode,
SocketCAN on Linux preferred, **galvanic isolation strongly preferred** (15 V
network power on adjacent pins; unknown ground offsets between 48 V power
system and capture PC/Pi).

- **DSD TECH SH-C30G — current candidate, $29.99 as shown to Kiel, purchase
  not confirmed.** CANable 1.0 Pro based, galvanic isolation (isolated DC-DC +
  signal isolation), candleLight/gs_usb → native SocketCAN, classic CAN
  2.0A/B to 1 Mbit/s (Xanbus needs 250 kbps), 120 Ω termination switch,
  screw terminals CAN_H/CAN_L/GND. **reported** (listing/specs; not bench-
  verified by us). Bring-up: termination switch **OFF** on an already-
  terminated bus, `listen-only on`, confirm `gs_usb` binds and error counters
  stay zero (§12 checklist) before trusting a capture.
- **Makerbase CANable 2.0 isolation version — $19.99 listed, uncertain.**
  candleLight/SocketCAN, termination can be off; isolation kV rating and
  Canada shipping/delivered total not stated. Verify both before ordering.
  **reported**
- **INNOMAKER USB2CAN isolated — skip direct.** $34.99 + $100 shipping =
  **$134.99 delivered to Vancouver** (checked Dec 17; currency shown only as
  $, duty/tax excluded). Documented ISO1050 isolation, but shipping kills it.
  **verified** (cart/checkout check, no purchase)
- **Waveshare USB-CAN-A / USB-CAN-B — skip.** A is not galvanically isolated
  (TVS protection only) and not native SocketCAN; B is isolated but
  proprietary/Windows-first, also not SocketCAN. **reported**
- **CANable Pro (original) / PEAK PCAN-USB ISO — fallbacks.** SocketCAN,
  listen-only; Pro was sold out / $60–70 USD, PEAK pricier. **reported**
- **Apox / EasySync CAN-USB (SLCAN):** supported by `xanbus-scanner` via
  `--source slcan:/dev/ttyACM0`, **but** `slcan.rs` sends `O\r` (ACKing)
  rather than Lawicel `L\r` (listen-only) — step 3a prerequisite. SocketCAN
  `listen-only on` only on live systems until fixed. **verified** (code)

### Tap cable & electrical pre-flight (do BEFORE plugging in the adapter)

1. **Build a dedicated tap lead:** Start from a short (<0.3 m) RJ45 breakout
   or sacrificial straight-through T568A CAT5e patch cable inserted via a
   passive RJ45 T-splitter (never unplug a live daisy-chain link without
   bridging, or the bus splits and devices fault).
2. **Isolate 15 V power pins:** Cut back, stagger, and heat-shrink/insulate
   **pins 1, 2, 7 (NET_S +15 V)** so they can never touch the adapter or each
   other. Never plug Xanbus into an Ethernet jack.
3. **Multimeter check #1 (power pins):** Measure DC voltage between pins 1/2/7
   and pins 3/6/8 — expect ~15 VDC (confirms cable orientation and live bus).
4. **Multimeter check #2 (settle pin 4/5 polarity):** Measure DC voltage of
   pin 4 and pin 5 relative to NET_C (pin 3/6/8) on the live bus:
   - Expected per Schneider tech note: **pin 5 (CAN_H) ≈ 2.6–3.0 V avg**,
     **pin 4 (CAN_L) ≈ 2.0–2.4 V avg**.
   - If reversed, record the actual pinout in the session log before connecting.
5. **Ground reference (common-mode safety):**
   - On an **isolated** CAN adapter, connect `CAN_GND` on the *bus/isolated*
     side to NET_C (pin 3/6/8) so differential inputs stay inside the ISO
     11898-2 −7 V / +12 V common-mode window.
   - On a **non-isolated** adapter (emergency bench only), use a battery-
     powered laptop unplugged from AC mains and verify zero voltage between
     laptop USB GND and NET_C before connecting.
6. **Termination check:** Verify the adapter's onboard 120 Ω terminator is
   **OFF** (two 120 Ω terminators are already at the bus ends).

### Linux SocketCAN bring-up & health check

```sh
# 1. Bring interface up strictly listen-only at 250 kbps (fallback: 125000)
sudo ip link set can0 down 2>/dev/null || true
sudo ip link set can0 up type can bitrate 250000 listen-only on

# 2. Confirm LISTEN-ONLY flag and zero error counters BEFORE capturing
ip -details -statistics link show can0
# Expect: <NOARP,UP,LOWER_UP> ... can <LISTEN-ONLY> state ERROR-ACTIVE ... tx 0

# 3. Quick 5-second sanity check with can-utils (also shows error frames if bitrate/polarity is wrong)
timeout 5 candump -e -L can0 | head -n 20
```

> **Operational note on `xanbus-scanner`:** `SocketCanSource` filters out
> `CAN_ERR_FLAG`, `CAN_RTR_FLAG`, and 11-bit frames so capture logs stay clean.
> That means if you see **0 frames** in `xanbus-scanner`, run
> `candump -e can0` and `ip -details -statistics link show can0` — rising
> `bus-error` / `rx-error` counts point immediately to swapped CAN_H/CAN_L or
> 125 kbps vs 250 kbps.

---

## 13. Bench capture runbook (6 structured sessions)

Build the standalone tool first (does not require building OpenSolarPi):

```sh
cd xanbus-scanner
cargo build --release
cargo test
```

Before starting, sync the capture host's clock (NTP/UTC) and record a short
**session header note** with: date, exact device FGAs + firmware versions on
the bus, adapter model, termination state, and bus bitrate.

**Capture naming:** `YYYYMMDD-HHMM_<session>_<device-fga>_<bitrate>.log`
(e.g. `20261220-1400_A_865-1030-01_250k.log`), with `.meta.md` (header note),
`.truth.csv`/photos (ground truth), and `.events` markers alongside. Raw logs
stay local; redact serials (`0x1F810`) and unique numbers (`0xEE00`) before
any fixture enters git. Record SHA-256 of each raw log in its `.meta.md`.

**Sequence:** A/B/E snoop the live bus listen-only. C/D/F write-frame capture
runs **preferably against the Session G emulator** (SCP bench, real gear
offline); on real gear only for harmless reversible settings, one at a time,
with restore verified. G depends on A (identity codes + status layouts).

### Session A — Discovery & Identity (2–3 min)
*Entry:* §12 pre-flight passed, listen-only confirmed, error counters zero.
*Exit:* every SA on bus listed with NAME/DeviceFunction, FGA/serial (redacted
in notes) or explicitly `identity-not-observed`; PGN histogram recorded.
*Goal:* Capture `0xEE00` ISO Address Claim, `0x1F014` (`ProdInfoSts`),
`0x1F810` (`HwRevSts`), and `0x1F80E` (`SwVerSts`). Because `xanbus-scanner`
is strictly listen-only, it will not send `0xEA00` ISO Requests. BerryBMS transmits those
requests, so whether `ProdInfoSts`/`HwRevSts` appear passively (boot burst, or
SCP/Insight querying) is **unproven** — this session settles it. If identity
never appears passively, decide explicitly: transmit 2 ISO Requests (no
config/control, but not listen-only) or identify by SA + traffic shape.

```sh
./target/release/xanbus-scanner capture --source socketcan:can0 --out sessionA_discovery.log --guided
```
- While recording, open the **Device Info / Firmware Version** screen on the
  SCP (or refresh the Devices page in Insight) and type a `--guided` marker
  for each device viewed. If safe on a bench rig, power-cycle the SCP to
  trigger a fresh address-claim + discovery burst.

### Session B — Quiet Baseline + Ground-Truth Snapshot (3–5 min)
*Entry:* Session A exit met. *Exit:* each narrow-decoded field marked
match/mismatch/no-truth against simultaneous ground truth; unknowns listed.
*Goal:* Establish periodic PGN rates, steady-state noise floor, and cross-check
all 9 `UNVERIFIED` decoders in `src/narrow.rs` against live readings.

```sh
./target/release/xanbus-scanner capture --source socketcan:can0 --out sessionB_baseline.log --seconds 180
```
- Simultaneously photograph the SCP status screens (or export a timestamped
  Modbus/Insight CSV snapshot): PV V/A/W, Battery V/A/W/SOC/Temp, AC In/Out
  L1/L2 V/A/W/VA/Hz, Inverter mode, Charger stage, AGS state.
- Run `./target/release/xanbus-scanner decode sessionB_baseline.log` and check:
  - Does `0x1F0C5` (`DcSrcSts2`) match PV and DC battery V/A/W, and what is
    the **true sign** of `current_a_raw` and `power_w` during charging vs
    discharging?
  - Which `0x1F016` (`AcStsRms`) apparent-power formula (`p11+pad28` vs
    `p11+p15`) matches the SCP/Modbus VA reading, and is frequency `raw / 100`?
  - What units/offset does `0x1F01B` (`BattMonSts`) temperature use?

### Session C — Single-Setting Config Diffs (`--guided`)
*Entry:* emulator bench (G) preferred; real gear only harmless/reversible.
*Exit:* setting restored and read-back verified; candidate config PGNs isolated
or `none-observed` recorded.
*Goal:* Isolate config-read and config-write PGNs one setting at a time.

```sh
./target/release/xanbus-scanner capture --source socketcan:can0 --out sessionC_config.log --guided
```
- **Discipline:** Wait **15 seconds** of quiet idle before and after EVERY
  change. Change **one harmless, reversible setting**, press Enter in
  `--guided` with exact before/after values (e.g.
  `XW max_chg_pct 80->75`), wait 15 seconds, then revert (`75->80`).
- *(Note: `--guided` drains stdin markers on incoming frames — confirm live
  frames are flowing before entering markers.)*
- Recommended safe test settings (reversible, non-disruptive):
  1. AC Qualify Time (`AcXferSwCfg` — the Schneider-named PGN from §7, e.g. +5 s then revert).
  2. Max Charge Rate % (e.g. −5% then revert).
  3. Search Mode / Aux Relay threshold or Absorb Time (e.g. −5 min then revert).
  4. Charger Enable / Disable (if safe on bench).

### Session D — 3-Point Value Sweep (scaling, endianness & encryption proof)
*Entry:* Session C isolated a candidate frame. *Exit:* scale/offset solved
or encryption/framing question explicitly still open with evidence.
*Goal:* Definitively prove byte offset, endianness, linear scale/bias, and
whether config payloads are unencrypted.

- Pick **one** safe numeric setting (e.g. AC Qualify Time or Max Charge Rate)
  and set it sequentially to **3 distinct values** (e.g., `10`, `25`, `40`),
  holding 15 seconds at each step with `--guided` markers, then restore the
  original value.
- **Pass check:** If the changed bytes move linearly across the 3 values
  (`Δbytes ∝ Δvalue`) and any counter byte (`ConcurAccCtr`) increments by +1
  per write, config encryption is disproven and the exact scale/offset is
  solved algebraically.

### Session E — Known Load & PV Step Tests (L1/L2 & sign disambiguation)
*Entry:* Session B baseline done; load switching safe. *Exit:* L1/L2 and
sign conventions settled or listed as still ambiguous with the conflicting data.
*Goal:* Separate L1 vs L2 fields, verify current/power sign conventions, and
confirm MPPT `assoc` (`0x15` PV vs `0x03` DC output).

```sh
./target/release/xanbus-scanner capture --source socketcan:can0 --out sessionE_steps.log --guided
```
- Mark `baseline`, then switch on a known resistive load (~1.0–1.5 kW kettle
  or space heater) on **L1 only** for 30 s, switch off, then repeat on **L2
  only** for 30 s.
- If safe, briefly shade/disconnect PV input (or toggle MPPT standby) for 20 s
  to verify `0x1F0C5` `assoc=0x15` drops to ~0 A while `assoc=0x03` follows.

### Session F — Passive Write-Protocol Observation (SCP vs Insight)
*Entry:* both SCP and Insight/ComBox present, or emulator equivalent.
*Exit:* SCP-vs-Insight framing compared; ACK/read-back PGNs named or absent.
*Goal:* If both an SCP and an Insight/ComBox are present, change the same
setting once from the SCP and once from Insight while recording. Compare
Source Addresses, PDU1 destination-addressed frames (`PF < 0xF0`), any J1939
TP (`0xEC00`/`0xEB00`) or fast-packet config bursts, and read-back ACK frames.

### Session G — Device Emulator + SCP Bench (write capture, no real gear)
*Entry:* Session A identity/status layouts captured; bench supply, SCP, adapter
in hand. *Exit:* SCP offers full config menus for the spoofed MPPT; every
setting exercised; write frames + ACK/read-back captured; settings map drafted.

- Bench bus only: inverter/MPPT **offline and disconnected**. SCP + adapter +
  emulator, termination both ends, SCP on current-limited 15 V bench supply
  (pins 1/2/7), no loads. Emulator ACKs and claims an address — never on a
  production bus (§2 safety gates).
- Emulator replays captured identity (NAME/DeviceFunction/FGA) and broadcasts
  status PGNs at observed rates/layouts. Start with MPPT; XW second.
- Kiel exercises every SCP setting; `--guided` marker per setting with
  before/after. ~212 probes/model at 3–5/setting if automated; manual SCP
  pass is slower — record which settings were actually exercised, exact count.
- Never write a captured frame to real gear from this session. Real-device
  write is a separate gate (§2) with backup/rollback.

### Post-capture analysis checklist

1. Archive raw `.log` + ground-truth photos/CSV + session metadata together
   (keep raw serials out of git).
2. Replay through `./target/release/xanbus-scanner decode <log>` and inspect
   every `unknown PGN` and every `UNVERIFIED` line.
3. For Sessions C/D, cluster frames in the ±2 s window around each `EVENT`
   marker and diff against the preceding 15 s baseline to isolate non-periodic
   config PGNs.
4. **Analysis automation (build after Session B, before C/D/G):** `stats`
   subcommand (per-PGN/SA counts, rates, payload lengths, unknown list) and
   `diff` subcommand (frames within ±3 s of each `EVENT` marker absent from
   baseline; byte-level diff across 3-point sweeps solving scale/offset).
   Fixture tests from redacted captures; every promoted field gets a fixture.

---

## 14. Open questions (bench & firmware verification targets)

| # | Question | Current state | How it gets settled |
|---|---|---|---|
| 1 | Exact 29-bit J1939 PGN/SA & NMEA 2000 fast-packet framing on target gear (XW / MPPT 60 150) | **reported** (PDLite + BerryBMS agree) | Session A/B first capture |
| 2 | `DcSrcSts2` (`0x1F0C5`) current & power sign conventions (raw signed vs `abs()` vs negated XW charge) | **unknown** (unresolved in BerryBMS) | Session B & E (charge vs discharge + PV step) |
| 3 | `AcStsRms` (`0x1F016`) apparent-power formula (`p11+pad28` vs `p11+p15`), L1/L2 offsets, and frequency scale (`/100`?) | **unknown** (inconsistent in BerryBMS) | Session B & E (L1/L2 resistive load step) |
| 4 | `BattMonSts` (`0x1F01B`) temperature units/offset (`u16/1000` vs Kelvin `0.01 K − 273.15`) | **unknown** | Session B ground-truth comparison |
| 5 | `ChgSts` (`0x1F00E`), `InvSts2` (`0x1F0BD`), `AgsSts` (`0x1F011`) enum values & remaining bit offsets | **reported** (partial leads in §16) | Session B/E |
| 6 | Config-write mechanism: PDU1 PGNs, `ConcurAccCtr` handshake, ACK/NACK codes, and encryption check | **unknown** | Sessions C/D/F/G (emulator bench) |
| 7 | MPPT 60 150 (`865-1030-01`) FGA string & PGN parity vs MPPT 80 600 (`865-1032`) / XW Pro | **unknown** | Session A/B on target hardware |
| 8 | Fast-packet >16-chunk sequence wrap on `0x1F0BE` (`Charger Statistics - Battery`) and any J1939 TP (`0xEC00`/`0xEB00`) usage | **reported** (BerryBMS disabled seq check) | Session B raw frame inspection |
| 9 | DeviceFunction / DeviceClass values in `0xEE00` ISO Address Claim per Schneider product | **unknown** | Session A |
| 10 | Pin 4/5 CAN_L/CAN_H polarity conflict (§5) | **verified** (Schneider 4=L/5=H) vs 1 forum conflict | Pre-flight DMM check (§12) |
| 11 | 250 vs 256 kbps and 40 m vs 1000 m doc conflicts in MPPT Disconnect RS guide (§5/§6) | **inferred** (likely doc typo) | First capture (250 kbps) |
| 12 | Hibernate / network-power sleep behaviour; whether the bus goes quiet | **unknown** | Extended idle capture |
| 13 | Bench hardware inventory on hand (exact SCP/inverter/MPPT models + firmware) | **unknown** | Kiel confirms before Session A |
| 14 | Identity under pure listen-only (BerryBMS transmits ISO Requests) | **unknown** | Session A; explicit transmit decision if absent |
| 15 | SH-C30G purchase + bench behaviour (isolation, gs_usb, termination switch) | **reported** (specs only) | Kiel orders; §12 bring-up check |
| 16 | Emulator acceptance: will SCP offer full menus to a spoofed MPPT? | **unknown** | Session G |

*(Resolved since Dec 16: PDLite decompiled §15; BerryBMS audited §16; SCP
firmware `.xf0` encrypted/dead end §2; adapter shortlist §12.)*

## 14a. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| 15 V on RJ45 / miswired tap | Destroyed port/adapter | Pins 4/5 only, insulate 1/2/7, DMM checks §12 |
| Third terminator / wrong polarity / 125 vs 250 kbps | Error frames, corrupt capture | Termination OFF, polarity DMM, `candump -e` health check |
| `slcan.rs` `O\r` ACKing | Not listen-only on live bus | Step 3a fix; SocketCAN listen-only until then |
| Emulator on production bus | Address conflicts, config writes to real gear | Bench-only gates §2/Session G |
| Writing unobserved frames | Bricked/misconfigured device, warranty | Write gate §2; backup/rollback; read-back |
| GPL/proprietary contamination | Licence conflict | Clean-room facts only; no vendor binaries in repo |
| Serial leakage in logs/fixtures | Privacy | Redact `0x1F810`/`0xEE00`; raw logs local |
| 80 600 results assumed for 60-150 | Wrong map shipped | Per-model gate §2 |

---

## 15. PDLite MSI decompile findings (Dec 17, 2026)

Method: archived `PDLite21000.msi` (Wayback capture Dec 7, 2011; 1,046,528
bytes; SHA-256 `4d13d5d1d145d996929d101eea86b46d8745d8d81a24d5976c3ee6f3fef2b2ed`)
extracted without installing on the assistant VM; payload decompiled with
ILSpy. Nothing was executed. The binary is obfuscated (control-flow
flattening, renamed privates, base64-encoded strings), but class names,
message names, field names, and numeric constants survive. Facts below are
reverse-engineered from Lenox's binary — protocol facts only, no copied code.
Confidence: **reported** (single third-party implementation, 2009-era XW
generation; verify against live capture).

### Payload inventory

- `PDLite.exe` 1,629,696 B — .NET Framework 2.0 WinForms app, single assembly
  containing namespaces `PowerDashboard`, `PowerComm`, `PowerComm.Interfaces`,
  `D2XXAccess`, `PDSmartClient`. All protocol logic is in this one file.
- `FTD2XX.dll` (FTDI), `DataqSdk.OCX` + two DATAQ interop assemblies,
  icons, licence RTF, revision history, default INI. No XML register maps —
  the map is compiled in as one class per PGN.
- P/Invoke references to `PDLite_nat.dll` / `nr_native_lib.dll` exist but
  those files are not in this MSI (presumably full PowerDashboard only).

### Adapter / transport (Apox USB-CAN)

- Default INI: `Dongle=Apox Controls`, `Port=USB-CAN`, serial 57600 8N1,
  `InitString` = blank lines then `S5`, `X1`, `Z0`; open `O`, close `C`.
  This is the Lawicel/SLCAN command dialect: `S5` = 250 kbit/s CAN,
  `X1` = extended (29-bit) frames, `Z0` = timestamps off. **Confirms 250 kbps +
  29-bit IDs from a working third-party implementation.**
- Also supported: "EasySync CanUSB" / "EasySync Can232" dongles.
- `D2XXAccess.CAN_USB` talks to the Apox dongle directly via FTDI D2XX at
  57600 baud, with a binary (nibble-swapped) frame format and single-byte
  commands (e.g. `R` 0x52, `B` 0x42). The app is receive/monitor-oriented;
  no Xanbus config-write path was found in PDLite.

### Frame / header model

- J1939-style: header carries Priority (3 bits), reserved bits, PGN
  (17 bits read), Source Address (8 bits), DLC (4 bits). `PacketFormat`
  distinguishes PDU1 (destination-specific, DA = low PGN byte) from PDU2
  (broadcast, GE = low PGN byte); PGN masked with `0xFFF00` for PDU1.
- Multi-segment (transport-protocol-style) reassembly exists: messages are
  sequences of segments with `Sequence`/`FrameNumber`/`TotalBytes` tracking;
  handlers warn on `"truncated message, # segments="`.
- Payload fields are read sequentially from a bit cursor; multi-byte
  integers are **little-endian**; bit fields via a `GetBits` reader.
- Device discovery via PGN `0xEE00` ISO Address Claim with J1939 NAME
  fields: `UniqueNumber`, `ManufacturerCode`, `DeviceInstance` (upper/lower),
  `DeviceFunction`, `DeviceClass`, `SystemInstance`, `IndustryGroup`,
  `SelfCfgAddr`. Nodes are tracked by source address (SA) and typed as
  inverter / charge controller / battery bank etc.

### PGN catalogue implemented in PDLite (21 messages)

| PGN | Name (as in binary) | Key fields |
|---|---|---|
| 0xEE00 | ISO Address Claim | J1939 NAME (see above) |
| 0x10100 | DC Source Configuration – Under Voltage | DcSrcId, UvLvl/Min/Max, UvIntvl/Min/Max, EvtId, RefEvtId, ConcurAccCtr |
| 0x10200 | DC Source Configuration – Over Voltage | same field set |
| 0x1DD00 | String Configuration | StringId, CfgType, CharType, Byte, ConcurAccCtr |
| 0x1F003 | AC Input Status – RMS | AcSrcId, L1/L2/L3 Voltage, Current, Freq, RealPwr, ApparentPwr, Quality, BreakerSz |
| 0x1F006 | AC Output Status – RMS | AcSrcId, Grid L1/L2 V/I/Real/Apparent, L1/L2 RealPwrPer, CurrentPer, Freq, BreakerSz, Waveform, TotalFlag |
| 0x1F00E | Charger Status | DcSrcId, CtrlV, CtrlI, CtrlIPer, ChgMode, ChgAlgorithm, ChgEnDis, OpState, EqlzPending, EqlzTimeRemain, BattTempSensorPresent |
| 0x1F00F | Status | CurrentMode, DesiredMode, LastMode, NetworkState, Fault/Warn flags + changed/new flags, PerTxEnDis |
| 0x1F011 | AGS Status | AcSrcId, GenState, GenOnReason, GenOffReason, GenSig, OpState, TimeInt |
| 0x1F01C | User Interface Status | OpState |
| 0x1F01F | Inverter Statistics – Internal Temperature | TempSensId, TempMax |
| 0x1F022 | Charger Statistics – Internal Temperature | TempSensId, TempMax |
| 0x1F0BD | Inverter Status (Deux) | AcSrcId, InvMode, OpState, InvEnDis, GridEnDis, SellToGridEnDis, ForceSellEnDis, PeakLoadShavingEnDis, AntiIslandingEnDis, BattTempSensorPresent |
| 0x1F0BE | Charger Statistics – Battery (Deux) | DcSrcId, VoltageMin/Max, CurrentMax, PeakPower, Energy, CapacityReturned, FloatTime, LastEqualized, PreviousPeriod(/Count) |
| 0x1F0BF | AC Transfer Switch Status | XferSwMode, OpState |
| 0x1F0C4 | Battery Status (Deux) | DcSrcId, Voltage, Current, Pwr, Soc, Soh, BattCapPer, BattCapRemain, EnergyRemain, TimeRemain, TimeToFull, Temp, TempSensId, RippleVoltage, NomBattVoltage, BattType |
| 0x1F0C5 | DC Source Status (Deux) | DcSrcId, Voltage, Current, Pwr, RippleVoltage, DeratingReason |
| 0x1F0C6 | Secondary Power Supply Status | OutputId, Voltage, Current, OpState, OnReason, OffReason |
| 0x1F0C9 | Maximum Power Point Tracker Status | MpptMode |
| 0x1F809 | Date and Time Status | UtcTime, LocalOffsetMins, LocalDow |
| 0x1F80E | Software Version Status | ProcessorInst, SwModId, SwVer, SwBldNum |

"(Deux)" suffixes are Lenox's own labels for second-generation variants of
those messages. These PGNs are in the J1939 proprietary-B range
(`0x1F000–0x1FFFF`) plus PDU1 config messages (`0x10100`/`0x10200`/`0x1DD00`)
and the standard address-claim PGN — consistent with §7.

### Scaling examples (from Process methods)

- `0x1F0C4` Battery Status: sequential reads `Int16`, `Int8`, `Int32×0.001`,
  `Int32×0.001`, `UInt32`, `UInt32×0.001`, `Int8`, `UInt16×0.01`, … — i.e.
  milli-unit scaling (mV/mA/mW) on 32-bit fields, centi-units on one 16-bit
  field.
- `0x1F0C5` DC Source Status: `Int8×3`, `Int32×0.001`, `Int32×0.001`, `Int32`,
  bit fields, `UInt16`.
- `0x1F00E` Charger Status: `Int16`, `UInt8`, `Int32×0.001`, `Int32×0.001`, …
- Sanity checks in code: battery power validated against `V×I`
  (`"Invalid watts specified … corrupt message?"`), `DcSrcId` checked against
  expected device role per SA.

---

## 16. BerryBMS Phase 0 clean-room fact table & `xanbus-scanner` decoder status

**Headline:** 6 MPPT fields covered, 0/53 settings, ~44/~55 status missing,
source MPPT 80 600 ≠ target 60-150, transmitter of ISO Requests (not passive).

Source: clean-room audit of `extrafu/berrybms` (GPL-3.0-or-later; facts only —
no code copied or translated) implemented as an **UNVERIFIED** narrow decoder
in `xanbus-scanner/src/narrow.rs` (PR #124). Confidence: **reported** (single
third-party implementation; source MPPT was an MPPT 80 600 `865-1032`, not
MPPT 60 150 `865-1030-01`).

### Fast-packet PGNs (11)

NMEA 2000 fast-packet reassembly is used for:
`0x1F00E`, `0x1F011`, `0x1F014`, `0x1F016`, `0x1F01B`, `0x1F0BE`, `0x1F0C4`,
`0x1F0C5`, `0x1F0C6`, `0x1F80E`, `0x1F810`.
- Frame 0: `byte[0] = (seq << 4) | 0`, `byte[1] = total_len`, payload starts at
  `byte[2]` (up to 6 bytes).
- Continuation frames: `byte[0] = (seq << 4) | frame_id`, payload starts at
  `byte[1]` (up to 7 bytes).
- **Wrap caveat:** `0x1F0BE` exceeds 16 chunks, wrapping the 4-bit counter;
  `xanbus-scanner`'s reassembler tolerates sequence/frame wrap by tracking
  accumulated bytes against `total_len`.

### Narrow-decoded PGNs (9 total — 4 new beyond PDLite + 5 overlapping)

| PGN | Name | Framing / len | UNVERIFIED layout facts | Known caveats to settle on bench |
|---|---|---|---|---|
| `0x1F014` | Product Information Status (`ProdInfoSts`) | Fast-packet, 48 B | `DeviceName` NUL-str `@1..17`, `FGA` NUL-str `@17..29` | Known FGAs: `865-1032` (MPPT 80), `865-1050`/`-01` (SCP), `865-1060-01` (AGS), `865-1080-01` (BattMon), `865-6848-01`/`-21` (XW+/Pro); **MPPT 60 150 FGA (`865-1030-01`) unverified** |
| `0x1F810` | Hardware Revision Status (`HwRevSts`) | Fast-packet, 27 B | `SerialNumber` NUL-str from `@6` | Bytes `0..6` undecoded; **redact serials before committing logs** |
| `0x1F0C5` | DC Source Status 2 (`DcSrcSts2`) | Fast-packet, 27 B | `@0` status, `@1` assoc (`0x15`=PV in, `0x03`=DC/batt), `@2` u32 mV, `@6` i32 mA, `@10` i32 W | **Sign conventions unresolved** (source used `abs()` for MPPT and `-i` for XW charge) |
| `0x1F016` | AC Status RMS (`AcStsRms`) | Fast-packet, 55 B / 83 B | `@0` status, `@1` assoc (`0x13`=AC2/gen, `0x33`=AC out, `0x43`=AC1/grid), `@5` L1 u32 mV, `@9` L1 i16 mA, `@14` gen freq i16, `@18` p11 i16, `@22` p15 i16, `@30` L2 u32 mV, `@34` L2 i16 mA, `@39` load freq i16, `@43` pad28 i16 | **Apparent-power formula conflict** (`p11+pad28` on 55 B vs `p11+p15` on 83 B; `narrow.rs` prints both); freq `/100` tentative |
| `0x1F01B` | Battery Monitor Status (`BattMonSts`) | Fast-packet, 41 B | `@0` status, `@1` assoc, `@2` u32 mV, `@6` i32 mA, `@10` temp u16, `@12` cap_removed u16 Ah, `@14` cap_rem u16 Ah, `@16` SOC i8 %, `@18` TTD u16 min | Verify temperature scale (`u16/1000` vs Kelvin offset) |
| `0x1F809` | Date and Time Status (`DateTimeSts`) | Single frame, 8 B | `@0` status, `@1` epoch u32 s, `@5` offset i16 min | Verify epoch origin (Unix 1970 vs 2000?) |
| `0x1F00E` | Charger Status (`ChgSts`) *(lead)* | Fast-packet, 20 B | `@0` status, `@1` assoc, `@2` u16 (tentative mV), `@11` enabled u8, `@12` status u16 (`769`=bulk, `770`=absorb, `773`=float, `777`=qualifying AC), `@14` mode u8 | Parsed-not-stored lead in source; verify all enums |
| `0x1F0BD` | Inverter Status 2 (`InvSts2`) *(lead)* | Single frame, 8 B | `@0` status, `@1` assoc, `@2` status u16 (`1024`=Invert, `1025`=AC Pass Through), `@5` config u8 | Verify full enum set (standby, fault, search, sell) |
| `0x1F011` | AGS Status (`AgsSts`) *(lead)* | Fast-packet, 13 B | `@0` status, `@1` assoc, `@4` gen_action u8 (`9`=running, `10`=stopped), `@5` on_reason u8, `@6` off_reason u8 | Verify reason codes against AGS Modbus map `503-0247-01-01` |

---

## 17. Sources

History / discontinuation:
- https://www.solarquotes.com.au/inverters/xantrex--enerdrive-review.html
- https://www.stellavolta.com/content/Schneider%20Electric%20865-0335%20InsightFacility%20Installer%20Handbook%20-%20Stellavolta.pdf
- https://w3.windfair.net/wind-energy/pr/5107-canada-schneider-electric-strengthens-its-position-in-the-canadian-renewable-energy-sector-by-acquiring-xantrex-a-worldwide-leader-in-the-inverter-market
- https://www.renewableenergyworld.com/solar/xantrex-to-be-acquired-by-schneider-53253/
- https://xantrex.thedev.ca/wp-content/uploads/2022/05/Makings-of-a-Merger_-Xantrex-MCE-discover-an-ideal-fit-_-Article-_-International-Boat-Industry.pdf
- https://download.se.com/files?p_Doc_Ref=SEVD-2023-101-02&p_enDocType=Security+and+Safety+Notice&p_File_Name=SEVD-2023-101-02.pdf
- https://solar.se.com/eu/en/product/insighthome-and-insightfacility-edge-devices/
- https://solar.se.com/eu/en/product/conext-gateway/
- https://www.crescentelectric.com/globalassets/catalogs/crescentelectric.com/4/4d3/4d3c8/4d3c8fda-953f-4cca-a06e-1dfc7697fc/4d3c8fda-953f-4cca-a06e-1dfc7697fc28/sqd-865-0335-specsheet-16.pdf
- https://gatherenergy.nl/dashboard-revival/

Devices / physical layer / manuals:
- https://paccom.net/wp-content/uploads/2019/10/865-1060-01.pdf
- https://solar.se.com/au/wp-content/uploads/sites/3/2021/10/Conext-AGS-Datasheet.pdf
- https://plcpanel.com/wp-content/uploads/2020/09/ML201905_XW-Pro-IEC-Owners-Guide-975-0803-01-01.pdf
- https://solar.se.com/eu/wp-content/uploads/sites/4/2021/09/XW-230V-Owners-Guide_975-0713-01-01_ENG.pdf
- https://www.invertersupply.com/media/data/Conext-MPPT-80-100-Install-Guide.pdf
- https://solar.se.com/eu/wp-content/uploads/sites/4/2021/10/MPPT-Disconnect-RS-Installation-and-Owners-Guide_990-91313.pdf
- https://www.manualslib.com/manual/810826/Xantrex-Xanbus-System.html
- https://www.ecodirect.com/Xantrex-809-0922-Xanbus-System-Control-Panel-p/xantrex-809-0922.htm
- https://www.solar-electric.com/lib/wind-sun/Conext-Battery-Monitor-Owners-Guide.pdf
- https://solar.se.com/eu/wp-content/uploads/sites/4/2021/11/Conext-ComBox-Owners-Guide-975-0679-01-01_Rev-E_EN-NEW.pdf

Protocol / PGN / RV-C / open decoders:
- https://www.tomlightfoot.ca/engineering/xantrex/
- https://manualzilla.com/doc/7362179/schneider-electric-xantrex-%E2%84%A2-xw-software-release-notes
- https://www.rvia.org/rv-c/rv-c-dgn-table
- https://github.com/ngustas/esphome-xantrex-xc2000-can
- https://github.com/extrafu/berrybms *(GPL-3.0-or-later; clean-room protocol facts only — §16)*
- https://community.openenergymonitor.org/t/connectivity-to-schneider-xw-and-xanbus/8717
- https://www.solarpaneltalk.com/forum/solar-panels-for-home/solar-panel-installation/2976-monitoring-the-system

Modbus maps / HA:
- https://community.home-assistant.io/t/schneider-electric-solar-tcp-modbus-integration/312604
- https://diysolarforum.com/threads/all-modbus-maps-and-schneider-xw-6848-pro-integration-into-home-assistant-via-modbus-tcp.62707/
- https://modbusconnect.com/configurations/schneider-conext-battery-monitor

Prior work / tools:
- https://forum.solar-electric.com/discussion/4442/freeware-xantrex-xw-monitoring-software-available
- https://forum.outbackpower.com/viewtopic.php?t=4070
- https://www.mail-archive.com/re-wrenches@lists.re-wrenches.org/msg21927.html
- https://midniteftp.com/forum/index.php?action=printpage;topic=9790.0;images
- http://Canable.io/getting-started.html

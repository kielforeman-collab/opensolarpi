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
  (galvanic isolation, candleLight/gs_usb SocketCAN, 120 Ω switch, 4-pin
  terminal with **unused +5 V pin — leave unconnected**, 24 MHz crystal
  firmware check §12) — **purchase not confirmed**. INNOMAKER direct checked
  at $134.99 delivered to Vancouver ($34.99 + $100 shipping, duty/tax
  excluded): non-starter. Waveshare USB-CAN-A/B: not isolated / not native
  SocketCAN — skip (§12).
- **Pre-capture `xanbus-scanner` blockers caught by code audit (§2 steps 3a–3b):**
  (1) `slcan.rs` sends `O\r` (ACKing) instead of `L\r` (listen-only); (2)
  `narrow.rs:80` parses NMEA 2000 fast-packet byte 0 as 4+4 bits (`& 0x0F`)
  instead of standard 3-bit sequence + 5-bit frame counter (`& 0x1F`), which
  **resets reassembly at chunk 16** on >111 B messages like `0x1F0BE`; (3)
  `main.rs` discards reassembled payloads for non-narrow fast-packet PGNs
  (`0x1F0BE`, `0x1F0C4`, `0x1F0C6`, `0x1F80E`), `AcStsRms` `Display` omits
  V/I/freq, `0xFF..` N/A sentinels print as bogus numbers (`-0.001 V`), and
  `--guided` timestamps drift until the next CAN frame arrives.
- Encryption: one forum claim of serial-keyed encryption for config/control;
  against it: PDLite read the bus with a generic Apox adapter in 2009, BerryBMS
  decodes live frames in the clear, warranty-void language was policy, and
  Gather Energy claims to write settings today with read-back confirmation
  (vendor-reported). Status frames are clearly unencrypted; config-write
  transactions remain **unknown** until captured on the bench.

---

## 2. Plan, current status & promotion gates

### Build & capture order

| Step | Scope | Status (Dec 19, 2026) | Exit criterion |
|---|---|---|---|
| 1. Research & prior-art mining | Manuals, Modbus maps, Wayback PDLite decompile (§15), BerryBMS Phase 0 clean-room fact table (§16) | **Done** | 25 PGNs catalogued; clean-room fact table recorded |
| 2. Standalone listen-only capture tool | `xanbus-scanner/` (SocketCAN + SLCAN capture, `--guided` event markers, `candump -L` log format, `decode`, `catalogue`, UNVERIFIED narrow decoder + fast-packet reassembly) | **Done** (PRs #123, #124 on `main`) | Builds standalone, zero transmit path, unit tests pass |
| 3. SCP firmware mining | Conext SCP firmware zip unpacked on Kiel's HP (`.xf0`, 1,149,832 B) | **Done — dead end** | Encrypted image (ECB-like 8-byte blocks, entropy ~7.99, no strings); no published key/tool. Closed unless key or flash dump appears |
| 3a. Fix `slcan.rs` listen-only | `xanbus-scanner/src/slcan.rs` sends `O\r` (ACKing open), not Lawicel `L\r` (listen-only) | **Done (desk)** — `L\r` default, `O\r` only behind `--slcan-open-ack`, init-string test; per-dongle `L` support UNVERIFIED | `L\r` default for capture; `O\r` only behind explicit flag; test asserts init string. Until then: SocketCAN `listen-only on` only on live bus |
| 3b. Pre-capture decoder & CLI hardening | Fix `narrow.rs` fast-packet byte 0 to standard NMEA 2000 3-bit seq + 5-bit frame counter (`& 0x1F`, fixes >111 B `0x1F0BE` reset at chunk 16); print reassembled hex for non-narrow fast-packet PGNs; print `AcStsRms` V/I/freq; guard `0xFF..` N/A sentinels; capture `--guided` timestamp on Enter + add socket read timeout so `--seconds` exits on quiet bus | **Done (desk)** — 3+5 parse + gap-drop, reassembled hex, AcStsRms V/I/freq, sentinel guards, guided Enter-timestamp, poll timeouts | Unit tests cover >111 B fast-packet (≥17 chunks), N/A sentinels, non-narrow reassembled hex, and guided marker timing |
| 4. Live-bus snoop (Sessions A/B/E) | Listen-only capture on real bus, paired SCP/Modbus ground truth | **Next (needs adapter + bus access)** | Identity/status layouts, sign/formula answers, per-FGA PGN histogram |
| 4a. Offline analysis automation | Add `xanbus-scanner stats` (per-PGN/SA counts, Hz, payload len, unknown list) and `diff` (±3 s around `EVENT` markers vs baseline; 3-point linear scale/offset solver) + `redact` helper (`0x1F810`/`0xEE00`) | **Done (desk, ahead of Session B)** — `stats`/`diff`/`redact` + 3-point solver | Tested against synthetic/redacted logs; every promoted field gets a fixture test |
| 5. Offline device emulator (`xanbus-emu`, Session G) | **Separate binary/crate** (keeps `xanbus-scanner` strictly zero-TX) spoofing MPPT 60-150: `0xEE00` Address Claim, `0xEA00` ISO Request responder + logger, periodic status with `Operating`/`Standby` toggle, RAM-backed config echo, 3 s pre-TX bus guard | **Desk skeleton done; bench acceptance pending Step 4** — separate `xanbus-emu` crate, `--offline-bench-only` + `--dry-run`, 3 s guard, ISO-request logger, RAM config, Operating/Standby toggle; identity/status placeholders UNVERIFIED | SCP offers full MPPT config menus against emulator on isolated 15 V bench; auto-aborts if any non-SCP device is seen |
| 6. SCP bench write capture (Sessions C/D/F on emulator) | SCP + adapter + emulator only, offline; exercise every setting, capture write frames | **Pending Step 5** | 53-setting map or exact subset captured, with `0xEA00`/write/ACK/read-back framing and Standby requirements |
| 7. Differential decode & verification | Reconcile UNVERIFIED fields/formulas (§16) against ground truth; resolve config-write framing | **Pending Steps 4–6** | Verified PGN spec, ≥2 operating points/field, per model |
| 8. OpenSolarPi integration | Read-only Xanbus driver/profile first; writes gated separately | **Pending Step 7** | Live-confirmed profile passing OpenSolarPi validation rules |

### Gap counts (what remains, MPPT 60-150 target)

| Area | Covered | Missing |
|---|---|---|
| MPPT status fields (~55 in Modbus map 503-0248) | 6 published (PV/DC V/A/W); 11 counting parsed-not-stored leads | ~44 |
| Writable settings (53, +4 identity) | 0 | 53 |
| Settings sweep | — | ~212 probes/model (53 × 4: read + min + mid + max/restore), ~35 min automated capture/model (~60–90 min manual SCP pass across 2–3 runs) |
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
| Dec 19, 2026 | Keep emulator in separate binary/crate (`xanbus-emu`), never in `xanbus-scanner` | Preserves hard zero-TX safety invariant for live-bus capture tool; adds mandatory pre-TX non-SCP bus guard |
| Dec 19, 2026 | Fix fast-packet 3+5 bit parsing & decode gaps (Step 3b) before Session B | Prevents silent chunk-16 corruption on `0x1F0BE` (>111 B), discarded reassembled payloads, and skewed `--guided` timestamps |

### Safety rules for capture work

- **Listen-only until decoding is understood; never transmit onto a live system
  powering loads.** `xanbus-scanner` has no transmit path by design — except
  the `slcan.rs` `O\r` bug (step 3a), which ACKs. Fix before any SLCAN use on
  a live bus. **verified** (code) / **inferred** (practice)
- **Emulator exception (`xanbus-emu`, Session G only):** the emulator must ACK
  and claim an address, so it is not listen-only. Gates: **separate binary**
  requiring explicit `--offline-bench-only` flag + 3-second pre-TX listen guard
  that aborts if any non-SCP FGA/SA is detected; bench bus only (inverter/MPPT
  physically disconnected), SCP powered from current-limited 15.0 V / 350 mA
  bench supply on pins 1/2/7 (+15 V) and 3/6/8 (GND), two 120 Ω terminators
  verified (~60 Ω unpowered), no loads. Never run the emulator on a production
  bus.
- **Firmware-update traffic is out of scope for replay:** devices enter standby
  and stop power conversion during updates. **verified**
- **15 V power hazard on RJ45:** non-CAN pins carry 15 VDC network power; a
  miswired tap or plugging Xanbus into an Ethernet port can destroy the port.
  Use a sacrificial tap cable (pins 4/5 + isolated GND only; leave adapter's
  `+5 V` terminal unconnected) and a galvanically isolated CAN adapter (§12).
  **verified** (power) / **inferred** (isolation)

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
  and unique-number bytes before committing any test fixture to git (verify
  with the redaction check in §13).

### Promotion gates (when UNVERIFIED becomes verified)

1. **Read-only status promotion:** A status PGN may only move from `UNVERIFIED`
   to verified once bench logs confirm: (a) observed payload length and
   fast-packet framing on the target FGA, (b) every field matches simultaneous
   SCP or Modbus ground-truth readings across at least **two distinct operating
   points** (e.g., idle vs loaded, low vs high PV) within quantization error,
   and (c) sign conventions, N/A sentinels (`0xFF..`), and scaling are
   unambiguous, with a redacted fixture test committed.
2. **Write-path promotion (separate gate):** No write/config PGN is added to
   OpenSolarPi until emulator-bench captures prove request/ACK/error PGN
   framing, `ConcurAccCtr` (or equivalent) behaviour, Standby-mode
   prerequisites (Schneider ComBox guide `975-0679-01-01` notes settings
   require device Standby), bounds enforcement, and **mandatory read-back
   verification** (Schneider MPPT 60 Modbus map `503-0248-01-01` notes out-of-
   range/invalid writes return no error — read-back comparison is required to
   confirm acceptance). Never write a frame not first observed from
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
  - Multi-frame messages (>8 bytes) use **NMEA 2000 Fast-Packet** framing.
    Standard NMEA 2000 (ISO 11783 / CANboat) packs byte 0 as **3-bit sequence
    counter (`[7:5]`, 0..7) + 5-bit frame counter (`[4:0]`, 0..31)**, allowing
    up to 32 chunks = `6 + 31 × 7 = 223` payload bytes: frame 0 carries
    `[(seq<<5) | 0, total_len, data[0..6]]`, continuation frames carry
    `[(seq<<5) | frame_id, data[..7]]`.
    - **Critical bug explanation (§16 & Step 3b):** BerryBMS masked byte 0 as
      4+4 bits (`& 0x0F` / `>> 4`) and noted that `0x1F0BE` "wraps the 4-bit
      counter" past 16 chunks (>111 B). Under standard 3+5 framing, chunk 16
      sets bit 4 (`0x10`) — which looks to a 4+4 parser like `seq += 1` AND
      `frame_id == 0`! `xanbus-scanner/src/narrow.rs:80` currently inherits
      `& 0x0F`, so chunk 16 resets the partial and corrupts >111 B payloads.
      Fix to 3+5 (`& 0x1F`) in Step 3b and confirm byte 0 on live `0x1F0BE`
      frames in Session B.
  - Standard ISO 11783 / J1939 transport & control PGNs to watch for during
    discovery and config sessions: `0xEA00` (**ISO Request**, 3-byte LE PGN),
    `0xE800` (**ISO Acknowledgement**, 8 B ACK/NACK), and `0xEC00`/`0xEB00`
    (**ISO Transport Protocol** RTS/CTS/DT for >223 B or directed multi-frame
    config transfers). **verified** (ISO 11783 / NMEA 2000 spec) / **inferred**
    (Xanbus usage — verify on live bench log)
  - **reported** (two independent decoders) — confirm on first live bench log.
- **"Modbus over CAN"** (Lenox-era forum description) vs PGN naming: likely
  loose language for register-like fields over CAN, or PDU1 config
  transactions (`ConcurAccCtr` concurrent-access counter seen in PDLite config
  PGNs `0x10100`/`0x10200`/`0x1DD00`). Settle in Session C/F/G (§13). **unknown**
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

**Write semantics from primary Schneider docs — directly relevant to Sessions
C/D/G and the Write Gate (§2):**
- **Silent ignore on invalid/out-of-range writes (`503-0248-01-01` Rev A.4,
  MPPT 60 150 Modbus Map):** Schneider explicitly warns *"Modbus does not
  provide an error response when data written to a Modbus Register is out of
  range or invalid. To confirm that a Modbus Register is correctly written, you
  should read it back and compare it with the expected value."* **verified**
- **Standby-mode prerequisite (`975-0679-01-01` Rev E, ComBox Owner's Guide):**
  Schneider instructs *"Ensure that the device connected on the Xanbus network
  is in standby mode before changing settings."* Expect some Xanbus settings to
  be locked or silently ignored while an MPPT/XW is actively converting —
  Session G's emulator must support toggling `Operating` ↔ `Standby` so
  Standby-gated SCP menus can be discovered. **verified** (manual) / **inferred**
  (Xanbus bus enforcement)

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

### Other GitHub leads (and false leads to ignore)
- **Useful adjacent open work:** `ngustas/esphome-xantrex-xc2000-can` (RV-C),
  RV-C DGN libraries, HA Modbus configs. **reported**
- ⚠️ **False lead — do NOT use `cod-xio/XanBus2CAN`:** claims Xanbus is
  "NMEA 2000 over RS485" using a `MAX3485` transceiver and lists standard
  NMEA 2000 PGNs (`0x1F211`/`0x1F212`, `0x1EF00`) mislabelled as Xanbus AC
  status / Product Info. Contradicts primary Schneider docs (CAN 2.0B, not
  RS485) and both PDLite (§15) and BerryBMS (§16). Flagged here so nobody
  wastes time on it or imports fabricated PGNs. **verified** (contradicts
  primary physical-layer specs)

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
  2.0A/B to 1 Mbit/s (Xanbus needs 250 kbps), built-in 120 Ω termination
  switch, resettable fuse + TVS clamp per CAN line, open-source schematics &
  firmware (`github.com/dsdtech-official/can-adapters`, CERN-OHL-S-2.0).
  **reported** (official listing/repo; not bench-verified by us).
  - **4-pin 5.0 mm screw terminal:** `CAN_L`, `CAN_H`, isolated `GND`, and
    **isolated `+5 V` output**. ⚠️ **Leave the `+5 V` terminal unconnected** on
    both live-bus taps and the offline SCP bench — never connect it to Xanbus
    +15 V `NET_S`!
  - **24 MHz crystal firmware check:** Units made before Sept 2026 shipped with
    stock CANable candleLight firmware that ignored the onboard 24 MHz crystal
    (internal RC clock drift risk at 250 kbps) and left TX/RX LEDs dark; DSD
    TECH's official build (preinstalled on Sept 2026+ units, free USB DFU
    update on GitHub) enables the 24 MHz crystal and TX/RX LEDs. Verify RX LED
    blinking and zero error frames during bring-up.
  - Bring-up: termination switch **OFF** on an already-terminated live bus
    (or **ON** only as one of the two end terminators on the offline Session G
    bench), `listen-only on`, confirm `gs_usb` binds and error counters stay
    zero (§12 checklist) before trusting a capture.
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

### Mode 1: Live-bus snoop tap cable & pre-flight (Sessions A, B, E — do BEFORE plugging in)

1. **Build a dedicated passive tap lead:** Start from a short (**< 0.3 m / 1 ft**)
   RJ45 breakout or sacrificial straight-through T568A CAT5e patch cable
   inserted via a passive RJ45 T-splitter (never unplug a live daisy-chain link
   without bridging, or the bus splits and devices fault).
2. **Isolate 15 V power pins:** Cut back, stagger, and heat-shrink/insulate
   **pins 1, 2, 7 (NET_S +15 V)** so they can never touch the adapter or each
   other. Never plug Xanbus into an Ethernet jack.
3. **Multimeter check #1 (power pins):** Measure DC voltage between pins 1/2/7
   and pins 3/6/8 — expect ~15 VDC (confirms cable orientation and live bus).
4. **Multimeter check #2 (settle pin 4/5 polarity):** Measure DC voltage of
   pin 4 and pin 5 relative to NET_C (pin 3/6/8) on the live bus:
   - Expected per Schneider tech note: **pin 5 (CAN_H) ≈ 2.6–3.0 V avg**,
     **pin 4 (CAN_L) ≈ 2.0–2.4 V avg**.
   - If reversed, record the actual pinout in `.meta.md` before connecting.
5. **Ground reference & `+5 V` guard (common-mode safety):**
   - On an **isolated** CAN adapter (e.g. SH-C30G), connect bus-side isolated
     `GND` to **NET_C (pin 3/6/8)** so differential inputs stay inside the ISO
     11898-2 −7 V / +12 V common-mode window, and leave the adapter's **`+5 V`
     terminal empty/unconnected**.
   - On a **non-isolated** adapter (emergency bench only), use a battery-
     powered laptop unplugged from AC mains and verify zero voltage between
     laptop USB GND and NET_C before connecting.
6. **Termination check:** Verify the adapter's onboard 120 Ω terminator is
   **OFF** (two 120 Ω terminators are already at the live bus ends).

### Mode 2: Offline SCP + Emulator bench harness (Session G ONLY — zero real gear)

```text
  [120Ω term]──(Port 2) [ Conext SCP ] (Port 1)──RJ45 breakout──[SH-C30G (120Ω ON)]──USB──[Host]
                                                       │
                          Bench PSU (15.0V, 0.35A lim) ┴── pins 1,2,7 (+15V) / 3,6,8 (GND)
                          (Alternative: 2× external 120Ω terminators + SH-C30G 120Ω switch OFF)
```

1. **Physical isolation verified:** Confirm zero real inverter, MPPT, AGS, or
   Battery Monitor is connected to the bench harness — SCP + adapter + bench
   PSU only.
2. **Bench PSU pre-set (BEFORE connecting SCP):** Set bench power supply to
   **15.0 V DC** and set current limit to **0.35 A (350 mA)** (SCP draws max
   3 W ≈ 200 mA @ 15 V; 350 mA covers startup inrush while protecting against
   shorts). Turn PSU output OFF while wiring.
3. **Polarity DMM check at the RJ45 plug (BEFORE plugging in SCP):** Turn PSU
   ON briefly with SCP unplugged and verify **+15.0 V on pins 1, 2, 7** relative
   to **pins 3, 6, 8 (0 V)**, and **0 V on pins 4/5** (no bridge from power
   pins to CAN). Turn PSU OFF, plug in SCP, verify SH-C30G `+5 V` terminal is
   unconnected.
4. **Termination DMM check (PSU OFF):** Measure resistance across **pin 4
   (CAN_L) and pin 5 (CAN_H)** — expect **~60 Ω** (two 120 Ω resistors in
   parallel: e.g. one Xantrex 120 Ω plug in SCP's spare RJ45 port + SH-C30G
   120 Ω switch **ON** at the opposite end, OR two external 120 Ω terminators
   with SH-C30G switch **OFF**). Do NOT power up at 120 Ω (single terminator)
   or 40 Ω (three terminators).
5. **Bring interface up in normal (ACKing) mode ONLY on this offline bench:**
   ```sh
   sudo ip link set can0 down 2>/dev/null || true
   sudo ip link set can0 up type can bitrate 250000 listen-only off
   ```
   *(Required because with only 2 nodes on the bench, the emulator's CAN
   controller must ACK the SCP's frames or the SCP will error-out/bus-off.)*

### Linux SocketCAN bring-up & health check (Mode 1 — live bus)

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

> **Operational notes on `xanbus-scanner` (verified from source):**
> - `SocketCanSource` silently filters `CAN_ERR_FLAG`, `CAN_RTR_FLAG`, and
>   11-bit frames so capture logs stay clean. If you see **0 frames** in
>   `xanbus-scanner`, run `candump -e can0` and `ip -details -statistics link
>   show can0` — rising `bus-error` / `rx-error` counts point immediately to
>   swapped CAN_H/CAN_L, RC clock drift (pre-Sept 2026 SH-C30G firmware), or
>   125 kbps vs 250 kbps.
> - `SocketCanSource` stamps frames with userspace `SystemTime::now()` rather
>   than kernel `SO_TIMESTAMP` (which `candump -L` uses). For Session A/B
>   timing measurements needed by the Session G emulator, optionally run a
>   parallel `candump -L can0 > raw_kernel_ts.log` alongside `xanbus-scanner`.
> - Complete **Step 3b** before Session B: currently `narrow.rs:80` resets
>   >111 B fast-packet messages at chunk 16, `main.rs` drops reassembled bytes
>   for non-narrow fast-packet PGNs, `AcStsRms` `Display` omits V/I/freq, and
>   `--guided` timestamps wait for the next CAN frame.

---

## 13. Bench capture runbook (7 structured sessions, A–G)

Build the standalone tool first (does not require building OpenSolarPi):

```sh
cd xanbus-scanner
cargo build --release
cargo test
```

Before starting, sync the capture host's clock (NTP/UTC) and initialize a
consistent session prefix so every artifact stays paired:

```sh
# Naming: YYYYMMDD-HHMM_<session>_<device-fga>_<bitrate>
export PREFIX="$(date -u +%Y%m%d-%H%M)_A_865-1030-01_250k"
```

**Artifacts per session:**
- `${PREFIX}.log` — `candump -L` frames + inline `# <ts> event ...` markers
  (when `--guided` is used; `xanbus-scanner` writes markers inline in `.log`,
  not in a separate file).
- `${PREFIX}.meta.md` — session header note + raw log SHA-256 (template below).
- `${PREFIX}.truth.csv` and/or timestamped SCP/Insight photos (ground truth).

**`.meta.md` template (copy once per session):**

```markdown
# Session <A..G> — <short title>
- Date (UTC): 2026-12-XX HH:MMZ
- Bus mode: [ ] Live snoop (Mode 1, listen-only ON)  [ ] Offline SCP bench (Mode 2, listen-only OFF)
- Adapter & firmware: SH-C30G (crystal FW verified: Y/N), termination switch: OFF/ON
- Bitrate: 250000 (verified 0 bus-errors before/after: Y/N)
- Pin 4/5 DMM check: pin4=___V, pin5=___V vs NET_C; NET_S=___V
- Devices on bus (FGA + firmware): e.g. MPPT 60-150 865-1030-01 fw ___, SCP 865-1050-01 fw ___
- Raw log SHA-256: <output of sha256sum ${PREFIX}.log>
- Redacted before git: N/A (raw log stays local)
- Notes / anomalies:
```

**Raw-log privacy & redaction check (run BEFORE any fixture enters git):**

```sh
sha256sum "${PREFIX}.log"
# Confirm NO unredacted HwRevSts (PGN 0x1F810 -> CAN ID *1F810*) or
# Address Claim (PGN 0xEE00 -> CAN ID *EE*) raw serial/unique bytes survive in any git fixture:
rg -n '1?F810|EEFF' path/to/redacted_fixture.log
```

**Sequence:** A/B/E snoop the live bus listen-only (Mode 1). C/D/F write-frame
capture runs **preferably against the Session G emulator** (Mode 2 offline SCP
bench, real gear disconnected); on real gear only for harmless reversible
settings, one at a time, with read-back restore verified. G depends on A/B
(identity codes, periodic rates, and status layouts).

### Session A — Discovery & Identity (2–3 min)
*Entry:* §12 Mode 1 pre-flight passed, `LISTEN-ONLY` confirmed, error counters
zero.
*Exit:* every SA on bus listed with NAME/DeviceFunction/DeviceClass, FGA/serial
(redacted in notes) or explicitly `identity-not-observed`; PGN histogram
recorded.
*Goal:* Capture `0xEE00` ISO Address Claim, `0x1F014` (`ProdInfoSts`),
`0x1F810` (`HwRevSts`), and `0x1F80E` (`SwVerSts`), and settle whether pure
listen-only observes device identity without transmitting `0xEA00` ISO
Requests.

```sh
export PREFIX="$(date -u +%Y%m%d-%H%M)_A_865-1030-01_250k"
./target/release/xanbus-scanner capture --source socketcan:can0 --out "${PREFIX}.log" --guided
```
- While recording, open the **Device Info / Firmware Version** screen on the
  SCP (or refresh the Devices page in Insight) and type a `--guided` marker
  for each device viewed. Watch specifically for `0xEA00` ISO Requests sent by
  the SCP/Insight — those reveal how Schneider gear itself queries identity.
- If safe on a bench rig, power-cycle the SCP to trigger a fresh address-claim
  + discovery burst.
- **Decision point if identity never appears passively:** do NOT silently add
  TX to `xanbus-scanner`; either identify devices by SA + traffic shape, or
  log an explicit decision for a separate 2-frame `0xEA00` probe tool.

### Session B — Quiet Baseline + Ground-Truth Snapshot (3–5 min)
*Entry:* Session A exit met (and Step 3b complete so >111 B fast-packets,
non-narrow reassembled hex, and `AcStsRms` V/I/freq render cleanly).
*Exit:* each narrow-decoded field marked `match` / `mismatch` / `no-truth`
against simultaneous ground truth; unknown PGNs and payload lengths listed.
*Goal:* Establish periodic PGN rates, steady-state noise floor, fast-packet
framing (`3+5` vs `4+4` on `0x1F0BE`), and cross-check all 9 `UNVERIFIED`
decoders in `src/narrow.rs` against live readings.

```sh
export PREFIX="$(date -u +%Y%m%d-%H%M)_B_865-1030-01_250k"
./target/release/xanbus-scanner capture --source socketcan:can0 --out "${PREFIX}.log" --seconds 180
```
- Simultaneously photograph the SCP status screens (or export a timestamped
  Modbus/Insight CSV snapshot into `${PREFIX}.truth.csv`): PV V/A/W, Battery
  V/A/W/SOC/Temp, AC In/Out L1/L2 V/A/W/VA/Hz, Inverter mode, Charger stage,
  AGS state.
- Run `./target/release/xanbus-scanner decode "${PREFIX}.log"` and explicitly
  settle:
  1. **`0x1F0C5` (`DcSrcSts2`):** Does PV/DC V/A/W match ground truth on
     MPPT 60-150, and what is the **true sign** of `current_a_raw` and
     `power_w` during charging vs discharging?
  2. **`0x1F016` (`AcStsRms`):** Which apparent-power formula (`p11+pad28` vs
     `p11+p15`) matches SCP/Modbus VA? Is frequency `raw / 100`? And check
     raw bytes `@9..13` and `@34..38` — is AC current `i16` mA (overflows
     above 32.767 A!) or `i32`/`u32` mA?
  3. **`0x1F01B` (`BattMonSts`):** Temperature scale (`u16/1000` vs Kelvin
     `0.01 K − 273.15` vs `0.01 °C`) and N/A sentinel bytes (`0xFF..`).
  4. **`0x1F0BE` (`Charger Statistics - Battery`):** Inspect raw byte 0 of
     chunk 16+ to prove whether Xanbus uses standard NMEA 2000 3-bit seq +
     5-bit frame counter (`0x10`, `0x11`, …) vs 4+4 wrap.
  5. **`0x1F809` (`DateTimeSts`):** Confirm epoch origin (Unix 1970 vs 2000)
     and whether `offset_minutes` matches local UTC offset.

### Session C — Single-Setting Config Diffs (`--guided`)
*Entry:* emulator bench (Session G) preferred; on real gear only harmless,
reversible settings with device state noted (`Operating` vs `Standby`).
*Exit:* setting restored and read-back verified; candidate config PGNs (plus
any `0xEA00` read requests or `0xE800` ACKs) isolated, or `none-observed`
recorded.
*Goal:* Isolate config-read and config-write PGNs one setting at a time.

```sh
export PREFIX="$(date -u +%Y%m%d-%H%M)_C_865-1030-01_250k"
./target/release/xanbus-scanner capture --source socketcan:can0 --out "${PREFIX}.log" --guided
```
- **Discipline:** Wait **15 seconds** of quiet idle before and after EVERY
  change. Change **one harmless, reversible setting**, press Enter in
  `--guided` with exact before/after values (e.g.
  `MPPT60 absorb_time_min 180->175`), wait 15 seconds, then revert
  (`175->180`) and verify the SCP displays the restored value.
- **Note Standby-gated settings (§8):** If a setting refuses to save or emits
  no write frame while `Operating`, put the device (or emulator) into
  `Standby`, retry with a `--guided` marker, and record that the setting is
  Standby-gated.
- Recommended safe test settings (reversible, non-disruptive):
  - **On MPPT 60-150 (target):** Absorb Time (−5 min then revert), Max Charge
    Current (−2 A then revert), Aux Output manual/threshold trigger, Custom
    Bulk/Float voltage (±0.1 V on offline emulator only).
  - **On XW/XW+ (secondary):** AC Qualify Time (`AcXferSwCfg` — the
    Schneider-named PGN from §7, +5 s then revert), Max Charge Rate % (−5%
    then revert), Search Mode threshold.

### Session D — 3-Point Value Sweep (scaling, endianness & encryption proof)
*Entry:* Session C isolated a candidate config frame. *Exit:* byte offset,
endianness, and linear scale/offset solved algebraically, or
encryption/framing question explicitly still open with raw frame evidence.
*Goal:* Definitively prove byte offset, endianness, linear scale/bias,
`ConcurAccCtr` behaviour, and whether config payloads are unencrypted.

- Pick **one** safe numeric setting (e.g. MPPT Absorb Time or XW AC Qualify
  Time) and set it sequentially to **3 non-equally-spaced values** (e.g.
  `10`, `25`, `55` — non-equal steps distinguish linear scaling from arbitrary
  table lookups), holding 15 seconds at each step with `--guided` markers,
  then restore the original value.
- **Pass check:** If the changed bytes satisfy
  `(raw₂ − raw₁) / (v₂ − v₁) == (raw₃ − raw₂) / (v₃ − v₂)` and any counter
  byte (`ConcurAccCtr`) increments predictably per write, config encryption is
  disproven and the exact scale/offset is solved algebraically.

### Session E — Known Load & PV Step Tests (L1/L2 & sign disambiguation)
*Entry:* Session B baseline done; load/PV switching safe. *Exit:* L1/L2
offsets, current width (`i16` vs `i32`), and sign conventions settled or
listed as still ambiguous with conflicting data.
*Goal:* Separate L1 vs L2 fields, verify current/power sign conventions, and
confirm MPPT `assoc` (`0x15` PV vs `0x03` DC output).

```sh
export PREFIX="$(date -u +%Y%m%d-%H%M)_E_865-1030-01_250k"
./target/release/xanbus-scanner capture --source socketcan:can0 --out "${PREFIX}.log" --guided
```
- Mark `baseline`, then switch on a known resistive load (~1.0–1.5 kW kettle
  or space heater, unity power factor so W ≈ VA) on **L1 only** for 30 s,
  switch off, then repeat on **L2 only** for 30 s. (A resistive load also
  proves whether `0x1F016` apparent power matches real power `V × I`.)
- If safe, briefly shade/disconnect PV input (or toggle MPPT standby) for 20 s
  to verify `0x1F0C5` `assoc=0x15` drops to ~0 A while `assoc=0x03` follows,
  and record whether battery current flips sign between net-charge and
  net-discharge.

### Session F — Passive Write-Protocol Observation (SCP vs Insight)
*Entry:* both SCP and Insight/ComBox present, or emulator equivalent.
*Exit:* SCP-vs-Insight framing compared; ACK/read-back PGNs named or absent.
*Goal:* If both an SCP and an Insight/ComBox are present, change the same
setting once from the SCP and once from Insight while recording. Compare
Source Addresses, PDU1 destination-addressed frames (`PF < 0xF0`), any J1939
TP (`0xEC00`/`0xEB00`) or fast-packet config bursts, `ConcurAccCtr`
increments across two writers, and `0xE800` ACK / read-back frames.

### Session G — Offline Device Emulator (`xanbus-emu`) + SCP Bench (write capture, no real gear)
*Entry:* Session A/B identity/status layouts & rates captured; §12 Mode 2
offline bench harness verified (~60 Ω termination, 15.0 V / 350 mA bench PSU,
zero real inverter/MPPT connected).
*Exit:* SCP discovers spoofed MPPT 60-150 and opens full config menus
(including Standby-gated menus); exercised settings list + exact count
recorded; `0xEA00` read requests, config write frames, and ACK/read-back
captured; MPPT 60-150 settings map drafted.

**Required emulator architecture (`xanbus-emu`, separate binary from `xanbus-scanner`):**
1. **Hard offline safety guard:** Requires explicit `--offline-bench-only`
   CLI flag AND listens passively for **3 seconds before transmitting a single
   frame** — immediately aborts with an error if it sees any SA advertising a
   non-SCP FGA (`0x1F014`) or periodic inverter/MPPT status (`0x1F0C5`/
   `0x1F016`), preventing accidental launch on a live system.
2. **Identity & Address Claim (`0xEE00`):** Claims a non-colliding SA with
   the captured MPPT 60-150 J1939 NAME (`ManufacturerCode`, `DeviceFunction`,
   `DeviceClass`, anonymized `UniqueNumber`) and responds to `0xEA00` requests
   for `0xEE00`, `0x1F014` (`ProdInfoSts`), `0x1F810` (`HwRevSts`), and
   `0x1F80E` (`SwVerSts`).
3. **`0xEA00` ISO Request discovery logger (key leverage!):** When the SCP
   opens a device menu, it sends `0xEA00` requests for every config PGN it
   needs to populate that menu. Logging every `0xEA00` request the SCP sends
   to the spoofed MPPT reveals the **complete config-PGN list** even before
   the first edit.
4. **Periodic status + live `Operating`/`Standby` toggle:** Replays captured
   Session B status PGNs at observed intervals, with a keystroke/CLI toggle
   between `Operating` and `Standby` (`0x1F00F` / `0x1F00E` `OpState`) so
   Standby-gated SCP settings (§8) unlock on demand.
5. **RAM-backed config state & `ConcurAccCtr` echo:** Answers config reads
   from a seeded RAM table (defaults captured in Session A/C or zeroes with
   valid length), stores received PDU1 config writes in RAM, echoes back
   updated config status / `0xE800` ACK as observed in Session C, and tracks
   `ConcurAccCtr` so the SCP accepts edits without timing out.
6. **Unified capture via SocketCAN loopback:** Run `xanbus-scanner capture
   --source socketcan:can0 --out "${PREFIX}.log" --guided` in a second
   terminal on the same `can0` — Linux SocketCAN delivers both SCP RX frames
   and `xanbus-emu` TX frames in one strictly time-ordered log (differentiated
   by Source Address).

**MPPT 60-150 53-setting sweep plan (grouped by SCP menu, 2–3 short runs):**
- **Run G1 — Basic & Charger Settings** (Operating Mode, Battery Bank, Charge
  Cycle, Bulk/Absorb/Float/Equalize voltages & times, Max Charge Current,
  Recharge Voltage/SOC).
- **Run G2 — Battery & Custom Settings** (Battery Type including Custom, Temp
  Comp coefficient, Batt Capacity, Low/High Battery cutoffs).
- **Run G3 — Aux Output, Associations & Device Setup** (Aux triggers/delays/
  polarity, DC Association, Device Name/Instance, Alarms/Faults).
- **Probe budget:** ~212 probes/model = `53 settings × 4 probes` (initial read
  + min + mid + max/restore), taking ~35 min if automated (~10 s/probe); a
  manual SCP front-panel pass takes ~60–90 min total — split across Runs
  G1–G3 and log exact exercised count in `.meta.md`.
- **Hard boundary:** Never write a captured frame to real gear from Session G.
  Real-device write is a separate gate (§2) with settings backup/rollback and
  mandatory read-back verification.

### Post-capture analysis checklist

1. Compute SHA-256 of raw `.log`, record in `.meta.md`, and archive raw `.log`
   + `.truth.csv`/photos + `.meta.md` locally (keep raw serials out of git).
2. Replay through `./target/release/xanbus-scanner decode "${PREFIX}.log"` and
   inspect every `unknown PGN`, every reassembled non-narrow payload, and
   every `UNVERIFIED` line.
3. For Sessions C/D/G, cluster frames in the ±2 s window around each `EVENT`
   marker and diff against the preceding 15 s baseline to isolate non-periodic
   config PGNs and `0xEA00` requests.
4. **Analysis automation (Step 4a — build after Session B, before C/D/G):**
   `stats` subcommand (per-PGN/SA counts, Hz rates, payload lengths, unknown
   list), `diff` subcommand (frames within ±3 s of each `EVENT` marker absent
   from baseline + 3-point linear scale/offset solver), and `redact` helper
   (anonymize `0x1F810` serials and `0xEE00` `UniqueNumber`). Every promoted
   field gets a committed redacted fixture test.

---

## 14. Open questions (bench & firmware verification targets)

| # | Question | Current state | How it gets settled |
|---|---|---|---|
| 1 | Exact 29-bit J1939 PGN/SA & NMEA 2000 fast-packet framing on target gear (XW / MPPT 60 150) | **reported** (PDLite + BerryBMS agree) | Session A/B first capture |
| 2 | `DcSrcSts2` (`0x1F0C5`) current & power sign conventions (raw signed vs `abs()` vs negated XW charge) | **unknown** (unresolved in BerryBMS) | Session B & E (charge vs discharge + PV step) |
| 3 | `AcStsRms` (`0x1F016`) apparent-power formula (`p11+pad28` vs `p11+p15`), L1/L2 offsets, and frequency scale (`/100`?) | **unknown** (inconsistent in BerryBMS) | Session B & E (L1/L2 resistive load step) |
| 4 | `BattMonSts` (`0x1F01B`) temperature units/offset (`u16/1000` vs Kelvin `0.01 K − 273.15`) | **unknown** | Session B ground-truth comparison |
| 5 | `ChgSts` (`0x1F00E`), `InvSts2` (`0x1F0BD`), `AgsSts` (`0x1F011`) enum values & remaining bit offsets | **reported** (partial leads in §16) | Session B/E |
| 6 | Config-write mechanism: PDU1 PGNs, `ConcurAccCtr` handshake, `0xE800` ACK/NACK codes, and encryption check | **unknown** | Sessions C/D/F/G (emulator bench) |
| 7 | MPPT 60 150 (`865-1030-01`) FGA string & PGN parity vs MPPT 80 600 (`865-1032`) / XW Pro | **unknown** | Session A/B on target hardware |
| 8 | Fast-packet byte-0 layout on `0x1F0BE` (>111 B): standard NMEA 2000 `3+5` (`seq<<5 \| frame_id`) vs `4+4` wrap, plus any ISO TP (`0xEC00`/`0xEB00`) usage | **inferred** (3+5 standard explains BerryBMS chunk-16 wrap, §7) | Session B raw frame inspection |
| 9 | DeviceFunction / DeviceClass values in `0xEE00` ISO Address Claim per Schneider product | **unknown** | Session A |
| 10 | Pin 4/5 CAN_L/CAN_H polarity conflict (§5) | **verified** (Schneider 4=L/5=H) vs 1 forum conflict | Pre-flight DMM check (§12) |
| 11 | 250 vs 256 kbps and 40 m vs 1000 m doc conflicts in MPPT Disconnect RS guide (§5/§6) | **inferred** (likely doc typo) | First capture (250 kbps) |
| 12 | Hibernate / network-power sleep behaviour; whether the bus goes quiet | **unknown** | Extended idle capture |
| 13 | Bench hardware inventory on hand (exact SCP/inverter/MPPT models + firmware) | **unknown** | Kiel confirms before Session A |
| 14 | Identity under pure listen-only (BerryBMS transmits `0xEA00` ISO Requests) | **unknown** | Session A; explicit transmit decision if absent |
| 15 | SH-C30G purchase + bench behaviour (isolation, gs_usb, 24 MHz crystal firmware, termination switch) | **reported** (specs only) | Kiel orders; §12 bring-up check |
| 16 | Emulator acceptance: will SCP offer full menus to a spoofed MPPT 60-150 (and which `0xEA00` config PGNs does it request)? | **unknown** | Session G |
| 17 | Which MPPT 60-150 settings require `Standby` mode (`OpState`) before SCP enables editing / before hardware accepts writes? | **inferred** (ComBox guide §8) | Session G (`Operating` vs `Standby` toggle) |
| 18 | `AcStsRms` (`0x1F016`) AC current width (`i16` mA overflows >32.767 A vs `i32`/`u32` at `@9..13` / `@34..38`) & Xanbus N/A sentinel bytes (`0xFF..` vs `0x7F..`) | **unknown** (`narrow.rs` lacks N/A guard) | Session B & E raw payload inspection |

*(Resolved since Dec 16: PDLite decompiled §15; BerryBMS audited §16; SCP
firmware `.xf0` encrypted/dead end §2; adapter shortlist §12; `cod-xio/XanBus2CAN`
flagged false lead §10.)*

## 14a. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| 15 V on RJ45 / miswired tap or SH-C30G `+5 V` tied to bus | Destroyed port/adapter/SCP | Mode 1: insulate pins 1/2/7, leave `+5 V` open, DMM checks §12; Mode 2: pre-set 15.0 V / 350 mA PSU, verify polarity before plugging SCP |
| Third terminator / wrong polarity / 125 vs 250 kbps / pre-Sept 2026 SH-C30G RC clock drift | Error frames, corrupt or empty capture | Termination check (~60 Ω), polarity DMM, `candump -e` health check, verify SH-C30G 24 MHz crystal firmware |
| `slcan.rs` `O\r` ACKing | Not listen-only on live bus | Step 3a fix; SocketCAN `listen-only on` until then |
| Fast-packet 4+4 bug in `narrow.rs:80` | Chunk 16 resets reassembly on >111 B PGNs (`0x1F0BE`, long config PGNs) | Step 3b fix to standard 3+5 (`& 0x1F`) + >111 B unit test before Session B |
| Emulator accidentally run on production bus | Address conflicts, config writes to real gear | Separate binary `xanbus-emu`, `--offline-bench-only` flag, 3 s pre-TX listen guard aborting on any non-SCP FGA (§2 / Session G) |
| Writing unobserved frames or skipping Standby / read-back | Bricked/misconfigured device, silent out-of-range ignore (`503-0248-01-01`), warranty | Write gate §2; test Standby vs Operating in Session G; backup/rollback; mandatory read-back compare |
| GPL/proprietary contamination | Licence conflict | Clean-room facts only; no vendor binaries in repo |
| Serial leakage in logs/fixtures | Privacy | Redact `0x1F810`/`0xEE00` (`rg` check §13); raw logs local |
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
`0x1F0C5`, `0x1F0C6`, `0x1F80E`, `0x1F810` *(note: additional multi-frame
PDLite PGNs such as `0x1F003`, `0x1F006`, `0x1F00F`, and PDU1 config PGNs
`0x10100`/`0x10200`/`0x1DD00` are not yet in `FAST_PACKET_PGNS` and need
inspection in Session B/C)*.
- **Standard NMEA 2000 layout (ISO 11783 / CANboat):**
  - Frame 0: `byte[0] = (seq << 5) | 0` (3-bit sequence `[7:5]`, 5-bit frame
    counter `[4:0]`, max 32 chunks = `6 + 31 × 7 = 223 B`),
    `byte[1] = total_len`, payload starts at `byte[2]` (up to 6 bytes).
  - Continuation frames: `byte[0] = (seq << 5) | frame_id` (`frame_id` 1..31),
    payload starts at `byte[1]` (up to 7 bytes).
- **Bug caught in current `xanbus-scanner/src/narrow.rs:80` (Step 3b fix):**
  BerryBMS masked byte 0 as 4+4 bits (`& 0x0F` / `>> 4`) and noted `0x1F0BE`
  exceeded 16 chunks (>111 B). Under standard 3+5 framing, chunk 16 has
  `frame_id = 0x10`, so `& 0x0F` returns `0` — causing `narrow.rs:80-98` to
  **discard chunks 0..15 and start a bogus partial** using chunk 16's byte 1
  as `total_len`! Fix `narrow.rs:80` to `b & 0x1F` (and `seq = b >> 5`) in
  Step 3b and confirm on live `0x1F0BE` chunks in Session B.
- **Additional `cmd_decode` gap (Step 3b):** `main.rs:187-203` discards the
  reassembled payload whenever `decode_message` returns `None` (`0x1F0BE`,
  `0x1F0C4`, `0x1F0C6`, `0x1F80E`), printing only the final 8-byte chunk.

### Narrow-decoded PGNs (9 total — 4 new beyond PDLite + 5 overlapping)

| PGN | Name | Framing / len | UNVERIFIED layout facts | Known caveats to settle on bench |
|---|---|---|---|---|
| `0x1F014` | Product Information Status (`ProdInfoSts`) | Fast-packet, 48 B | `DeviceName` NUL-str `@1..17`, `FGA` NUL-str `@17..29` | Known FGAs: `865-1032` (MPPT 80), `865-1050`/`-01` (SCP), `865-1060-01` (AGS), `865-1080-01` (BattMon), `865-6848-01`/`-21` (XW+/Pro); **MPPT 60 150 FGA (`865-1030-01`) unverified** |
| `0x1F810` | Hardware Revision Status (`HwRevSts`) | Fast-packet, 27 B | `SerialNumber` NUL-str from `@6` | Bytes `0..6` undecoded; **redact serials before committing logs** |
| `0x1F0C5` | DC Source Status 2 (`DcSrcSts2`) | Fast-packet, 27 B | `@0` status, `@1` assoc (`0x15`=PV in, `0x03`=DC/batt), `@2` u32 mV, `@6` i32 mA, `@10` i32 W | **Sign conventions unresolved** (source used `abs()` for MPPT and `-i` for XW charge); guard `0xFFFF_FFFF` N/A sentinel (currently prints `-0.001 V`) |
| `0x1F016` | AC Status RMS (`AcStsRms`) | Fast-packet, 55 B / 83 B | `@0` status, `@1` assoc (`0x13`=AC2/gen, `0x33`=AC out, `0x43`=AC1/grid), `@5` L1 u32 mV, `@9` L1 i16 mA, `@14` gen freq i16, `@18` p11 i16, `@22` p15 i16, `@30` L2 u32 mV, `@34` L2 i16 mA, `@39` load freq i16, `@43` pad28 i16 | **Apparent-power formula conflict** (`p11+pad28` on 55 B vs `p11+p15` on 83 B); **`i16` mA overflows >32.767 A** (check whether `@9..13`/`@34..38` are `i32`/`u32` mA); freq `/100` tentative; `Display` in `narrow.rs` omits V/I/freq (Step 3b) |
| `0x1F01B` | Battery Monitor Status (`BattMonSts`) | Fast-packet, 41 B | `@0` status, `@1` assoc, `@2` u32 mV, `@6` i32 mA, `@10` temp u16, `@12` cap_removed u16 Ah, `@14` cap_rem u16 Ah, `@16` SOC i8 %, `@18` TTD u16 min | Verify temperature scale (`u16/1000` vs Kelvin offset) & `0xFFFF` N/A sentinel (currently prints `65.535 C`) |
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
- https://canboat.github.io/canboat/canboat.html *(NMEA 2000 3+5 fast-packet, `0xEA00` ISO Request, `0xE800` ISO ACK, `0xEC00`/`0xEB00` ISO TP)*
- https://www.rvia.org/rv-c/rv-c-dgn-table
- https://github.com/ngustas/esphome-xantrex-xc2000-can
- https://github.com/extrafu/berrybms *(GPL-3.0-or-later; clean-room protocol facts only — §16)*
- https://community.openenergymonitor.org/t/connectivity-to-schneider-xw-and-xanbus/8717
- https://www.solarpaneltalk.com/forum/solar-panels-for-home/solar-panel-installation/2976-monitoring-the-system

Modbus maps / HA:
- https://community.home-assistant.io/t/schneider-electric-solar-tcp-modbus-integration/312604
- https://diysolarforum.com/threads/all-modbus-maps-and-schneider-xw-6848-pro-integration-into-home-assistant-via-modbus-tcp.62707/
- https://diysolarforum.com/attachments/503-0248-01-01_reva-4_modbus_map_mppt60_device-pdf.148794/ *(MPPT 60 150 Rev A.4 Modbus map — silent out-of-range write warning §8)*
- https://modbusconnect.com/configurations/schneider-conext-battery-monitor

Prior work / tools / adapters:
- https://forum.solar-electric.com/discussion/4442/freeware-xantrex-xw-monitoring-software-available
- https://forum.outbackpower.com/viewtopic.php?t=4070
- https://www.mail-archive.com/re-wrenches@lists.re-wrenches.org/msg21927.html
- https://midniteftp.com/forum/index.php?action=printpage;topic=9790.0;images
- https://github.com/dsdtech-official/can-adapters *(SH-C30G open schematics CERN-OHL-S-2.0 & 24 MHz crystal candleLight firmware)*
- http://Canable.io/getting-started.html

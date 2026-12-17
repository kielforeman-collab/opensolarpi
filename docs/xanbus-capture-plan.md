# Xanbus research dossier & capture-program plan

Compiled Dec 16–17, 2026. Direction (Kiel, Dec 16, 2026): Xanbus scanning is a
**separate data-gathering program**, not part of OpenSolarPi. Gather the data
first; incorporate it into OpenSolarPi later as a profile/map. Do not depend on
Schneider Conext/Insight gateway hardware — it is discontinuing, and losing
that box must not mean losing monitoring/config access.

Confidence labels used throughout:
- **verified** — primary source (Schneider/Xantrex manual, datasheet, release
  notes) or multiple independent corroborations.
- **reported** — single secondary source (forum, blog, vendor page).
- **inferred** — our reasoning from verified facts; labelled as such.
- **unknown** — no source found; bench capture or firmware mining must settle it.

---

## 1. Executive summary

- Xanbus is Xantrex's proprietary CAN-based peer-to-peer network for
  inverter/chargers, MPPT charge controllers, and accessories (SCP, AGS,
  battery monitor, gateways). **verified**
- Physically it is ordinary CAN on CAT5/RJ45: pin 4 = CAN_L, pin 5 = CAN_H,
  other pins carry 15 V network power. Default bit rate 250 kbps (125 kbps
  selectable). Daisy-chain, 120 Ω terminator at each end. **verified**
- Messages are named as PGNs (J1939-style), e.g. `AcXferSwCfg` in Schneider
  release notes, which strongly suggests 29-bit extended IDs carrying a
  parameter group number + source address, RV-C/J1939-adjacent. **verified**
  (PGN naming) / **inferred** (ID layout)
- Schneider publishes full Modbus register maps for every Xanbus device (the
  maps the ComBox/Gateway/Insight boxes expose over Modbus TCP/RS485). That is
  the target vocabulary for decoding captured frames. **verified**
- The whole Conext line is being discontinued: Conext Gateway discontinued
  2019 (rebranded InsightFacility), InsightFacility itself "to be discontinued
  Jul 1, 2025", ComBox has an unpatched exposed-credentials CVE with no fix
  coming. This validates Kiel's no-gateway-dependency direction. **verified**
- Prior art: Dan Lenox deciphered Xanbus circa 2009 (closed source, gone);
  Tom Lightfoot built the original protocol at Xantrex (architecture described,
  no spec); **Gather Energy (2026) commercially reads AND writes Xanbus
  directly from a Victron Cerbo GX with no ComBox/Gateway** — proof the bus is
  decodable and writable by a third party today. **reported** (vendor page)
- No open-source Xanbus decoder was found on GitHub as of Dec 2026. Adjacent
  open work exists for RV-C DGNs and for Modbus-via-gateway. **reported**
- Encryption: one forum claim of serial-keyed encryption for config/control;
  against it: Lenox read the bus with a generic adapter in 2009, warranty-void
  language was policy (implying writes were technically possible), and Gather
  Energy writes settings today with read-back confirmation. Working assumption
  remains proprietary-but-not-encrypted; bench capture settles it. **unknown**

## 2. Plan

Build order:
1. **SCP firmware mining** — Kiel's HP laptop has a Conext SCP firmware zip
   (directed Dec 16: unpack + Ghidra). Look for PGN tables, message names,
   scaling constants, menu XML remnants. Not yet done.
2. **Capture tool (separate program)** — SocketCAN-based, listen-only first,
   records clean timestamped frames; guided session mode so each frame ties to
   the single setting changed. Kiel's method: with an SCP, change one setting
   at a time and listen; or via Insight portal, hit settings while listening.
   AI scan/analysis estimate: roughly 1–3 hours, not days (Kiel).
3. **Guided capture session** — baseline idle capture, then one-setting-at-a-
   time changes, then power events (bulk/absorb/float transitions, generator
   start, faults if safely inducible).
4. **Decode/map** — cluster frames by ID, diff against baseline, cross-check
   values against the public Modbus maps and the RV-C DGN table.
5. **Incorporate** — OpenSolarPi profile from the decoded map, marked
   unverified until live-confirmed (standing rule).

Safety rules for capture work:
- Listen-only until decoding is understood; never transmit onto a live system
  powering loads. **inferred** (standard CAN RE practice)
- Firmware-update traffic is out of scope for replay; devices enter standby
  and stop power conversion during updates. **verified**
- The bus carries 15 V on non-CAN pins; a miswired adapter or an ethernet
  port can be damaged. Isolated CAN adapter preferred. **verified** (power) /
  **inferred** (isolation preference)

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
  pages already mark InsightHome/Facility/Gateway discontinued.
  **verified**
- Conext ComBox (865-1058): security notification SEVD-2021-257-04 states no
  firmware update will be provided for exposed-credentials flaw
  CVE-2021-22798. **verified** (via Gather Energy citation of Schneider docs)
- Gateway/InsightHome/Facility had CVE-2023-29410 (authenticated RCE/backdoor,
  CVSS 7.2), fixed in v1.17 build 079; current firmware v1.18-BN41.
  **verified**
- Gather Energy (NL) states Schneider is exiting off-grid solar; discontinued
  list covers XW+, MPPT 60/80, Gateway, ComBox, and even replacements XW Pro
  and InsightHome/Facility. **reported**

## 4. Device catalogue (Xanbus-enabled)

Schneider Conext (865-xxxx), from datasheets/owner's guides **verified**:

| Device | Part number(s) | Notes |
|---|---|---|
| Conext XW (orig) | 865-1000 (XW6048-NA), 865-1005 (XW4548), 865-1010 (XW4024) | 2007-era; firmware release notes 975-0604 |
| Conext XW+ | 865-6848-01 (6848 NA), 865-5548-01, 865-7048-61 / 865-8548-61 (IEC) | |
| Conext XW Pro | 865-6848-21 (6848 NA), 865-8548-55 (IEC) | Quick Fit variants -21HPS/-21LPS/-21QF |
| Conext SW | 865-2524 / 865-4024 / 865-4048 (UL), -55/-61 suffixes (IEC) | |
| Conext MPPT 60 150 | 865-1030-1 (also printed 865-1030-01) | 3500 W @48 V, 150 Voc max; 12–60 V battery |
| Conext MPPT 80 600 | 865-1032 | 4800 W @48 V, 600 Voc max |
| Conext MPPT 100 600 | 865-1034 | 6000 W @48 V |
| Conext SCP | 865-1050-01 | 128×64 LCD; draws max 3 W network power; discontinued per InsightFacility guide |
| Conext AGS | 865-1060-01 | automatic generator start |
| Conext Battery Monitor | 865-1080-01 | |
| Conext ComBox | 865-1058 (also 865-1058-01) | Modbus gateway + web UI + firmware storage; up to 20 Xanbus devices per Schneider product page |
| Conext Gateway | 865-0329 | discontinued 2019 → InsightFacility |
| InsightHome | 865-0330 | residential edge device |
| InsightFacility | 865-0335 | large residential/commercial; discontinuing Jul 2025 |
| Conext Configuration Tool | 865-1155-01 | PC software + USB dongle |
| MPPT Disconnect RS | (990-91313 guide) | rapid-shutdown disconnect, Xanbus ports |
| Conext RL / TL / CL | various | grid-tie; RL needs Gateway/ComBox system data per Gather Energy |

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

## 5. Physical layer

- **Cable:** standard CAT5/CAT5e straight-through patch cable, RJ45, T568A.
  Do not use crossover. Minimum cable length 6 ft (1.8 m) per XW+ install
  guide. **verified**
- **Pinout** (Schneider tech note "Powering Xanbus network" + Discover LYNK II
  manual) **verified**:
  - Pin 4 = CAN_L (blue), pin 5 = CAN_H (white/blue)
  - Pins 1, 2, 7 = NET_S positive (network power)
  - Pins 3, 6, 8 = NET_C negative
  - ⚠️ Conflict: one RV forum report says pins 4(H)/5(L). The Schneider tech
    note and Discover manual both say 4 = CAN_L, 5 = CAN_H. Trust the tech
    note; verify with a meter/scope on first bench contact. CAN still
    "works" swapped only in the sense of error frames — a swapped capture
    adapter sees nothing valid, which is itself a quick test.
- **Network power:** 15 VDC / 200 mA per device budget (SCP guide); SCP draws
  max 3 W. Charge controller embedded supply provides up to 7 W (one SCP +
  AGS). MPPT aux supply variant: configurable 5–13 V, up to 200 mA, cycles
  once every 24 h (tech note). Config Tool dongle is self-powered by Xanbus,
  with DC input for standalone devices like AGS. **verified**
  - Lenox-era warning: ~12–15 V present; plugging into a PC ethernet port
    will likely blow the port. **reported**
- **Topology:** daisy-chain (each device two ports) or multi-drop backbone
  (original Xanbus System Installation Guide 975-0136). No rings/loops.
  Removing a daisy-chained device breaks the network until bridged.
  **verified**
- **Termination:** 120 Ω terminator plug at each end of the chain; two
  required. One-terminator operation degrades signal quality and is "not
  supported" (Xantrex), though forum reports say it still works.
  **verified** / **reported**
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
- Capture implication: try 250000 first, 125000 second. **inferred**

## 7. Protocol architecture: PGNs, J1939, RV-C

- **Peer-to-peer broadcast:** all devices broadcast status to all others
  (Lightfoot). Message set defined in a database; Python scripts generated C
  headers/code for embedded devices; SCP screens/menus generated from XML +
  the same database. **reported** (first-hand account)
- **PGN naming verified:** XW software release notes (975-0604-01-01) state
  AC qualify time "is now adjustable (10s–655s) via Xantrex Xanbus PGN
  AcXferSwCfg". PGN = Parameter Group Number, J1939 terminology. Only named
  PGN found in public documents so far. **verified**
- **ID layout inferred:** J1939/RV-C/NMEA 2000 style 29-bit extended IDs
  (priority + PGN + source address), 8-byte frames. Supporting: NeverDie BMS
  protocol doc claims its 250 kbps, 29-bit, 8-byte messages are "formatted
  for compatibility with RV-C, J1939, NMEA2000 and XanBus networks".
  **reported** / **inferred** — first capture confirms ID width immediately.
- **"Modbus over CAN"** (Lenox-era forum description) vs PGN naming: possibly
  two layers — PGN broadcast status + Modbus-like config transactions — or
  loose language for "register-ish data over CAN". **unknown**
- **RV-C side channel:** Xantrex Freedom XC Pro / SW RV-C variants speak
  standard RV-C DGNs; RVIA publishes the DGN table (INVERTER_STATUS 1FFD4,
  CHARGER_STATUS 1FFC7, etc.). Open ESPHome decoder exists
  (ngustas/esphome-xantrex-xc2000-can) with byte layouts validated on
  hardware, including working charger config/enable writes. If Xanbus PGNs
  mirror RV-C DGN numbering, the public table is a Rosetta stone; if not,
  the scaling conventions (e.g. temp raw/32 − 273) may still transfer.
  **verified** (RV-C side) / **inferred** (overlap)
- **SilverLeaf** (RV) commercially decodes Xanbus in RV-C networks (TM-102);
  Xantrex inverter on RJ45 does not speak RV-C, SilverLeaf translates.
  **reported**
- **Addressing:** Modbus-side configs show "Bus ID" and "Bus address" per
  device (e.g. XW6848 Bus ID 2, Bus address 1 → Modbus slave 10; MPPT60
  Bus address 2 → slave 30). Suggests Xanbus devices carry a bus address
  assigned at install, likely the source-address byte in the CAN ID.
  **reported** / **inferred**
- **Device identity enforcement:** ClassicBridge found the ComBox dictates
  device identity and register map on its RS485/Modbus side; no dynamic
  device types; no MPPT device type exposed to third parties (only Conext RL
  with 3 PV registers). That is gateway-side behaviour; whether Xanbus itself
  enforces identity is **unknown**.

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
identity block at 0x0000 (Device Name str16), 0x000A FGA Number str20,
0x0014 Unique ID str20, 0x001E Firmware Version, 0x0028 Modbus Address,
0x0029 Device Number; measurements as uint32/sint32 with 0.001 scaling
(e.g. battery volts/amps); config/status rows with type, units, scale,
offset, access. Holding registers; ComBox writes strings with FC 0x10.
Byte order configurable (MSB first setting noted in HA configs).

Gateway Modbus behaviour **reported**: TCP port 502 (ComBox default) and/or
503 (Gateway/Insight configs); unit IDs assigned per device type at install
(XW ~10/11, SW 90, MPPT60 30/31, MPPT100 170, ComBox 201, Gateway itself 1);
addresses must be read from the gateway's Modbus Address List. HA users do
read AND write (e.g. charger on/off) via gateway Modbus today.

## 9. Config tools & firmware updates

- **XWConfig / XWConfigPro** (free Windows software) + Config Tool dongle
  865-1155-01 (Apox CAN-USB; Lenox sold the same Apox hardware with DB9
  instead of RJ45, ~US$125; XWConfig talked to it). Firmware files staged in
  `%AppData%\XWConfig\Firmware` (or CnxtCfgTool). **verified**/**reported**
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

## 10. Prior work by others

### Dan Lenox / PowerDashboard / PDLite (~2009–2011)
Deciphered Xanbus, sold Apox CAN-USB adapters + RJ45 adapter, PowerDashboard
(paid, to v2.1.0.0) and free PDLite via briery.com/downloads.html; based in
West Virginia, own wind/solar system; forum presence as "dlenox" ends
~2011. Closed source. No archive.org capture of briery.com was confirmed in
this research pass (search surfaced no archived copy; direct Wayback fetch
was blocked) — retry via Wayback CDX when starting. **reported**

### Tom Lightfoot
Xantrex contractor from 2002; helped develop XanBus; built message database +
Python code generation, PyXanBus, XWConfig, calibration tool, Modbus tester,
Conext View. Page confirms architecture; no protocol spec published.
**reported** (first-hand)

### Gather Energy — Dashboard Revival (2026) ⭐ key finding
Dutch company; Cerbo GX connects **straight to the Xanbus network**, replaces
ComBox/Gateway, auto-discovers inverters/chargers, publishes to Victron VRM,
remote settings changes "written, read back and confirmed against the
hardware". Supported: XW/XW+/XW Pro, MPPT 60/80/100, RL (with gateway for
system data). Two live demo sites. Closed/commercial, quote-based.
This proves a third party has fully decoded Xanbus read+write in 2026 and
that no serial-keyed encryption blocks it in practice. **reported** (vendor
claims; live demos linked)

### ClassicBridge (MidNite forum)
ESP32 bridge presenting a MidNite Classic as a fake Conext RL to a ComBox
over RS485 using Schneider register format/scale/offsets. Findings in §7.
Gateway-side only; did not decode Xanbus itself. **reported**

### SilverLeaf (RV)
Commercial Xanbus→RV-C translation in coaches. **reported**

### Home Assistant / DIY Solar Forum
Extensive Modbus-TCP YAML via ComBox/Gateway/Insight (unit IDs §8), a Python
script generating HA YAML from the Modbus map PDFs (Maxwell175, 2025), a
HACS integration claim (Smarter.Homes/csmadeit, Modbus via Gateway), Node-RED
flows. All gateway-dependent — exactly what Kiel wants to avoid. **reported**

### OpenEnergyMonitor community
Thread collecting cracking attempts; serial-keyed encryption claim (§11);
most participants settled for ComBox Modbus. **reported**

### GitHub
No open-source Xanbus decoder found. Adjacent: ngustas/esphome-xantrex-xc2000-can
(RV-C), RV-C DGN libraries, HA Modbus configs. **reported**

## 11. Encryption claims — for and against

For: OEM forum poster claims Schneider implemented encryption keyed off
device serial numbers to prevent third-party configuration/control, and that
cracking it voids warranty. **reported, single source, no detail**

Against:
- Lenox read Xanbus with a generic Apox adapter and his own software in 2009.
- Era statements frame third-party setting changes as warranty policy, which
  implies technical possibility.
- Gather Energy writes settings over raw Xanbus in 2026 with read-back.
- Firmware updates traverse Xanbus from a generic dongle.
- Kiel's position (Dec 16): proprietary, not encrypted; sniffable.

Verdict: **unknown** until first capture; evidence weights toward plain
frames, possibly with a config-write handshake/checksum that looks like
"encryption" from outside. Capture plan must include a config-change
sequence early to settle this.

## 12. Capture hardware shopping list

Requirements: classical CAN, 250/125 kbps, listen-only mode, SocketCAN on
Linux preferred, galvanic isolation preferred (15 V network power on
adjacent pins; unknown ground offsets between power system and capture PC).

- **CANable 2.0 / CANable Pro** (canable.io): open-source, candleLight
  firmware → native SocketCAN via gs_usb; slcan fallback (`-s5` = 250k,
  `-s4` = 125k); switchable onboard termination (disable it — bus already
  terminated); Pro/clone isolated variants exist. ~US$30–55. **reported**
- **Waveshare MCP2515 CAN HAT** (Pi): SocketCAN via dtoverlay; check
  isolation variant. **reported**
- **PEAK PCAN-USB** (isolated versions): SocketCAN support, pricier.
  **reported**
- **Apox CAN-USB** (historical): what Xantrex/Lenox shipped; if one turns up
  used, XWConfig compatibility is a bonus. Availability **unknown**.
- Cable: sacrificial CAT5 patch lead, cut, only pins 4/5 (+ optionally pin
  3/6/8 ground reference through isolation) to adapter; never connect pins
  1/2/7 to the adapter. RJ45 breakout board is cleaner. **inferred**
- Software: `can-utils` (candump/cansniffer/canplayer), Wireshark (SocketCAN
  + J1939 dissector), python-can. Bring-up:
  `ip link set can0 up type can bitrate 250000 listen-only on`, then
  `candump -L can0`. **verified** (standard SocketCAN practice)

## 13. Open questions

1. CAN ID width/layout: 29-bit J1939-style? PGN position? Source address =
   bus address? (first capture)
2. Do PGNs mirror RV-C DGN numbers? (first capture + DGN table diff)
3. Config-write mechanism: plain PGN writes, Modbus-like transactions,
   handshake/checksum, or actual encryption? (§11)
4. Broadcast rates per message; event-driven vs periodic status.
5. Device discovery/announcement on power-up; address assignment/conflict.
6. Which Schneider devices does Kiel have bench access to (SCP model/part
   number, MPPT, inverter)? SCP firmware zip identity/version on the HP.
7. 250 vs 256 kbps and 40 m vs 1000 m documentation conflicts (§5/§6).
8. Pin 4/5 polarity conflict (§5) — meter check.
9. Hibernate/network-power behaviour; does the bus sleep?
10. Gather Energy: any public technical detail, talks, or repos behind the
    product? Worth a deeper look before building.
11. Wayback: briery.com captures (FAQ, PDLite download) via CDX API.

## 14. Sources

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

Protocol / PGN / RV-C:
- https://www.tomlightfoot.ca/engineering/xantrex/
- https://manualzilla.com/doc/7362179/schneider-electric-xantrex-%E2%84%A2-xw-software-release-notes
- https://www.rvia.org/rv-c/rv-c-dgn-table
- https://github.com/ngustas/esphome-xantrex-xc2000-can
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
  This is the Lawicel/SLCAN command dialect: S5 = 250 kbit/s CAN,
  X1 = extended (29-bit) frames, Z0 = timestamps off. **Confirms 250 kbps +
  29-bit IDs from a working third-party implementation.**
- Also supported: "EasySync CanUSB" / "EasySync Can232" dongles.
- `D2XXAccess.CAN_USB` talks to the Apox dongle directly via FTDI D2XX at
  57600 baud, with a binary (nibble-swapped) frame format and single-byte
  commands (e.g. `R` 0x52, `B` 0x42). The app is receive/monitor-oriented;
  no Xanbus config-write path was found in PDLite.

### Frame / header model

- J1939-style: header carries Priority (3 bits), reserved bits, PGN
  (17 bits read), Source Address (8 bits), DLC (4 bits). PacketFormat
  distinguishes PDU1 (destination-specific, DA = low PGN byte) from PDU2
  (broadcast, GE = low PGN byte); PGN masked with `0xFFF00` for PDU1.
- Multi-segment (transport-protocol-style) reassembly exists: messages are
  sequences of segments with Sequence/FrameNumber/TotalBytes tracking;
  handlers warn on "truncated message, # segments=".
- Payload fields are read sequentially from a bit cursor; multi-byte
  integers are **little-endian**; bit fields via a GetBits reader.
- Device discovery via PGN `0xEE00` ISO Address Claim with J1939 NAME
  fields: UniqueNumber, ManufacturerCode, DeviceInstance (upper/lower),
  DeviceFunction, DeviceClass, SystemInstance, IndustryGroup,
  SelfCfgAddr. Nodes are tracked by source address (SA) and typed as
  inverter / charge controller / battery bank etc.

### PGN catalogue implemented in PDLite (20 messages)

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
(0x1F000–0x1FFFF) plus PDU1 config messages (0x10100/0x10200/0x1DD00) and
the standard address-claim PGN — consistent with the RV-C/J1939-adjacent
architecture hypothesised in §7, now with concrete numbers.

### Scaling examples (from Process methods)

- 0x1F0C4 Battery Status: sequential reads Int16, Int8, Int32×0.001,
  Int32×0.001, UInt32, UInt32×0.001, Int8, UInt16×0.01, … — i.e.
  milli-unit scaling (mV/mA/mW) on 32-bit fields, centi-units on one
  16-bit field. Exact field-to-read mapping needs the Print() order
  cross-checked per class; do this when building the decoder, against
  live frames.
- 0x1F0C5 DC Source Status: Int8×3, Int32×0.001, Int32×0.001, Int32,
  bit fields, UInt16.
- 0x1F00E Charger Status: Int16, UInt8, Int32×0.001, Int32×0.001, …
- Sanity checks in code: battery power validated against V×I
  ("Invalid watts specified … corrupt message?"), DcSrcId checked against
  expected device role per SA.

### What this settles / what remains unknown

- Settled (reported): 250 kbps, 29-bit extended IDs, J1939 PGN/SA
  addressing, little-endian payloads, milli-unit scaling, address-claim
  discovery, multi-segment transport, read-only monitoring by a generic
  adapter in 2009 — further evidence against bus encryption for status.
- Unknown: exact bit offsets for every field (recoverable from the
  decompile with more time, or from live capture using this catalogue as
  the Rosetta stone); config/write transactions (PDLite doesn't write);
  whether newer Conext gear (XW Pro, MPPT 100) uses identical PGNs;
  DeviceFunction/DeviceClass code values per product.

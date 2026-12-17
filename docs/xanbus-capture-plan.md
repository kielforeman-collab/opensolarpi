# Xanbus capture program — plan (Dec 16, 2026)

Kiel's direction: Xanbus scanning is a **separate program**, not part of OpenSolarPi.
Goal is data gathering first; once the data exists, incorporate it into OpenSolarPi
as a profile/map. Do not depend on Schneider Conext/Insight gateway hardware
(discontinuing; failure would lose monitoring/config access).

## Facts established
- Xanbus is proprietary, **not encrypted** — it can be sniffed and decoded.
- Kiel's HP laptop has a Conext SCP firmware zip (directed Dec 16: unpack +
  reverse-engineer with Ghidra for Modbus/Xanbus mapping clues; not yet done).
- Mapping method (Kiel): with an SCP, change one setting at a time and listen to
  what it sends; or via Insight portal, hit settings while listening to the bus.
  AI scan/analysis estimate: roughly 1–3 hours, not days.

## Build order
1. **SCP firmware mining** — locate zip on HP, unpack, Ghidra analysis for frame
   structure / register mapping clues.
2. **Capture tool (separate program)** — records clean, timestamped bus frames;
   guided session mode so each frame ties to the single setting changed.
3. **Guided capture session** — Kiel flips settings one at a time while it records.
4. **Decode/map** — analysis of captured dataset into a register map.
5. **Incorporate** — OpenSolarPi profile from the decoded map (unverified until
   live-confirmed, per standing rule).

## Open questions
- Physical interface to the bus (adapter hardware, wiring, baud/framing — from
  firmware mining + bench check).
- Which Schneider devices Kiel has bench access to (SCP, MPPT, inverter models).

## Prior work by others (researched Dec 16, 2026)
- **Dan Lenox / PowerDashboard + PDLite (briery.com, ~2009-2011):** deciphered
  Xanbus, sold Apox CAN-USB adapters (same hardware Xantrex sold, DB9 vs RJ45);
  XWConfig software talked to the Apox adapter. Closed-source, site likely dead —
  check archive.org for docs/FAQ. Xanbus described as "Modbus over CAN".
  Electrical: bus carries ~12-15 V, devices daisy-chained, 120 ohm termination
  each end — do NOT plug into an ethernet port.
- **Tom Lightfoot (tomlightfoot.ca):** original Xantrex contractor who helped
  develop XanBus (CAN-based, peer-to-peer broadcast status), built the message
  database + Python code generation, PyXanBus, XWConfig, Conext View. His page
  confirms architecture; no protocol spec published.
- **OpenEnergyMonitor community thread:** collects prior cracking attempts;
  one poster claims Schneider implemented encryption keyed off device serial
  numbers for config/control (conflicts with our working assumption of
  proprietary-but-not-encrypted — verify on the bench; read-only broadcast
  status may still be plain). Most people gave up and used ComBox/Gateway Modbus.
- **Schneider's own Modbus maps are public:** "Conext Modbus Maps" zip
  (503-0244..0262 Rev A.4) covers XW, SW, AGS, MPPT60, MPPT80, SCP, ComBox,
  Battery Monitor — the register semantics the gateway exposes. These are the
  target vocabulary for decoding Xanbus frames.
- **ClassicBridge (MidNite forum):** ESP32 bridge faking a Conext RL profile to
  a ComBox over RS485; found ComBox dictates device identity/register map, no
  dynamic device types, no MPPT device type exposed.
- **SilverLeaf (RV):** commercial decoder of Xanbus in RV-C networks; Xanbus on
  RJ45 pins 4(H)/5(L) per RV forum reports.
- **Home Assistant community:** extensive Modbus-TCP configs via ComBox/Gateway
  (unit IDs: XW ~11, MPPT60 30/31, ComBox 201) — useful register cross-checks.
- No open-source Xanbus decoder found on GitHub as of Dec 2026.

## Protocol facts gathered (Dec 16, 2026)
- **Physical:** CAN bus over standard CAT5/5e straight-through, RJ45, T568A.
  Daisy-chain, terminator plug at each end (120 ohm across pins 4-5; bus
  reportedly still works with one terminator missing).
- **Pinout (Schneider tech note + Discover LYNK II manual):**
  pin 4 = CAN_L (blue), pin 5 = CAN_H (white/blue);
  pins 1, 2, 7 = NET_S positive (network power, 15 VDC/200 mA per device;
  SCP draws max 3 W); pins 3, 6, 8 = NET_C negative.
  Aux supply variant: 5-13 V, up to 200 mA, cycles every 24 h.
- **Bit rate:** 250 kbps default, 125 kbps selectable (ComBox/Gateway setting;
  GT inverters needed a converter tool). NOT 500 kbps — that figure is the
  separate BMS CAN port on Conext Gateway/Insight, a common confusion.
- **Architecture:** peer-to-peer broadcast (Lightfoot): every device broadcasts
  status to all others; message set defined in a database, C code generated
  from it; SCP menus generated from XML + same database.
- **Message naming is PGN-based** (J1939-style): release notes reference
  "Xanbus PGN AcXferSwCfg" for AC transfer switch config. Suggests 29-bit
  extended IDs with PGN + source address structure, RV-C/J1939-adjacent
  (NeverDie BMS claims message compatibility with RV-C, J1939, NMEA2000 and
  XanBus at 250 kbps, 29-bit, 8-byte frames). Verify ID width on first capture.
- **"Modbus over CAN"** (Lenox-era description) vs PGN naming: possibly two
  layers — PGN broadcast status + Modbus-like config transactions. The public
  Conext Modbus maps (503-0244..0262) give register semantics either way.
- **Tools that existed:** XWConfig / XWConfigPro (free, Windows), XDT (more
  powerful, "capable of causing havoc"), Config Tool dongle 865-1155-01
  (Apox CAN-USB, self-powered by Xanbus), PyXanBus (internal Python wrapper).
- **Encryption claim unresolved:** OEM poster claims serial-keyed encryption
  for config/control; Lenox read the bus with a generic Apox adapter in 2009,
  and third-party setting changes voiding warranty was a policy statement,
  which suggests writes were technically possible. Bench capture settles it.
- **RV-C side channel:** Xantrex Freedom XC Pro / SW RV-C variants speak
  standard RV-C DGNs (public table at rvia.org; open ESPHome decoder exists:
  ngustas/esphome-xantrex-xc2000-can). If Xanbus PGNs mirror RV-C DGNs, the
  public DGN table is a Rosetta stone. Test on first capture.

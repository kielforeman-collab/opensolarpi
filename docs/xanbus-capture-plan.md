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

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

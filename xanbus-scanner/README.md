# xanbus-scanner

Standalone, **listen-only** capture/decode tool for Schneider/Xantrex
Xanbus networks. Separate program from the OpenSolarPi daemon: gather
the data first, incorporate it into OpenSolarPi later as a profile/map.
Background and full research dossier: `docs/xanbus-capture-plan.md`
(especially §15, the PDLite decompile findings this crate is built on).

There is **no transmit path** in this crate. It cannot send frames,
ACK behaviour aside (see listen-only below), or change any setting.

## Safety — read before connecting anything

- The Xanbus RJ45 carries **15 V network power on pins 1, 2, 7**
  (NET_S) and ground on pins 3, 6, 8. Connect **only CAN_L (pin 4) and
  CAN_H (pin 5)** to your adapter, ideally through a sacrificial CAT5
  lead with the other conductors cut back and insulated. Plugging
  Xanbus into an Ethernet port can destroy the port.
- Use an **isolated** CAN adapter. The bus is daisy-chained with
  120 Ω terminators at each end; do not add another terminator
  (CANable: termination switch off).
- Prefer SocketCAN with the interface in **listen-only** mode so the
  adapter doesn't even ACK frames.
- Never transmit onto a live system until decoding is understood.
  This tool can't, by design.

## Hardware

Classical CAN, 250 kbit/s (125 selectable on some systems), 29-bit
extended frames, listen-only capable, SocketCAN on Linux:

- **CANable 2.0 / CANable Pro** (isolated Pro preferred): candleLight
  firmware → native SocketCAN via gs_usb; slcan fallback.
- **Waveshare MCP2515 CAN HAT** (Raspberry Pi): SocketCAN via dtoverlay.
- **PEAK PCAN-USB** (isolated versions): SocketCAN, pricier.
- Apox/EasySync USB-CAN dongles speak SLCAN (Lawicel) — supported via
  the `slcan:` source. Open defaults to Lawicel `L` (listen-only, no
  ACK); ACKing `O` needs explicit `--slcan-open-ack` (offline bench
  only). Adapter `L` support is UNVERIFIED per-dongle; SocketCAN
  listen-only is preferred on a live bus.
- DSD TECH SH-C30G (candidate, purchase unconfirmed): isolated,
  candleLight/gs_usb SocketCAN, 120 Ω switch. Leave its `+5 V`
  terminal unconnected.

## Build

```sh
cd xanbus-scanner
cargo build --release
cargo test
```

Not a member of the OpenSolarPi workspace (excluded in the root
`Cargo.toml` on purpose): daemon builds/CI never depend on it, and the
folder can be copied to a bench Pi on its own.

## Use

SocketCAN capture (set the interface up first):

```sh
sudo ip link set can0 up type can bitrate 250000 listen-only on
./target/release/xanbus-scanner capture --source socketcan:can0 --out session1.log
```

SLCAN capture (Apox-style dongle; init is S5/X1/Z0 at 57600 8N1,
exactly as PDLite did it):

```sh
./target/release/xanbus-scanner capture --source slcan:/dev/ttyACM0 --out session1.log
```

Guided session — baseline idle capture, then change **one setting at
a time** (SCP or Insight portal) and type a note + Enter for each;
notes are interleaved into the log as timestamped event markers so
frames tie to the change that caused them:

```sh
./target/release/xanbus-scanner capture --source socketcan:can0 --out guided1.log --guided
```

Decode/replay a log (candump `-L` format; also readable by can-utils
and Wireshark). Non-narrow fast-packet payloads print full reassembled
hex; `0xFF..` N/A sentinels render as `n/a`:

```sh
./target/release/xanbus-scanner decode guided1.log
./target/release/xanbus-scanner catalogue
./target/release/xanbus-scanner stats guided1.log
./target/release/xanbus-scanner diff guided1.log --solve 10:105,25:255,55:555
./target/release/xanbus-scanner redact guided1.log --out guided1.redacted.log
```

## What's known / unknown

Known (dossier §15, from the PDLite decompile): 250 kbit/s, 29-bit
extended IDs, J1939 priority/PGN/source-address framing, PDU1/PDU2,
little-endian payloads, multi-segment transport, PGN 0xEE00 ISO
Address Claim discovery, a 21-row PGN catalogue with field names,
milli-unit (×0.001) scaling on 32-bit V/I/W fields.

Unknown, deliberately not guessed in code:

- Exact bit offsets for every field except the J1939 NAME. Known PGNs
  decode to name + raw hex + expected field names until live captures
  (matched against the decompiled read order) establish the layout.
- Config/write transactions — PDLite was read-only; writes get mapped
  from guided captures and/or SCP firmware work.
- Whether XW Pro / MPPT 100 reuse identical PGNs.
- DeviceFunction/DeviceClass code values per product.

## Narrow decoder (UNVERIFIED)

`src/narrow.rs` adds field-level decode for 9 status PGNs —
DcSrcSts2 (MPPT PV/DC V/A/W, XW charge), AcStsRms apparent power,
BattMonSts, DateTimeSts, ProdInfoSts, HwRevSts, plus ChgSts / InvSts2
/ AgsSts leads — with NMEA 2000 fast-packet reassembly for the 11
fast-packet PGNs. `decode` replay prints these labelled
**UNVERIFIED**.

Provenance: clean-room Rust from the decode facts (PGNs, offsets,
scales, enums) in the BerryBMS Phase 0 audit. BerryBMS
(extrafu/berrybms) is GPL-3.0-or-later; no BerryBMS code was copied or
translated. Facts are attributed here; this crate stays Apache-2.0.

Not verified, deliberately: no bench capture confirms any layout; the
source MPPT was an 80 600, not a 60 150 (unknown FGA reports
`Unknown`, never exits); current/power sign conventions were
unresolved in the source (raw signed values are preserved); the
AcStsRms apparent-power formula is inconsistent in the source, so
both candidate formulas are exposed. Still listen-only: no transmit
path, no ISO Request — device identity only decodes if ProdInfo/HwRev
frames are already on the bus.

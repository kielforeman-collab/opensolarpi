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
  the `slcan:` source, but they may ACK frames; SocketCAN listen-only
  is preferred.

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
and Wireshark):

```sh
./target/release/xanbus-scanner decode guided1.log
./target/release/xanbus-scanner catalogue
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

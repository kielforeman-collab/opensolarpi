# xanbus-emu

Offline-bench-only Xanbus device emulator (plan step 5 / Session G in
`docs/xanbus-capture-plan.md`). **Separate from `xanbus-scanner`** so the
scanner keeps its hard zero-transmit invariant; this is the only
TX-capable piece.

**UNVERIFIED:** identity codes (NAME manufacturer/function/class),
status layouts, and config/ACK framing are placeholders until Session
A/B captures supply real MPPT 60-150 values. An SCP is not expected to
accept this emulator yet.

## Safety gates (in code)

- `--offline-bench-only` is mandatory; without it the binary exits.
- `--dry-run` never opens a socket; it prints would-be TX frames.
- Real TX needs `--interface can0` and first listens 3 s, aborting if
  it sees non-SCP identity (`0x1F014`) or inverter/MPPT status
  (`0x1F0C5`/`0x1F016`) — i.e. anything that looks like a live bus.
- Config writes from the SCP are stored in RAM only, never forwarded
  or replayed. ISO ACK is off unless `--ack-writes` (framing
  UNVERIFIED).

Bench prerequisites (plan §12 Mode 2): SCP + isolated adapter +
15.0 V / 350 mA current-limited bench PSU on pins 1/2/7 (+15 V) and
3/6/8 (GND), ~60 Ω termination verified unpowered, adapter `+5 V`
terminal unconnected, **zero real inverter/MPPT connected**. Never run
on a production bus.

## Use

```sh
cargo test
cargo run -- --offline-bench-only --dry-run
# bench only, after §12 Mode 2 pre-flight:
sudo ip link set can0 up type can bitrate 250000 listen-only off
cargo run --release -- --offline-bench-only --interface can0 --sa 0x80
# keys: s=Standby o=Operating q=quit
```

Run `xanbus-scanner capture` in a second terminal on the same `can0`
for the unified time-ordered log. Every `0xEA00` ISO request the SCP
sends is logged — that list is the config-PGN map Session G exists to
capture.

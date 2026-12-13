# Firmware MQTT client

Client only — the broker is Eclipse Mosquitto on the Pi
(`deploy/docker-compose.yml`, os-image). No broker ever runs in ESP32
firmware. Shared implementation: `common/src/mqtt.rs`
(`open_solar_esp32_common::mqtt`), so every variant shares one client.
Wired into every variant (Dec 12, Kiel): the P4 slint and agc
variants over Ethernet (the P4 has no Wi-Fi radio — hardwired
only), and the S3 CrowPanel variants over Wi-Fi station
(`common::wifi` — station only, no AP mode). Settings live on each
variant's NETWORK screen, MQTT tab (slint: Settings → MQTT; agc:
NETWORK screen in both UIs; CrowPanel: drawer NETWORK row).

**UNVERIFIED on hardware.** No broker or panel was available when this
landed; host tests and ESP-target builds are the verification so far.

## Topic contract

The Pi daemon (`edge/crates/opensolar-mqtt`) publishes site telemetry
under `{prefix}/total/…` (default prefix `opensolar`) with retained
`{prefix}/status` online/offline (LWT), and Home Assistant discovery
points at those topics. A panel must not publish there. Panels get
their own namespace under the same prefix:

| Topic | Payload | Notes |
|---|---|---|
| `{prefix}/panel/{panel_id}/status` | `online` / `offline` | Retained, QoS 1. `offline` is the LWT. |
| `{prefix}/panel/{panel_id}/pv_power` | W | QoS 0, every 5 s while fresh |
| `{prefix}/panel/{panel_id}/load_power` | W | |
| `{prefix}/panel/{panel_id}/battery_power` | W | + charging / − discharging |
| `{prefix}/panel/{panel_id}/battery_state_of_charge` | % | |
| `{prefix}/panel/{panel_id}/battery_voltage` | V | |
| `{prefix}/panel/{panel_id}/generator_power` | W | Read-only telemetry |
| `{prefix}/panel/{panel_id}/pv_energy_today` | kWh | |
| `{prefix}/panel/{panel_id}/load_energy_today` | kWh | |

Field names/units mirror the daemon's `total/…` map. Client id is
`opensolarpi-panel-{panel_id}` (the daemon uses `opensolarpi-{site_id}`).
Keep-alive 20 s, matching the daemon.

The client subscribes to exactly one topic: `{prefix}/status`, the
daemon's availability, shown on the MQTT tab's status line.

**No control path.** No `/set` subscription, no generator command.
Generator Start/Stop stays locked until a live Modbus scan verifies
link and mapping (PLAN.md §7); MQTT is not a back door around that
lock. The daemon's opt-in `{prefix}/{device}/{setting}/set` handling
is untouched.

Stale or demo/sample readings are not published — a missing field
means "no fresh reading", never a frozen number. Plain `mqtt://` on
the LAN for now; TLS is future work.

## Behaviour

- Dedicated thread; never blocks the UI/render or Modbus poll loops.
- Bounded buffers: 1 KB in/out in the ESP-IDF client, at most 8 small
  publishes per 5 s cycle.
- Reconnect with exponential backoff (1 s doubling, 60 s cap) by
  recreating the client per attempt — ESP-IDF only offers a fixed
  reconnect interval.
- Disabled by default: an unconfigured panel makes no connection
  attempts. The thread still spawns and idles, re-checking settings
  every 2 s, so enabling MQTT in the UI starts it live.

## Provisioning (NETWORK screen → MQTT tab, every variant)

Edited on the panel (slint: Settings section pills; agc: NETWORK
screen ETHERNET | MQTT | UPDATE tabs in both the wireframe and
clean-room UIs; CrowPanel: drawer NETWORK row, WIFI | MQTT |
UPDATE tabs). PUBLISH TELEMETRY toggle (off by default; fields dim and
lock while off), broker host + port, username + password (masked,
SHOW/HIDE), panel ID + topic prefix, and a status pill (connection
state + daemon availability). Tap a field to edit — QWERTY keyboard
with shift/symbols layers for username/password, numeric keypad for
the port. DONE validates before saving (host required while
publishing is on, port 1–65535 with empty = 1883, panel ID/prefix
`[a-z0-9_-]`); invalid input stays in the editor with the reason
shown. Changes save to NVS and apply on reconnect: the client
re-reads its settings each attempt and once per publish cycle, so
enabling, disabling or repointing the broker needs no reboot. There
is deliberately no test-connection button — the status pill is the
feedback. Keys in the `osp32` NVS namespace:

| Key | Type | Default |
|---|---|---|
| `mqtt_en` | u8 | 0 (disabled) |
| `mqtt_host` | str | — (Pi running Mosquitto) |
| `mqtt_port` | u16 | 1883 |
| `mqtt_user` / `mqtt_pass` | str | none |
| `mqtt_id` | str | `panel` |
| `mqtt_pfx` | str | `opensolar` |

`mqtt_id` and `mqtt_pfx` must be `[a-z0-9_-]`, 1–32 chars; invalid
settings fail safe with one log line and no thread.

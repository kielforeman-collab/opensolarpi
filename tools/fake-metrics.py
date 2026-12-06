#!/usr/bin/env python3
"""Fake daemon for egui layout live-binding verification.

Serves a static SiteSnapshot-shaped JSON at /api/v1/metrics so the egui
app's poll thread (GET {base}/api/v1/metrics) can resolve every layout
binding against realistic values. This is a TEST AID ONLY — it is not
the real daemon and must never be pointed at by the shipped app.

Usage: python3 fake-metrics.py [port]   (default 18099)
Then run the egui app with: --url http://127.0.0.1:18099
"""
import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SNAPSHOT = {
    "site_name": "Local Raspberry Pi",
    "totals": {
        "pv_power_w": 10400,
        "grid_power_w": 0,
        "load_power_w": 3200,
        "battery_power_w": 1200,
        "battery_soc_pct": 75,
        "battery_voltage_v": 52.1,
        "battery_current_a": 23.0,
        "battery_temp_c": 31.5,
        "generator_power_w": 0,
        "smart_load_power_w": 0,
        "pv_energy_today_kwh": 28.4,
        "grid_import_today_kwh": 0,
        "grid_export_today_kwh": 0,
        "load_energy_today_kwh": 9.7,
        "battery_charge_today_kwh": 12.3,
        "battery_discharge_today_kwh": 4.1,
        "generator_energy_today_kwh": 0,
    },
    "battery_bank": {
        "source": "direct_bms",
        "soc_pct": 75,
        "soh_pct": 98,
        "voltage_v": 52.1,
        "current_a": 23.0,
        "power_w": 1200,
        "remaining_kwh": 38.4,
        "full_capacity_kwh": 51.2,
        "cell_min_mv": 3280,
        "cell_max_mv": 3315,
        "cell_delta_mv": 35,
        "max_temp_c": 31.5,
        "estimated_runtime_min": 720,
        "packs": [
            {"soc_pct": 75, "voltage_v": 52.1, "temp_c": 30.0 + i * 0.3}
            for i in range(10)
        ],
    },
    "inverters": [
        {
            "id": "inv-1",
            "name": "RX-12K",
            "profile_id": "rx-12k",
            "model": "RX-12K",
            "serial": "RX12K-TEST-001",
            "online": True,
            "transport_mode": "modbus",
            "device_mode": "Normal",
            "poll_latency_ms": 12,
            "last_error": None,
            "pv_total_power_w": 10400,
            "mppts": [
                {"power_w": 2600, "voltage_v": 385.0},
                {"power_w": 2600, "voltage_v": 384.2},
                {"power_w": 2600, "voltage_v": 386.1},
                {"power_w": 2600, "voltage_v": 383.5},
            ],
            "grid_power_w": 0,
            "grid_power_l1_w": 0,
            "grid_power_l2_w": 0,
            "load_power_w": 3200,
            "load_power_l1_w": 1600,
            "load_power_l2_w": 1600,
            "load_voltage_l1_v": 120.1,
            "load_voltage_l2_v": 119.8,
            "grid_frequency_hz": 60.0,
            "inverter_temp_c": 42.0,
            "battery_power_w": 1200,
            "battery_voltage_v": 52.1,
        }
    ],
    "system": {
        "hostname": "opensolarpi",
        "arch": "aarch64",
        "version": "0.1.0-test",
        "cpu_temp_c": 52.3,
        "load_avg_1m": 0.42,
        "ram_used_mb": 512,
        "ram_total_mb": 2048,
        "disk_used_pct": 38.0,
        "sd_writes_mb_total": 128,
        "uptime_seconds": 86400,
        "mqtt_connected": False,
        "remote_mode": "off",
        "remote_connected": False,
    },
}


# Test-only alert history for the Alerts screen log (GET
# /api/v1/alerts/events). Clearly fake rows, newest first.
EVENTS = [
    {"id": 3, "timestamp": "2026-12-05T14:32:00+00:00", "severity": "warning",
     "title": "BATTERY TEMP HIGH", "message": "Pack 03 at 41.2 C", "resolved": False},
    {"id": 2, "timestamp": "2026-12-04T09:15:00+00:00", "severity": "critical",
     "title": "INVERTER FAULT", "message": "Fault code 12 cleared", "resolved": True},
    {"id": 1, "timestamp": "2026-12-03T18:20:00+00:00", "severity": "info",
     "title": "GENERATOR STARTED", "message": "AGS auto-start", "resolved": True},
]


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path == "/api/v1/metrics":
            body = json.dumps(SNAPSHOT).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        elif self.path == "/api/v1/alerts/events":
            body = json.dumps(EVENTS).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_response(404)
            self.end_headers()


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 18099
    ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()

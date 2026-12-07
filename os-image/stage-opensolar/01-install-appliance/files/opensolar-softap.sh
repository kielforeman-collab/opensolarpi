#!/bin/bash -e
# OpenSolarPi Zero-SSH Wi-Fi Onboarding SoftAP Fallback
# Waits 30s for Ethernet or configured Wi-Fi. If offline, launches an open
# hotspot `OpenSolarPi-XXXX` via NetworkManager so users can open http://10.42.0.1:8080
# to configure home Wi-Fi without touching SSH or SD cards.
# (BLE provisioning is NOT implemented — SoftAP is the only onboarding path.)

for i in $(seq 1 30); do
    if ip route get 1.1.1.1 >/dev/null 2>&1 || hostname -I | grep -qE '[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+'; then
        echo "[opensolar-softap] Network online ($(hostname -I | awk '{print $1}')); SoftAP not needed."
        exit 0
    fi
    sleep 1
done

SUFFIX=$(head -c 4 /etc/machine-id 2>/dev/null | tr '[:lower:]' '[:upper:]' || echo "PI64")
SSID="OpenSolarPi-${SUFFIX}"
# Hotspot password (Phase 2 #15): the well-known default `opensolarpi`,
# unless the owner changed it in the UI — the daemon stores the override
# at <data_dir>/sys/hotspot-password (0600). Both data-dir locations are
# checked because the image and dev installs disagree on the path
# (/opt/opensolar/data vs /var/lib/opensolarpi).
HOTSPOT_PW="opensolarpi"
for f in /opt/opensolar/data/sys/hotspot-password /var/lib/opensolarpi/sys/hotspot-password; do
    if [ -f "$f" ]; then HOTSPOT_PW="$(cat "$f")"; break; fi
done
echo "[opensolar-softap] No LAN/Wi-Fi detected after 30s — starting hotspot ${SSID}..."
nmcli device wifi hotspot ifname wlan0 con-name opensolar-setup ssid "${SSID}" password "${HOTSPOT_PW}" || true

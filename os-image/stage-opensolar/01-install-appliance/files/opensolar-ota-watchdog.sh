#!/bin/bash -e
# OpenSolarPi 60-second OTA Health Watchdog
# Verifies /api/v1/health responds HTTP 200 within 60 seconds of boot/upgrade.
# If the newly activated release fails health checks, atomically swaps
# /opt/opensolar/versions/current back to previous_version and restarts opensolarpi.

OTA_ROOT="/opt/opensolar/versions"
STATE_FILE="${OTA_ROOT}/ota-state.json"
HEALTH_URL="http://127.0.0.1:8080/api/v1/health"
TIMEOUT_SECS=60

for i in $(seq 1 "${TIMEOUT_SECS}"); do
    if curl -fsS --max-time 2 "${HEALTH_URL}" >/dev/null 2>&1; then
        echo "[opensolar-ota-watchdog] Health check OK on attempt ${i}s."
        exit 0
    fi
    sleep 1
done

echo "[opensolar-ota-watchdog] Health check FAILED after ${TIMEOUT_SECS}s — triggering automatic rollback!"
if [ -f "${STATE_FILE}" ]; then
    PREV=$(jq -r '.previous_version // empty' "${STATE_FILE}")
    if [ -n "${PREV}" ] && [ -d "${OTA_ROOT}/${PREV}" ]; then
        ln -sfn "${OTA_ROOT}/${PREV}" "${OTA_ROOT}/current.tmp"
        mv -Tf "${OTA_ROOT}/current.tmp" "${OTA_ROOT}/current"
        systemctl restart opensolarpi.service
        echo "[opensolar-ota-watchdog] Rolled back atomically to ${PREV}."
        exit 0
    fi
fi

echo "[opensolar-ota-watchdog] No previous OTA slot found; leaving service for systemd Restart=always."
exit 1

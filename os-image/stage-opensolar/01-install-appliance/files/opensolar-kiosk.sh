#!/bin/bash -e
# OpenSolarPi HDMI Touchscreen Kiosk Launcher
# Reads /etc/opensolar/hdmi-mode (`disabled`, `console`, `kiosk`).
# Defaults to headless (`disabled`) to save ~200mW and ~250MB RAM on Raspberry Pi Zero 2 W.

MODE=$(cat /etc/opensolar/hdmi-mode 2>/dev/null || echo "disabled")
if [ "${MODE}" != "kiosk" ]; then
    echo "[opensolar-kiosk] HDMI mode is '${MODE}', exiting kiosk launcher."
    exit 0
fi

# Wait for local OpenSolarPi web UI
for i in $(seq 1 30); do
    if curl -fsS http://127.0.0.1:8080/api/v1/health >/dev/null 2>&1; then
        break
    fi
    sleep 1
done

exec chromium-browser --kiosk --noerrdialogs --disable-infobars --incognito http://127.0.0.1:8080

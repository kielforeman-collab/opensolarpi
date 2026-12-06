#!/bin/bash
# Screenshot one egui layout screen under Xvfb. Usage: egui-shots.sh [view] [wait_secs]
# Views: power (default), energy, devices, controls, alerts, settings
set -u
BIN=~/workspace/opensolarpi-layout-loader/pi-native-egui/target/release-fast/opensolarpi-egui
cd ~/workspace/opensolarpi-layout-loader/pi-native-egui
export TMPDIR=$HOME/tmp-build
export LD_LIBRARY_PATH=/tmp/xkb-only
export WGPU_BACKEND=vulkan
export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json
export DISPLAY=:99
VIEW="${1:-power}"
WAIT="${2:-12}"
case "$VIEW" in
  power) ARGS="" ;;
  *) ARGS="--view $VIEW" ;;
esac
mkdir -p ~/workspace/opensolarpi-layout-loader/tools/egui-shots
pkill -f "Xvfb :99" 2>/dev/null; sleep 1
Xvfb :99 -screen 0 1024x600x24 >/tmp/xvfb.log 2>&1 &
XVFB_PID=$!
sleep 2
"$BIN" $ARGS >/tmp/egui-run-$VIEW.log 2>&1 &
APP_PID=$!
sleep "$WAIT"
import -window root ~/workspace/opensolarpi-layout-loader/tools/egui-shots/egui-$VIEW.png 2>/tmp/import-err.log || echo "import failed"
kill $APP_PID 2>/dev/null
kill $XVFB_PID 2>/dev/null
ls -la ~/workspace/opensolarpi-layout-loader/tools/egui-shots/egui-$VIEW.png

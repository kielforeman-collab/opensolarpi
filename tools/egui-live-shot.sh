#!/bin/bash
# Screenshot the egui app against the fake metrics server (live bindings).
# Usage: egui-live-shot.sh [view] [url] — view defaults to power.
set -u
BIN=~/workspace/opensolarpi-layout-loader/pi-native-egui/target/release-fast/opensolarpi-egui
cd ~/workspace/opensolarpi-layout-loader/pi-native-egui
export TMPDIR=$HOME/tmp-build
export LD_LIBRARY_PATH=/tmp/xkb-only:/home/hatch/tmp-build/lavapipe/usr/lib/x86_64-linux-gnu
export WGPU_BACKEND=vulkan
export VK_ICD_FILENAMES=/home/hatch/tmp-build/lavapipe/usr/share/vulkan/icd.d/lvp_icd.json
export DISPLAY=:99
VIEW="${1:-power}"
URL="${2:-http://127.0.0.1:18099}"
case "$VIEW" in
  power) ARGS="--url $URL" ;;
  subpage:*) ARGS="--url $URL --subpage ${VIEW#subpage:}" ; VIEW="subpage-${VIEW#subpage:}" ;;
  *) ARGS="--url $URL --view $VIEW" ;;
esac
OUT=~/workspace/opensolarpi-layout-loader/tools/egui-shots
mkdir -p "$OUT"
Xvfb :99 -screen 0 1024x600x24 >/tmp/xvfb-live.log 2>&1 &
echo $! > /tmp/xvfb-live.pid
sleep 2
"$BIN" $ARGS >/tmp/egui-live-$VIEW.log 2>&1 &
APP_PID=$!
sleep 12
ffmpeg -y -loglevel error -f x11grab -video_size 1024x600 -i :99 -frames:v 1 "$OUT/egui-live-$VIEW.png" || echo "ffmpeg grab failed for $VIEW"
kill $APP_PID 2>/dev/null
wait $APP_PID 2>/dev/null
kill "$(cat /tmp/xvfb-live.pid)" 2>/dev/null
ls -la "$OUT/egui-live-$VIEW.png"

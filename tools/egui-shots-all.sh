#!/bin/bash
# Screenshot all 6 egui layout screens under Xvfb. Run once; ~2 min.
set -u
BIN=~/workspace/opensolarpi-layout-loader/pi-native-egui/target/release-fast/opensolarpi-egui
cd ~/workspace/opensolarpi-layout-loader/pi-native-egui
export TMPDIR=$HOME/tmp-build
export LD_LIBRARY_PATH=/tmp/xkb-only:/home/hatch/tmp-build/lavapipe/usr/lib/x86_64-linux-gnu
export WGPU_BACKEND=vulkan
export VK_ICD_FILENAMES=/home/hatch/tmp-build/lavapipe/usr/share/vulkan/icd.d/lvp_icd.json
export DISPLAY=:99
OUT=~/workspace/opensolarpi-layout-loader/tools/egui-shots
mkdir -p "$OUT"
Xvfb :99 -screen 0 1024x600x24 >/tmp/xvfb.log 2>&1 &
echo $! > /tmp/xvfb.pid
sleep 2
for VIEW in power energy devices controls alerts settings; do
  case "$VIEW" in
    power) ARGS="" ;;
    *) ARGS="--view $VIEW" ;;
  esac
  "$BIN" $ARGS >/tmp/egui-run-$VIEW.log 2>&1 &
  APP_PID=$!
  sleep 12
  ffmpeg -y -loglevel error -f x11grab -video_size 1024x600 -i :99 -frames:v 1 "$OUT/egui-$VIEW.png" || echo "ffmpeg grab failed for $VIEW"
  kill $APP_PID 2>/dev/null
  wait $APP_PID 2>/dev/null
  sleep 1
  ls -la "$OUT/egui-$VIEW.png"
done
kill "$(cat /tmp/xvfb.pid)" 2>/dev/null
echo ALLDONE

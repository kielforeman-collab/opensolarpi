#!/bin/bash
# Screenshot the first-run screen under Xvfb (lavapipe/Vulkan).
# Usage: firstrun-shots.sh [demo|live] [wait_secs]
#   demo (default): --demo-firstrun, fabricated payload + fake Tailscale
#       URL, no daemon needed. Both QRs render.
#   live: real sidecar demo daemon (started by the app itself);
#       exercises the fallback poll path (auth/status + remote/status)
#       and shows Tailscale as NOT AVAILABLE (no login endpoint yet).
# Output: tools/firstrun-shots/firstrun-{demo,live}-{1024x600,1920x1080}.png
set -u
cd ~/workspace/opensolarpi-phase1/pi-native-egui
BIN=~/workspace/opensolarpi-phase1/pi-native-egui/target/release-fast/opensolarpi-egui
MODE="${1:-demo}"
WAIT="${2:-12}"
OUT=~/workspace/opensolarpi-phase1/tools/firstrun-shots
mkdir -p "$OUT"
export TMPDIR=$HOME/tmp-build
export LD_LIBRARY_PATH=/tmp/xkb-only:$HOME/tmp-build/lavapipe/usr/lib/x86_64-linux-gnu
export WGPU_BACKEND=vulkan
export VK_ICD_FILENAMES=$HOME/tmp-build/lavapipe/usr/share/vulkan/icd.d/lvp_icd.json
export DISPLAY=:99

case "$MODE" in
  demo) ARGS="--demo-firstrun" ;;
  live) ARGS="--view firstrun" ;;
  *) echo "usage: $0 [demo|live] [wait_secs]"; exit 1 ;;
esac

shot() {
  local W="$1" H="$2"
  local FILE="$OUT/firstrun-$MODE-${W}x${H}.png"
  pkill -f "Xvfb :99" 2>/dev/null; sleep 1
  Xvfb :99 -screen 0 "${W}x${H}x24" >/tmp/xvfb-firstrun.log 2>&1 &
  local XVFB_PID=$!
  sleep 2
  "$BIN" $ARGS --size "${W}x${H}" >/tmp/egui-firstrun-$MODE-${W}x${H}.log 2>&1 &
  local APP_PID=$!
  sleep "$WAIT"
  ffmpeg -y -v error -f x11grab -video_size "${W}x${H}" -i :99 -frames:v 1 "$FILE" \
    || echo "ffmpeg grab failed for $FILE"
  kill $APP_PID 2>/dev/null
  kill $XVFB_PID 2>/dev/null
  ls -la "$FILE"
}

shot 1024 600
shot 1920 1080

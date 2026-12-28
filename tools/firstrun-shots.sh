#!/bin/bash
# Screenshot the first-run screen under Xvfb (lavapipe/Vulkan).
# Usage: firstrun-shots.sh [demo|live] [wait_secs]
#   demo (default): --demo-firstrun, fabricated payload + fake Tailscale
#       URL, no daemon needed. Both QRs render.
#   live: real sidecar demo daemon (started by the app itself);
#       exercises the fallback poll path (auth/status + remote/status)
#       and shows Tailscale as NOT AVAILABLE (no login endpoint yet).
# Output: tools/firstrun-shots/firstrun-{demo,live}-{1024x600,1920x1080}.png
# Binary override: OPENSOLARPI_EGUI_BIN=/path/to/opensolarpi-egui
set -u
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${OPENSOLARPI_EGUI_BIN:-$REPO_ROOT/pi-native-egui/target/release-fast/opensolarpi-egui}"
cd "$REPO_ROOT/pi-native-egui"
export TMPDIR="${TMPDIR:-$HOME/tmp-build}"
mkdir -p "$TMPDIR"
# Lavapipe (software Vulkan) for headless Xvfb rendering. No hardcoded
# home paths: an explicit VK_ICD_FILENAMES wins, then a user-extracted
# copy under $HOME/tmp-build/lavapipe (VM refresh survival), then the
# system Mesa ICD if installed.
LAVAPIPE_LIB=""
if [ -z "${VK_ICD_FILENAMES:-}" ]; then
  if [ -f "$HOME/tmp-build/lavapipe/usr/share/vulkan/icd.d/lvp_icd.json" ]; then
    export VK_ICD_FILENAMES="$HOME/tmp-build/lavapipe/usr/share/vulkan/icd.d/lvp_icd.json"
    LAVAPIPE_LIB="$HOME/tmp-build/lavapipe/usr/lib/x86_64-linux-gnu"
  elif [ -f /usr/share/vulkan/icd.d/lvp_icd.json ]; then
    export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json
  fi
fi
for _d in /tmp/xkb-only "$LAVAPIPE_LIB"; do
  if [ -n "$_d" ] && [ -d "$_d" ]; then
    LD_LIBRARY_PATH="$_d${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  fi
done
export LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}"
export WGPU_BACKEND=vulkan
export DISPLAY=:99
MODE="${1:-demo}"
WAIT="${2:-12}"
OUT="$REPO_ROOT/tools/firstrun-shots"
mkdir -p "$OUT"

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

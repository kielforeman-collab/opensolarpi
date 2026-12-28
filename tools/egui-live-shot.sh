#!/bin/bash
# Screenshot the egui app against the fake metrics server (live bindings).
# Usage: egui-live-shot.sh [view] [url] — view defaults to power.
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
VIEW="${1:-power}"
URL="${2:-http://127.0.0.1:18099}"
case "$VIEW" in
  power) ARGS="--url $URL" ;;
  subpage:*) ARGS="--url $URL --subpage ${VIEW#subpage:}" ; VIEW="subpage-${VIEW#subpage:}" ;;
  *) ARGS="--url $URL --view $VIEW" ;;
esac
OUT="$REPO_ROOT/tools/egui-shots"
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

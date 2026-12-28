#!/bin/bash
# Screenshot one egui layout screen under Xvfb. Usage: egui-shots.sh [view] [wait_secs]
# Views: power (default), energy, devices, controls, alerts, settings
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
WAIT="${2:-12}"
case "$VIEW" in
  power) ARGS="" ;;
  *) ARGS="--view $VIEW" ;;
esac
OUT="$REPO_ROOT/tools/egui-shots"
mkdir -p "$OUT"
pkill -f "Xvfb :99" 2>/dev/null; sleep 1
Xvfb :99 -screen 0 1024x600x24 >/tmp/xvfb.log 2>&1 &
XVFB_PID=$!
sleep 2
"$BIN" $ARGS >/tmp/egui-run-$VIEW.log 2>&1 &
APP_PID=$!
sleep "$WAIT"
ffmpeg -y -loglevel error -f x11grab -video_size 1024x600 -i :99 -frames:v 1 "$OUT/egui-$VIEW.png" || echo "ffmpeg grab failed"
kill $APP_PID 2>/dev/null
kill $XVFB_PID 2>/dev/null
ls -la "$OUT/egui-$VIEW.png"

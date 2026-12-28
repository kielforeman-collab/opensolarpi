#!/bin/bash
# Screenshot all 6 egui layout screens under Xvfb. Run once; ~2 min.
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
OUT="$REPO_ROOT/tools/egui-shots"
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

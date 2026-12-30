#!/usr/bin/env bash
# Smoke-test the offline voice stack end to end: voice --check, a text
# command, Piper TTS -> TinyASR STT round-trip, the voice binary's
# --wav path, Needle, the hey_jarvis wake model, and the MCP server's
# tools/list against a daemon.
#
# By default it talks to the daemon at $DAEMON_URL (the real one on
# :8080). Pass --temp-daemon <opensolarpi-binary> to instead start a
# throwaway daemon on 127.0.0.1:$TEMP_DAEMON_PORT with a temp database
# and demo history, and stop it afterwards — the production daemon is
# never touched either way.
#
# Overrides (environment):
#   OSP_VOICE_HOME   runtime root from setup-voice-runtime.sh
#                    (default ~/opensolarpi-voice)
#   VOICE_BIN        opensolarpi-voice binary (default: PATH, then
#                    $OSP_VOICE_HOME/bin/opensolarpi-voice)
#   MCP_BIN          opensolarpi-mcp-server binary (same resolution)
#   VOICE_CONFIG     voice.toml (default $OSP_VOICE_HOME/voice.toml)
#   DAEMON_URL       daemon to test against (default http://127.0.0.1:8080)
#   TEMP_DAEMON_PORT port for --temp-daemon (default 18081)
#   PROFILES_DIR / WEB_DIR   passed to a temp daemon when set
#
# Exit status is non-zero if any check fails.
set -u

VOICE_HOME="${OSP_VOICE_HOME:-$HOME/opensolarpi-voice}"
DAEMON_URL="${DAEMON_URL:-http://127.0.0.1:8080}"
TEMP_DAEMON_PORT="${TEMP_DAEMON_PORT:-18081}"
VOICE_CONFIG="${VOICE_CONFIG:-$VOICE_HOME/voice.toml}"
export PATH="$VOICE_HOME/bin:$HOME/.local/bin:$PATH"

resolve() { # resolve <env-value-or-empty> <name>
  if [ -n "$1" ]; then echo "$1";
  elif command -v "$2" >/dev/null 2>&1; then command -v "$2";
  else echo "$VOICE_HOME/bin/$2"; fi
}
VOICE_BIN="$(resolve "${VOICE_BIN:-}" opensolarpi-voice)"
MCP_BIN="$(resolve "${MCP_BIN:-}" opensolarpi-mcp-server)"

TEMP_DAEMON_BIN=""
if [ "${1:-}" = "--temp-daemon" ]; then
  TEMP_DAEMON_BIN="${2:?usage: voice-smoke-test.sh [--temp-daemon <opensolarpi-binary>]}"
elif [ $# -gt 0 ]; then
  echo "usage: voice-smoke-test.sh [--temp-daemon <opensolarpi-binary>]" >&2
  exit 2
fi

PASS=0
FAIL=0
check() { # check <name> <command...>
  local name="$1"; shift
  echo "--- $name ---"
  if "$@"; then
    echo "PASS: $name"
    PASS=$((PASS + 1))
  else
    echo "FAIL: $name"
    FAIL=$((FAIL + 1))
  fi
}

WORK="$(mktemp -d)"
DAEMON_PID=""
cleanup() {
  if [ -n "$DAEMON_PID" ]; then
    kill "$DAEMON_PID" 2>/dev/null || true
    wait "$DAEMON_PID" 2>/dev/null || true
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT

if [ -n "$TEMP_DAEMON_BIN" ]; then
  DAEMON_URL="http://127.0.0.1:$TEMP_DAEMON_PORT"
  echo "=== starting temp daemon on $DAEMON_URL ==="
  # shellcheck disable=SC2086
  "$TEMP_DAEMON_BIN" --bind "127.0.0.1:$TEMP_DAEMON_PORT" \
    --db-path "$WORK/verify.db" --seed-demo-history \
    ${PROFILES_DIR:+--profiles-dir "$PROFILES_DIR"} \
    ${WEB_DIR:+--web-dir "$WEB_DIR"} \
    > "$WORK/daemon.log" 2>&1 &
  DAEMON_PID=$!
  for _ in $(seq 1 30); do
    curl -sf -o /dev/null "$DAEMON_URL/" && break
    sleep 1
  done
fi

check "daemon reachable at $DAEMON_URL" \
  curl -sf -o /dev/null -w "HTTP %{http_code}\n" "$DAEMON_URL/"

check "opensolarpi-voice --check" \
  "$VOICE_BIN" --config "$VOICE_CONFIG" --check

check "text command (no TTS): what's the battery at" \
  "$VOICE_BIN" --config "$VOICE_CONFIG" --no-tts \
    --text "what's the battery at"

tts_test() {
  echo "Battery is at eighty percent." |
    "$VOICE_HOME/bin/piper" \
      --model "$VOICE_HOME/models/en_US-lessac-medium.onnx" \
      --output_file "$WORK/tts-test.wav" &&
    [ -s "$WORK/tts-test.wav" ]
}
check "Piper TTS renders a wav" tts_test

stt_round_trip() {
  # The voice binary prints "voice: transcribed: ..." on stderr.
  "$VOICE_BIN" --config "$VOICE_CONFIG" --wav "$WORK/tts-test.wav" --no-tts \
    > "$WORK/stt-out.txt" 2> "$WORK/stt-err.txt"
  grep 'voice: transcribed:' "$WORK/stt-err.txt"
  grep -qiE 'eighty|80' "$WORK/stt-err.txt"
}
check "TinyASR transcribes the Piper clip back" stt_round_trip

check "voice binary --wav path" \
  "$VOICE_BIN" --config "$VOICE_CONFIG" --wav "$WORK/tts-test.wav" --no-tts

check "Needle runs" \
  timeout 120 "$VOICE_HOME/bin/needle" --help

wake_model_test() {
  local py=""
  for cand in "$VOICE_HOME/venv313/bin/python" "$VOICE_HOME/venv/bin/python"; do
    [ -x "$cand" ] && py="$cand" && break
  done
  [ -n "$py" ] || { echo "no openWakeWord venv under $VOICE_HOME"; return 1; }
  timeout 120 "$py" -c "
import openwakeword
from openwakeword.model import Model
m = Model(wakeword_model_paths=[openwakeword.models['hey_jarvis']['model_path']])
print('hey_jarvis model loaded:', list(m.models.keys()))
"
}
check "openWakeWord hey_jarvis model loads" wake_model_test

wake_protocol_test() {
  # Feed 2 s of silence: detector must stay quiet and exit clean on EOF.
  python3 -c "import sys; sys.stdout.buffer.write(b'\\x00\\x00' * 32000)" |
    timeout 60 "$VOICE_HOME/bin/opensolar-wake-detector" > "$WORK/wake-out.txt" 2> "$WORK/wake-err.txt"
  [ ! -s "$WORK/wake-out.txt" ]
}
check "wake detector protocol (silence = no detection)" wake_protocol_test

mcp_test() {
  printf '%s\n%s\n' '{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"smoke","version":"0"}}}' '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}' |
    timeout 30 "$MCP_BIN" --daemon-url "$DAEMON_URL" > "$WORK/mcp.json" 2>&1
  head -c 1500 "$WORK/mcp.json"; echo
  grep -q '"tools"' "$WORK/mcp.json"
}
check "MCP server lists tools against the daemon" mcp_test

echo "=== voice smoke test: $PASS passed, $FAIL failed ==="
[ "$FAIL" -eq 0 ]

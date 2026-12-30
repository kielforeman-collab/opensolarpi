#!/usr/bin/env bash
# Set up the OpenSolarPi offline voice runtime on a desktop/dev machine
# (no sudo): TinyASR pack, Piper + voice, Needle, and
# openWakeWord, plus a voice.toml pointing at them.
#
# This is the dev-machine counterpart to the packaged Pi install, which
# assumes those binaries/models are already present. Everything lands
# under $OSP_VOICE_HOME (default ~/opensolarpi-voice) with symlinks in
# ~/.local/bin. Safe to re-run: existing pieces are skipped.
#
# Overrides (environment):
#   OSP_VOICE_HOME   install root          (default ~/opensolarpi-voice)
#   DAEMON_URL       daemon in voice.toml  (default http://127.0.0.1:8080)
#   PIPER_VERSION    Piper release         (default v1.2.0)
#   OPENWAKEWORD_VERSION                   (default 0.4.0)
#   *_SHA256         expected checksum for a download; set empty to skip
#                    verification (e.g. after bumping a version)
#   FORCE_CONFIG=1   overwrite an existing voice.toml
#
# TinyASR is embedded in opensolarpi-voice (vendored crate); only
# its model pack + VAD are downloaded here.
# Needle is fetched from Hugging Face `main`, which is unpinned
# upstream; if its checksum stops matching, upstream published a new
# build — verify it, then update NEEDLE_SHA256 here or pass your own.
set -eu

VOICE_HOME="${OSP_VOICE_HOME:-$HOME/opensolarpi-voice}"
DAEMON_URL="${DAEMON_URL:-http://127.0.0.1:8080}"
PIPER_VERSION="${PIPER_VERSION:-v1.2.0}"
OPENWAKEWORD_VERSION="${OPENWAKEWORD_VERSION:-0.4.0}"

# Checksums verified Dec 2026. Hugging Face values are the LFS object
# SHA-256 (X-Linked-ETag) of each file.
PIPER_SHA256="${PIPER_SHA256-467c17935d2a22dcce9dc9e08ba07485e29be813097e7cf08c5627aa09d32e42}"
NEEDLE_SHA256="${NEEDLE_SHA256-a2df5d661606957d2ff0e8abd4af31ee2953e759ce84e8e5921b6e8d13bd0e16}"
PIPER_VOICE_SHA256="${PIPER_VOICE_SHA256-5efe09e69902187827af646e1a6e9d269dee769f9877d17b16b1b46eeaaf019f}"

case "$(uname -m)" in
  x86_64) ;;
  *) echo "warning: prebuilt Piper/Needle downloads are x86_64; uname -m is $(uname -m)" >&2 ;;
esac

mkdir -p "$VOICE_HOME/models" "$VOICE_HOME/bin" "$HOME/.local/bin"
cd "$VOICE_HOME"

# download <url> <dest> <sha256-or-empty>
download() {
  echo "downloading $1"
  curl -fL --progress-bar -o "$2.part" "$1"
  if [ -n "$3" ]; then
    echo "$3  $2.part" | sha256sum -c - || {
      echo "checksum mismatch for $2 — refusing to install" >&2
      rm -f "$2.part"
      exit 1
    }
  else
    echo "warning: no checksum for $2 (sha256: $(sha256sum "$2.part" | cut -d' ' -f1))" >&2
  fi
  mv "$2.part" "$2"
}

echo "=== Piper $PIPER_VERSION ==="
if [ ! -x "$VOICE_HOME/bin/piper" ]; then
  download \
    "https://github.com/rhasspy/piper/releases/download/$PIPER_VERSION/piper_amd64.tar.gz" \
    piper_amd64.tar.gz "$PIPER_SHA256"
  tar xzf piper_amd64.tar.gz
  # Keep espeak-ng-data and the shared libs next to the binary; Piper
  # looks for them relative to its own location.
  cp -r piper/. "$VOICE_HOME/bin/"
  rm -rf piper piper_amd64.tar.gz
fi
"$VOICE_HOME/bin/piper" --help 2>&1 | head -3 || true

echo "=== Needle ==="
if [ ! -x "$VOICE_HOME/bin/needle" ]; then
  download \
    "https://huggingface.co/Cactus-Compute/needle2/resolve/main/linux-x86_64/needle" \
    "$VOICE_HOME/bin/needle" "$NEEDLE_SHA256"
  chmod +x "$VOICE_HOME/bin/needle"
fi
"$VOICE_HOME/bin/needle" --help 2>&1 | head -3 || true

echo "=== TinyASR en-ru-uk pack + VAD ==="
HF_TINYASR="https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models"
if [ ! -f "$VOICE_HOME/models/en-ru-uk.tzf" ]; then
  download "$HF_TINYASR/en-ru-uk.tzf.gz" "$VOICE_HOME/models/en-ru-uk.tzf.gz" \
    5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53
  gzip -dc "$VOICE_HOME/models/en-ru-uk.tzf.gz" > "$VOICE_HOME/models/en-ru-uk.tzf"
fi
if [ ! -f "$VOICE_HOME/models/silero_vad.onnx" ]; then
  download "$HF_TINYASR/silero_vad.onnx.gz" "$VOICE_HOME/models/silero_vad.onnx.gz" \
    4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13
  gzip -dc "$VOICE_HOME/models/silero_vad.onnx.gz" > "$VOICE_HOME/models/silero_vad.onnx"
fi

echo "=== Piper en_US-lessac-medium voice ==="
if [ ! -f "$VOICE_HOME/models/en_US-lessac-medium.onnx" ]; then
  download \
    "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium/en_US-lessac-medium.onnx" \
    "$VOICE_HOME/models/en_US-lessac-medium.onnx" "$PIPER_VOICE_SHA256"
  download \
    "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium/en_US-lessac-medium.onnx.json" \
    "$VOICE_HOME/models/en_US-lessac-medium.onnx.json" ""
fi

echo "=== openWakeWord $OPENWAKEWORD_VERSION ==="
# onnxruntime/tflite-runtime have no wheels for Python >= 3.14, so on a
# newer system Python, install a standalone 3.13 via uv and build the
# venv from that instead.
PY_MINOR="$(python3 -c 'import sys; print(sys.version_info[1])')"
PY_MAJOR="$(python3 -c 'import sys; print(sys.version_info[0])')"
if [ "$PY_MAJOR" -eq 3 ] && [ "$PY_MINOR" -le 13 ]; then
  VENV="$VOICE_HOME/venv"
  if [ ! -x "$VENV/bin/python" ]; then
    python3 -m venv "$VENV"
  fi
else
  echo "system Python is $PY_MAJOR.$PY_MINOR; using standalone 3.13 via uv"
  export PATH="$HOME/.local/bin:$PATH"
  if ! command -v uv >/dev/null 2>&1; then
    python3 -m pip install -q --user uv
  fi
  uv python install 3.13
  PY313="$(find "$HOME/.local/share/uv/python" -path '*3.13*/bin/python3.13' -type f 2>/dev/null | sort | tail -1)"
  if [ -z "$PY313" ] || [ ! -x "$PY313" ]; then
    echo "could not find uv-installed python3.13 under ~/.local/share/uv/python" >&2
    exit 1
  fi
  echo "python3.13 at: $PY313"
  VENV="$VOICE_HOME/venv313"
  if [ ! -x "$VENV/bin/python" ]; then
    "$PY313" -m venv "$VENV"
  fi
fi
"$VENV/bin/pip" install -q --upgrade pip
"$VENV/bin/pip" install -q "openwakeword==$OPENWAKEWORD_VERSION"
"$VENV/bin/python" -c "import openwakeword; print('openwakeword import ok')"

echo "=== PATH links + voice.toml ==="
for b in piper needle; do
  ln -sf "$VOICE_HOME/bin/$b" "$HOME/.local/bin/$b"
done
ln -sf "$VENV/bin/openwakeword" "$HOME/.local/bin/openwakeword" 2>/dev/null || true

WAKE_MODEL="$(find "$VENV" -name 'hey_jarvis_v0.1.onnx' 2>/dev/null | head -1)"
if [ -f "$VOICE_HOME/voice.toml" ] && [ "${FORCE_CONFIG:-0}" != "1" ]; then
  echo "voice.toml exists; leaving it alone (FORCE_CONFIG=1 to overwrite)"
else
  cat > "$VOICE_HOME/voice.toml" <<TOML
[wake]
word = "hey jarvis"
model = "$WAKE_MODEL"

[stt]
engine = "tinyasr"
model_dir = "$VOICE_HOME/models"

[tts]
voice_model = "$VOICE_HOME/models/en_US-lessac-medium.onnx"

[mcp]
daemon_url = "$DAEMON_URL"
server_binary = "$VOICE_HOME/bin/opensolarpi-mcp-server"

[brain]
engine = "hybrid"
binary = "needle"
confidence_threshold = 0.7
tools_path = "$VOICE_HOME/needle-tools.json"

[service]
audit_log = "$VOICE_HOME/voice-audit.jsonl"
TOML
  echo "voice.toml written (daemon_url = $DAEMON_URL)"
fi

echo "=== voice runtime setup done ==="
echo "Verify with: tools/voice-smoke-test.sh"

#!/usr/bin/env python3
"""openWakeWord detector wrapper for opensolarpi-voice.

Protocol (what wake.rs speaks): raw s16le 16 kHz mono PCM on stdin;
print a line containing "detection" on stdout when the wake word
fires, then exit 0. This wrapper is the missing producer for that
protocol — the pip `openwakeword` package is a library with no such
CLI, which is why the listener could never start.

Usage: opensolar-wake-detector [--model PATH] [--threshold 0.5]
Without --model, openWakeWord's built-in hey_jarvis model is used.
Installed as /usr/local/bin/opensolar-wake-detector by
opensolar-voice-models / setup-voice-runtime.sh, with a shebang
pointing at the voice venv's python.
"""
import argparse
import sys

import numpy as np


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", default=None, help="openWakeWord .onnx model path")
    ap.add_argument("--threshold", type=float, default=0.5)
    args = ap.parse_args()

    import openwakeword
    from openwakeword.model import Model

    # openWakeWord 0.4.0 API: paths, not names; hey_jarvis ships
    # inside the package.
    path = args.model or openwakeword.models["hey_jarvis"]["model_path"]
    model = Model(wakeword_model_paths=[path])

    # openWakeWord wants 1280-sample (80 ms) chunks at 16 kHz.
    chunk_bytes = 1280 * 2
    buf = b""
    stdin = sys.stdin.buffer
    while True:
        data = stdin.read(chunk_bytes - len(buf))
        if not data:
            return 0  # mic closed: exit clean, caller respawns
        buf += data
        if len(buf) < chunk_bytes:
            continue
        frame = np.frombuffer(buf[:chunk_bytes], dtype=np.int16)
        buf = buf[chunk_bytes:]
        scores = model.predict(frame)
        if scores and max(scores.values()) >= args.threshold:
            print("detection", flush=True)
            return 0


if __name__ == "__main__":
    sys.exit(main())

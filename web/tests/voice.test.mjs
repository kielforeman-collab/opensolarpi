// Unit tests for web/src/lib/voice.ts (offline-only voice helpers):
// the browser-side WAV encoder for the title-bar mic path
// (getUserMedia → MediaRecorder → decode → 16 kHz mono WAV) and the
// turn-size invariant against the daemon's 5 MiB cap. The
// DOM-dependent parts (getUserMedia capture, the POST to
// /api/v1/voice/turn) are covered by the headless-Chromium mic check,
// not here — node has no mic.
// Run via `npm test` (tests/run-tests.mjs compiles voice.ts first).
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  encodeWav16k,
  VOICE_SAMPLE_RATE,
  MAX_RECORD_SECONDS
} from './.compiled/voice.js';

test('encodeWav16k writes a valid 16 kHz mono PCM WAV', async () => {
  const samples = new Float32Array([0, 0.5, -0.5, 1, -1, 0.25]);
  const blob = encodeWav16k(samples, 16000);
  assert.equal(blob.type, 'audio/wav');
  const buf = Buffer.from(await blob.arrayBuffer());
  assert.equal(buf.toString('ascii', 0, 4), 'RIFF');
  assert.equal(buf.toString('ascii', 8, 12), 'WAVE');
  assert.equal(buf.toString('ascii', 12, 16), 'fmt ');
  assert.equal(buf.readUInt16LE(20), 1); // PCM
  assert.equal(buf.readUInt16LE(22), 1); // mono
  assert.equal(buf.readUInt32LE(24), 16000);
  assert.equal(buf.readUInt16LE(34), 16); // bits per sample
  assert.equal(buf.toString('ascii', 36, 40), 'data');
  assert.equal(buf.readUInt32LE(40), 12); // 6 samples * 2 bytes
  // Int16Array truncates toward zero: 0.5 * 32767 = 16383.5 -> 16383.
  assert.equal(buf.readInt16LE(44), 0);
  assert.equal(buf.readInt16LE(46), 16383);
  assert.equal(buf.readInt16LE(48), -16383);
  assert.equal(buf.readInt16LE(50), 32767);
  assert.equal(buf.readInt16LE(52), -32767);
  assert.equal(buf.readInt16LE(54), 8191);
});

test('encodeWav16k resamples 48 kHz to 16 kHz', async () => {
  // A constant signal resamples to the same constant, so the output
  // length is the whole assertion: 48000 in -> 16000 out.
  const samples = new Float32Array(48000).fill(0.5);
  const blob = encodeWav16k(samples, 48000);
  const buf = Buffer.from(await blob.arrayBuffer());
  assert.equal(buf.readUInt32LE(40), 16000 * 2);
  assert.equal(buf.readInt16LE(44), 16383);
  assert.equal(buf.readInt16LE(buf.length - 2), 16383);
});

test('encodeWav16k clamps out-of-range samples', async () => {
  const blob = encodeWav16k(new Float32Array([2, -2]), 16000);
  const buf = Buffer.from(await blob.arrayBuffer());
  assert.equal(buf.readInt16LE(44), 32767);
  assert.equal(buf.readInt16LE(46), -32767);
});

test('a max-length recording fits the daemon 5 MiB turn cap', () => {
  assert.equal(VOICE_SAMPLE_RATE, 16000);
  const maxBytes = 44 + MAX_RECORD_SECONDS * VOICE_SAMPLE_RATE * 2;
  assert.ok(maxBytes < 5 * 1024 * 1024, `${maxBytes} bytes must fit the 5 MiB cap`);
});

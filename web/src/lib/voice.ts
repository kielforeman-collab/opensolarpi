// Offline-only voice for the web GUI (voice rework, Dec 2026).
//
// The cloud chat is gone: no provider, no API key, no fetch to any
// third party. Every turn goes to the local daemon — POST
// /api/v1/voice/turn (raw 16 kHz mono PCM WAV in, JSON
// {transcript, reply, audio_base64?} out, reply audio is local Piper
// synthesis) and POST /api/v1/voice/text (JSON {text} in, same JSON
// out, for typed questions) — and GET /api/v1/voice/status reports
// whether the Pi's always-on `opensolarpi-voice listen` process is
// running. All three routes are admin-auth-gated like every other
// /api/v1/* route, and all go through the existing `apiFetch` helper
// (LAN / tailnet aware, Bearer token from localStorage) — no new
// auth path.
//
// Wake-word split, stated plainly: the browser does NOT listen for
// "hey Jarvis" — it cannot cheaply run openWakeWord continuously.
// The always-on listener is the Pi-side `opensolarpi-voice listen`
// process; this module only polls its status and offers push-to-talk
// (mic button) plus typed questions (POST /api/v1/voice/text). The
// mic path records with MediaRecorder, decodes with the
// Web Audio API, resamples to 16 kHz mono and encodes a WAV in the
// browser, because the daemon's turn endpoint only accepts WAV
// (RIFF/WAVE, 5 MiB cap — 30 s of 16 kHz 16-bit mono is ~960 KiB).

import { apiFetch } from './connection';

export const VOICE_SAMPLE_RATE = 16000;
/** Max mic capture: the daemon caps a turn at 5 MiB; 30 s is ~960 KiB. */
export const MAX_RECORD_SECONDS = 30;

export interface VoiceTurnResult {
  transcript: string;
  reply: string;
  /** Base64 WAV of the local Piper reply, when a voice model is installed. */
  audio_base64?: string | null;
}

export interface VoiceStatus {
  listening: boolean;
  wake_word: string;
  offline_only: boolean;
  last: unknown;
}

/** GET /api/v1/voice/status — is the Pi wake-word listener running? */
export async function fetchVoiceStatus(): Promise<VoiceStatus> {
  const res = await apiFetch('/api/v1/voice/status');
  if (!res.ok) throw new Error(`Voice status HTTP ${res.status}`);
  return res.json() as Promise<VoiceStatus>;
}

/**
 * POST /api/v1/voice/turn — one push-to-talk turn. `wav` must be a
 * 16 kHz mono PCM WAV blob. The daemon serializes turns and fails
 * closed after 120 s, so the client aborts just past that.
 */
export async function postVoiceTurn(wav: Blob): Promise<VoiceTurnResult> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), 125_000);
  try {
    const res = await apiFetch('/api/v1/voice/turn', {
      method: 'POST',
      headers: { 'Content-Type': 'audio/wav' },
      body: wav,
      signal: ctrl.signal
    });
    const body = await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(body?.error || `Voice turn HTTP ${res.status}`);
    return body as VoiceTurnResult;
  } finally {
    clearTimeout(timer);
  }
}

/** POST /api/v1/voice/text — a typed question, same JSON shape as a voice turn. */
export async function postVoiceText(text: string): Promise<VoiceTurnResult> {
  const res = await apiFetch('/api/v1/voice/text', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ text })
  });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(body?.error || `Voice text HTTP ${res.status}`);
  return body as VoiceTurnResult;
}
export function encodeWav16k(samples: Float32Array, sourceRate: number): Blob {
  const ratio = sourceRate / VOICE_SAMPLE_RATE;
  const outLen = Math.max(1, Math.floor(samples.length / ratio));
  const pcm = new Int16Array(outLen);
  for (let i = 0; i < outLen; i++) {
    const pos = i * ratio;
    const idx = Math.floor(pos);
    const frac = pos - idx;
    const a = samples[idx] ?? 0;
    const b = samples[Math.min(idx + 1, samples.length - 1)] ?? 0;
    const v = a + (b - a) * frac;
    pcm[i] = Math.max(-1, Math.min(1, v)) * 32767;
  }
  const dataBytes = pcm.length * 2;
  const buf = new ArrayBuffer(44 + dataBytes);
  const view = new DataView(buf);
  const writeStr = (off: number, s: string) => {
    for (let i = 0; i < s.length; i++) view.setUint8(off + i, s.charCodeAt(i));
  };
  writeStr(0, 'RIFF');
  view.setUint32(4, 36 + dataBytes, true);
  writeStr(8, 'WAVE');
  writeStr(12, 'fmt ');
  view.setUint32(16, 16, true); // PCM chunk size
  view.setUint16(20, 1, true); // PCM format
  view.setUint16(22, 1, true); // mono
  view.setUint32(24, VOICE_SAMPLE_RATE, true);
  view.setUint32(28, VOICE_SAMPLE_RATE * 2, true); // byte rate
  view.setUint16(32, 2, true); // block align
  view.setUint16(34, 16, true); // bits per sample
  writeStr(36, 'data');
  view.setUint32(40, dataBytes, true);
  const bytes = new Uint8Array(buf);
  bytes.set(new Uint8Array(pcm.buffer), 44);
  return new Blob([buf], { type: 'audio/wav' });
}

/** Push-to-talk recorder: MediaRecorder → decode → 16 kHz mono WAV. */
export interface MicRecorder {
  /** Stop capturing and return the encoded WAV. */
  stop: () => Promise<Blob>;
  /** Cancel without producing audio. */
  cancel: () => void;
}

export async function startMicRecording(): Promise<MicRecorder> {
  if (!navigator.mediaDevices?.getUserMedia) {
    throw new Error('This browser has no microphone capture (getUserMedia unavailable).');
  }
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: { echoCancellation: true, noiseSuppression: true }
  });
  const rec = new MediaRecorder(stream);
  const chunks: Blob[] = [];
  rec.ondataavailable = (e) => {
    if (e.data.size > 0) chunks.push(e.data);
  };
  const stopped = new Promise<Blob>((resolve, reject) => {
    rec.onstop = () => {
      stream.getTracks().forEach((t) => t.stop());
      const blob = new Blob(chunks, { type: rec.mimeType || 'audio/webm' });
      blob
        .arrayBuffer()
        .then(async (ab) => {
          const ctx = new AudioContext();
          try {
            const decoded = await ctx.decodeAudioData(ab);
            // Mix down to mono: average the channels.
            const len = decoded.length;
            const mono = new Float32Array(len);
            for (let c = 0; c < decoded.numberOfChannels; c++) {
              const ch = decoded.getChannelData(c);
              for (let i = 0; i < len; i++) mono[i] += ch[i] / decoded.numberOfChannels;
            }
            resolve(encodeWav16k(mono, decoded.sampleRate));
          } finally {
            await ctx.close().catch(() => {});
          }
        })
        .catch((e) => reject(new Error(`Could not decode the recording: ${e instanceof Error ? e.message : e}`)));
    };
    rec.onerror = () => reject(new Error('Microphone recording failed.'));
  });
  rec.start();
  // Auto-stop at the cap so a forgotten mic never exceeds the daemon's 5 MiB turn limit.
  const cap = setTimeout(() => {
    if (rec.state !== 'inactive') rec.stop();
  }, MAX_RECORD_SECONDS * 1000);
  return {
    stop: () => {
      clearTimeout(cap);
      if (rec.state !== 'inactive') rec.stop();
      return stopped;
    },
    cancel: () => {
      clearTimeout(cap);
      if (rec.state !== 'inactive') rec.stop();
      stream.getTracks().forEach((t) => t.stop());
    }
  };
}

/** Play a base64 WAV reply. Returns false when the browser blocks playback (e.g. autoplay policy on a slow turn) — the text reply still shows. */
export async function playReplyAudio(audioBase64: string): Promise<boolean> {
  try {
    const audio = new Audio(`data:audio/wav;base64,${audioBase64}`);
    await audio.play();
    return true;
  } catch {
    return false;
  }
}

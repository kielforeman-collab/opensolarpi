// Headless-Chromium mic check for the offline-only title-bar voice
// listener (web/src/lib/voice.ts). Kiel's bug report: on his desktop
// and laptop the old web chat box never listened at all — typing only.
// This proves the new path actually captures mic audio in a real
// browser, end to end, against a mock daemon:
//
//   getUserMedia (fake mic) -> MediaRecorder -> decodeAudioData ->
//   encodeWav16k -> POST /api/v1/voice/turn -> transcript + reply
//
// It does NOT prove the real daemon's Whisper/Needle/Piper legs —
// those are covered by the Rust integration tests and the live
// round-trip check. The mock daemon only asserts the browser sent a
// valid 16 kHz mono WAV and returns a canned turn.
//
// Run: `node tests/mic-browser-check.mjs` (from web/). Needs the
// Playwright Chromium binary (~/.cache/ms-playwright) and esbuild
// (devDependency). Exits 0 on PASS, 1 on FAIL. Not part of `npm test`
// — it launches a real browser and takes ~30 s.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const testsDir = path.dirname(fileURLToPath(import.meta.url));
const webDir = path.resolve(testsDir, '..');
const tmpDir = path.join(testsDir, '.tmp-mic-check');
fs.mkdirSync(tmpDir, { recursive: true });

const CHROME =
  process.env.CHROME_BIN ||
  path.join(os.homedir(), '.cache/ms-playwright/chromium-1255/chrome-linux64/chrome');
const CDP_PORT = 9333;

let failures = [];
function check(name, ok, detail = '') {
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? ` — ${detail}` : ''}`);
  if (!ok) failures.push(name);
}

// --- Fake mic audio: 3 s of 440 Hz sine, 16 kHz mono 16-bit PCM WAV. ---
function writeFakeMic() {
  const rate = 16000;
  const secs = 3;
  const n = rate * secs;
  const data = Buffer.alloc(n * 2);
  for (let i = 0; i < n; i++) {
    data.writeInt16LE(Math.floor(Math.sin((2 * Math.PI * 440 * i) / rate) * 12000), i * 2);
  }
  const header = Buffer.alloc(44);
  header.write('RIFF', 0);
  header.writeUInt32LE(36 + data.length, 4);
  header.write('WAVE', 8);
  header.write('fmt ', 12);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(rate, 24);
  header.writeUInt32LE(rate * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write('data', 36);
  header.writeUInt32LE(data.length, 40);
  const file = path.join(tmpDir, 'fake-mic.wav');
  fs.writeFileSync(file, Buffer.concat([header, data]));
  return file;
}

// --- Bundle a tiny driver page against the real voice.ts. ---
function buildBundle() {
  const entry = path.join(tmpDir, 'mic-entry.ts');
  fs.writeFileSync(
    entry,
    `
import { startMicRecording, postVoiceTurn, fetchVoiceStatus } from '${webDir}/src/lib/voice.ts';

async function recordWav(seconds: number) {
  const rec = await startMicRecording();
  await new Promise((r) => setTimeout(r, seconds * 1000));
  const wav = await rec.stop();
  const buf = new Uint8Array(await wav.arrayBuffer());
  const view = new DataView(buf.buffer);
  const ascii = (a: number, b: number) => String.fromCharCode(...buf.slice(a, b));
  return {
    type: wav.type,
    size: wav.size,
    riff: ascii(0, 4),
    wave: ascii(8, 12),
    format: view.getUint16(20, true),
    channels: view.getUint16(22, true),
    rate: view.getUint32(24, true),
    bits: view.getUint16(34, true),
    dataBytes: view.getUint32(40, true),
  };
}

(window as any).__voiceTest = {
  recordWav,
  async turn(seconds: number) {
    const rec = await startMicRecording();
    await new Promise((r) => setTimeout(r, seconds * 1000));
    const wav = await rec.stop();
    return postVoiceTurn(wav);
  },
  status: () => fetchVoiceStatus(),
};
`
  );
  const out = path.join(tmpDir, 'bundle.js');
  execFileSync(
    path.join(webDir, 'node_modules/.bin/esbuild'),
    [entry, '--bundle', `--outfile=${out}`, '--format=iife', '--platform=browser'],
    { stdio: 'inherit' }
  );
  return out;
}

// --- Mock daemon: serves the page + bundle, asserts the turn WAV. ---
function startMock(bundlePath) {
  let lastTurn = null;
  const server = http.createServer((req, res) => {
    if (req.url === '/') {
      res.writeHead(200, { 'Content-Type': 'text/html' });
      res.end(
        '<!doctype html><html><body><script src="/bundle.js"></script></body></html>'
      );
    } else if (req.url === '/bundle.js') {
      res.writeHead(200, { 'Content-Type': 'text/javascript' });
      fs.createReadStream(bundlePath).pipe(res);
    } else if (req.url === '/api/v1/voice/status') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          listening: false,
          wake_word: 'hey jarvis',
          offline_only: true,
          last: null
        })
      );
    } else if (req.url === '/api/v1/voice/turn' && req.method === 'POST') {
      const chunks = [];
      req.on('data', (c) => chunks.push(c));
      req.on('end', () => {
        const body = Buffer.concat(chunks);
        lastTurn = {
          bytes: body.length,
          riff: body.toString('ascii', 0, 4),
          wave: body.toString('ascii', 8, 12),
          rate: body.length >= 44 ? body.readUInt32LE(24) : 0,
          channels: body.length >= 44 ? body.readUInt16LE(22) : 0
        };
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            transcript: 'what is the battery at',
            reply: 'Battery is at 74 percent.',
            audio_base64: null
          })
        );
      });
    } else {
      res.writeHead(404);
      res.end();
    }
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => {
      resolve({ server, port: server.address().port, getLastTurn: () => lastTurn });
    });
  });
}

// --- Minimal CDP client over Node's global WebSocket. ---
class Cdp {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl);
    this.nextId = 1;
    this.pending = new Map();
    this.events = [];
    this.ws.onmessage = (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        msg.error ? reject(new Error(JSON.stringify(msg.error))) : resolve(msg.result);
      } else if (msg.method) {
        this.events.push(msg);
      }
    };
  }
  ready() {
    return new Promise((resolve, reject) => {
      this.ws.onopen = resolve;
      this.ws.onerror = reject;
    });
  }
  send(method, params = {}, sessionId) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(
        JSON.stringify(sessionId ? { id, method, params, sessionId } : { id, method, params })
      );
    });
  }
  async waitForEvent(method, timeoutMs = 30000) {
    const start = Date.now();
    while (Date.now() - start < timeoutMs) {
      const i = this.events.findIndex((e) => e.method === method);
      if (i >= 0) return this.events.splice(i, 1)[0];
      await new Promise((r) => setTimeout(r, 100));
    }
    throw new Error(`timed out waiting for ${method}`);
  }
  async evaluate(expression) {
    const r = await this.send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true
    });
    if (r.exceptionDetails) {
      throw new Error(
        `page exception: ${JSON.stringify(r.exceptionDetails.exception?.description || r.exceptionDetails.text)}`
      );
    }
    return r.result.value;
  }
}

async function main() {
  const fakeMic = writeFakeMic();
  const bundle = buildBundle();
  const mock = await startMock(bundle);
  const pageUrl = `http://127.0.0.1:${mock.port}/`;

  const chrome = spawn(CHROME, [
    '--headless=new',
    '--disable-gpu',
    '--no-sandbox',
    `--user-data-dir=${path.join(tmpDir, 'chrome-profile')}`,
    `--remote-debugging-port=${CDP_PORT}`,
    '--use-fake-ui-for-media-stream',
    '--use-fake-device-for-media-stream',
    `--use-file-for-fake-audio-capture=${fakeMic}`,
    '--autoplay-policy=no-user-gesture-required',
    'about:blank'
  ], { stdio: ['ignore', 'pipe', 'pipe'] });
  // Keep Chrome's stderr out of the test output, but surface a launch failure.
  let chromeErr = '';
  chrome.stderr.on('data', (d) => (chromeErr += d));

  try {
    // Wait for the DevTools endpoint (first launch builds a profile
    // and can take a while on a slow VM).
    let wsUrl = null;
    for (let i = 0; i < 150 && !wsUrl; i++) {
      await new Promise((r) => setTimeout(r, 200));
      try {
        const res = await fetch(`http://127.0.0.1:${CDP_PORT}/json/version`);
        const j = await res.json();
        wsUrl = j.webSocketDebuggerUrl;
      } catch {
        /* not up yet */
      }
    }
    if (!wsUrl) throw new Error(`Chrome DevTools never came up: ${chromeErr.slice(-500)}`);

    const browser = new Cdp(wsUrl);
    await browser.ready();
    const { targetId } = await browser.send('Target.createTarget', { url: 'about:blank' });
    const { sessionId } = await browser.send('Target.attachToTarget', {
      targetId,
      flatten: true
    });
    // Session-scoped calls go on the same socket with sessionId.
    const sess = {
      send: (method, params = {}) => browser.send(method, params, sessionId),
      evaluate: async (expression) => {
        const r = await browser.send(
          'Runtime.evaluate',
          { expression, awaitPromise: true, returnByValue: true },
          sessionId
        );
        if (r.exceptionDetails) {
          throw new Error(
            `page exception: ${JSON.stringify(r.exceptionDetails.exception?.description || r.exceptionDetails.text)}`
          );
        }
        return r.result.value;
      }
    };
    await sess.send('Page.enable');
    await sess.send('Runtime.enable');
    await sess.send('Page.navigate', { url: pageUrl });
    await browser.waitForEvent('Page.loadEventFired');
    await new Promise((r) => setTimeout(r, 500));

    // 1. getUserMedia + record + encode: a real WAV comes back.
    const wav = await sess.evaluate('window.__voiceTest.recordWav(2)');
    check('getUserMedia + MediaRecorder capture works', wav && wav.riff === 'RIFF', JSON.stringify(wav));
    check('encoded WAV is 16 kHz mono 16-bit PCM', wav.rate === 16000 && wav.channels === 1 && wav.bits === 16 && wav.format === 1,
      `rate=${wav.rate} ch=${wav.channels} bits=${wav.bits}`);
    check('encoded WAV carries audio', wav.dataBytes > 8000, `${wav.dataBytes} data bytes`);

    // 2. Full turn: record -> POST /api/v1/voice/turn -> transcript + reply.
    const turn = await sess.evaluate('window.__voiceTest.turn(2)');
    check('voice turn returns transcript + reply', turn?.transcript === 'what is the battery at' && turn?.reply === 'Battery is at 74 percent.',
      JSON.stringify(turn));
    const received = mock.getLastTurn();
    check('mock daemon received a valid WAV turn', !!received && received.riff === 'RIFF' && received.wave === 'WAVE' && received.rate === 16000 && received.channels === 1,
      JSON.stringify(received));

    // 3. Status endpoint: offline-only shape.
    const status = await sess.evaluate('window.__voiceTest.status()');
    check('voice status reports offline-only', status?.offline_only === true && status?.wake_word === 'hey jarvis',
      JSON.stringify(status));

    await browser.send('Target.closeTarget', { targetId });
    browser.ws.close();
  } finally {
    chrome.kill('SIGKILL');
    mock.server.close();
  }

  console.log(failures.length === 0 ? '\nMIC CHECK: PASS' : `\nMIC CHECK: FAIL (${failures.join(', ')})`);
  process.exit(failures.length === 0 ? 0 : 1);
}

main().catch((e) => {
  console.error('MIC CHECK: ERROR', e);
  process.exit(1);
});

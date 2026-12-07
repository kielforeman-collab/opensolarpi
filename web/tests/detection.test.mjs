// Unit tests for web/src/lib/detection.ts (candidate ranking / confidence
// display) plus a mock-daemon contract test for the Phase 2 detection
// endpoints (POST /api/v1/detection/scan, GET /api/v1/detection/scan/{id},
// POST /api/v1/detection/confirm). The mock proves the client-side shapes
// match the contract; the real daemon engine is parallel work and is not
// live in this VM, so no test here talks to a real daemon.
// Run via `npm test` (tests/run-tests.mjs compiles detection.ts first).
import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import {
  candidateLabel,
  confidenceBand,
  confidencePct,
  profilesForKind,
  sortCandidatesByConfidence
} from './.compiled/detection.js';

const CANDIDATES = [
  {
    port: '/dev/ttyUSB1',
    profile_id: 'eg4_12000xp',
    kind: 'inverter',
    baud: 9600,
    unit_id: 1,
    confidence: 0.62,
    evidence: 'responded to unit 1, model string matched EG4'
  },
  {
    port: '/dev/ttyUSB0',
    profile_id: 'ruixu_rx12k_saj_h2',
    kind: 'inverter',
    baud: 9600,
    unit_id: 1,
    confidence: 0.97,
    evidence: 'serial matched RUiXU RX-12K, registers 16384..16440 read back'
  },
  {
    port: '/dev/ttyUSB2',
    profile_id: 'ruixu_rx12k_saj_h2',
    kind: 'inverter',
    baud: 9600,
    unit_id: 2,
    confidence: 0.31,
    evidence: 'timeout on most probes'
  }
];

test('sortCandidatesByConfidence: best first, stable for ties', () => {
  const ranked = sortCandidatesByConfidence(CANDIDATES);
  assert.equal(ranked[0].port, '/dev/ttyUSB0');
  assert.equal(ranked[1].port, '/dev/ttyUSB1');
  assert.equal(ranked[2].port, '/dev/ttyUSB2');
  // Input order untouched (the wizard never mutates the scan response).
  assert.equal(CANDIDATES[0].port, '/dev/ttyUSB1');
  const tied = sortCandidatesByConfidence([
    { ...CANDIDATES[0], confidence: 0.5 },
    { ...CANDIDATES[1], confidence: 0.5 }
  ]);
  assert.equal(tied[0].port, '/dev/ttyUSB1');
  assert.equal(tied[1].port, '/dev/ttyUSB0');
});

test('confidencePct: rounds and clamps', () => {
  assert.equal(confidencePct({ confidence: 0.97 }), 97);
  assert.equal(confidencePct({ confidence: 0.625 }), 63);
  assert.equal(confidencePct({ confidence: 1.4 }), 100);
  assert.equal(confidencePct({ confidence: -0.2 }), 0);
  assert.equal(confidencePct({ confidence: Number.NaN }), 0);
});

test('confidenceBand: high >= 80, medium >= 50, else low', () => {
  assert.equal(confidenceBand({ confidence: 0.97 }), 'high');
  assert.equal(confidenceBand({ confidence: 0.8 }), 'high');
  assert.equal(confidenceBand({ confidence: 0.79 }), 'medium');
  assert.equal(confidenceBand({ confidence: 0.5 }), 'medium');
  assert.equal(confidenceBand({ confidence: 0.49 }), 'low');
});

test('candidateLabel: profile + port', () => {
  assert.equal(candidateLabel(CANDIDATES[1]), 'ruixu_rx12k_saj_h2 · /dev/ttyUSB0');
});

test('profilesForKind: battery matches BMS profiles, falls back to all', () => {
  const profiles = [
    { kind: 'inverter', id: 'ruixu_rx12k_saj_h2' },
    { kind: 'bms', id: 'ruixu_rx_lfp48100_bms' },
    { kind: 'can_bms', id: 'lithi2_16_bms' }
  ];
  assert.deepEqual(
    profilesForKind(profiles, 'battery').map((p) => p.id),
    ['ruixu_rx_lfp48100_bms', 'lithi2_16_bms']
  );
  assert.deepEqual(
    profilesForKind(profiles, 'inverter').map((p) => p.id),
    ['ruixu_rx12k_saj_h2']
  );
  // No generator profile shipped yet: the picker shows everything rather
  // than an empty list.
  assert.equal(profilesForKind(profiles, 'generator').length, 3);
});

// --- Mock daemon: the exact contract shape, nothing more. ---------------
function startMockDaemon() {
  const scans = new Map();
  let polls = 0;
  const server = http.createServer((req, res) => {
    const send = (code, obj) => {
      res.writeHead(code, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify(obj));
    };
    let body = '';
    req.on('data', (chunk) => (body += chunk));
    req.on('end', () => {
      const url = new URL(req.url, 'http://127.0.0.1');
      if (req.method === 'POST' && url.pathname === '/api/v1/detection/scan') {
        const scanId = 'scan-test-1';
        scans.set(scanId, { status: 'running' });
        polls = 0;
        return send(200, { scan_id: scanId });
      }
      const scanMatch = url.pathname.match(/^\/api\/v1\/detection\/scan\/([^/]+)$/);
      if (req.method === 'GET' && scanMatch) {
        if (!scans.has(scanMatch[1])) return send(404, { error: 'unknown scan' });
        polls += 1;
        // First poll: still running, no candidates yet. Second: done.
        if (polls < 2) return send(200, { status: 'running', candidates: [] });
        return send(200, { status: 'done', candidates: CANDIDATES.slice(0, 2) });
      }
      if (req.method === 'POST' && url.pathname === '/api/v1/detection/confirm') {
        const parsed = JSON.parse(body || '{}');
        if (!scans.has(parsed.scan_id)) return send(404, { error: 'unknown scan' });
        const c = CANDIDATES[parsed.candidate_index];
        if (!c) return send(400, { error: 'candidate_index out of range' });
        return send(200, {
          id: 'inv-1',
          name: 'Inverter 1',
          kind: c.kind,
          profile_id: c.profile_id
        });
      }
      return send(404, { error: 'not found' });
    });
  });
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => {
      resolve({ server, base: `http://127.0.0.1:${server.address().port}` });
    });
  });
}

test('detection contract (mock daemon): scan → poll → confirm', async () => {
  const { server, base } = await startMockDaemon();
  try {
    // POST /api/v1/detection/scan {} → { scan_id }
    const started = await fetch(`${base}/api/v1/detection/scan`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({})
    });
    assert.equal(started.status, 200);
    const { scan_id } = await started.json();
    assert.equal(typeof scan_id, 'string');
    assert.ok(scan_id.length > 0);

    // GET → running first (empty candidates), then done with ranked candidates.
    const first = await (await fetch(`${base}/api/v1/detection/scan/${scan_id}`)).json();
    assert.equal(first.status, 'running');
    assert.deepEqual(first.candidates, []);
    const done = await (await fetch(`${base}/api/v1/detection/scan/${scan_id}`)).json();
    assert.equal(done.status, 'done');
    assert.equal(done.candidates.length, 2);
    for (const c of done.candidates) {
      assert.equal(typeof c.port, 'string');
      assert.equal(typeof c.profile_id, 'string');
      assert.equal(typeof c.kind, 'string');
      assert.equal(typeof c.baud, 'number');
      assert.equal(typeof c.unit_id, 'number');
      assert.equal(typeof c.confidence, 'number');
      assert.ok(c.confidence >= 0 && c.confidence <= 1);
      assert.equal(typeof c.evidence, 'string');
    }

    // POST /api/v1/detection/confirm { scan_id, candidate_index } → device.
    const confirmed = await fetch(`${base}/api/v1/detection/confirm`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ scan_id, candidate_index: 1 })
    });
    assert.equal(confirmed.status, 200);
    const device = await confirmed.json();
    assert.equal(device.id, 'inv-1');
    assert.equal(device.profile_id, 'ruixu_rx12k_saj_h2');

    // Unknown scan id → 404 (the client's "engine not available" path).
    const missing = await fetch(`${base}/api/v1/detection/scan/nope`);
    assert.equal(missing.status, 404);
  } finally {
    server.close();
  }
});

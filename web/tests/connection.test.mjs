// Paired-device token storage: the durable owner credential must never
// be overwritten by a 1h session token (login/refresh/TOTP rotation).
import { test } from 'node:test';
import assert from 'node:assert/strict';

// Minimal localStorage stub before importing the compiled module.
const store = new Map(); const localStore = new Map();
globalThis.sessionStorage = {
  getItem: (k) => (store.has(k) ? store.get(k) : null),
  setItem: (k, v) => store.set(k, String(v)),
  removeItem: (k) => store.delete(k)
};
globalThis.localStorage = {
  getItem: (k) => (localStore.has(k) ? localStore.get(k) : null),
  setItem: (k, v) => localStore.set(k, String(v)),
  removeItem: (k) => localStore.delete(k)
};

const { loadEdgeToken, saveEdgeToken, isDeviceToken } = await import(
  './.compiled/connection.js'
);

test('device token survives session-token saves, clears on sign-out', () => {
  saveEdgeToken(null);
  saveEdgeToken('osp2.session.payload');
  assert.equal(loadEdgeToken(), 'osp2.session.payload');

  const device = 'osp_dev_v1.sha-512.' + 'ab'.repeat(32);
  saveEdgeToken(device);
  assert.equal(loadEdgeToken(), device);
  assert.ok(isDeviceToken(loadEdgeToken()));

  // Session refresh / TOTP rotation must not clobber the credential.
  saveEdgeToken('osp2.refreshed.payload');
  assert.equal(loadEdgeToken(), device);

  // A fresh claim (new device token) replaces it; sign-out clears it.
  const device2 = 'osp_dev_v1.sha-512.' + 'cd'.repeat(32);
  saveEdgeToken(device2);
  assert.equal(loadEdgeToken(), device2);
  saveEdgeToken(null);
  assert.equal(loadEdgeToken(), null);
});

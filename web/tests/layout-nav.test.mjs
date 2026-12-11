// Shared LCARS nav: layouts/shared-nav.json is the single source of
// truth, stamped into all 20 screens in both homes by
// layouts/generate-nav.mjs. These tests fail loudly if a stamped copy
// goes stale, and prove regeneration is idempotent and propagates.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const generator = path.join(repoRoot, 'layouts/generate-nav.mjs');

function run(root, ...extra) {
  return spawnSync('node', [generator, '--root', root, ...extra], {
    encoding: 'utf8'
  });
}

function sandbox() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'osp-nav-'));
  for (const rel of [
    'layouts',
    'pi-native-egui/layouts',
    'web/src/lib/layouts'
  ]) {
    fs.mkdirSync(path.join(root, rel), { recursive: true });
    for (const f of fs.readdirSync(path.join(repoRoot, rel))) {
      fs.copyFileSync(path.join(repoRoot, rel, f), path.join(root, rel, f));
    }
  }
  return root;
}

function layoutFiles(root) {
  return ['pi-native-egui/layouts', 'web/src/lib/layouts'].flatMap((home) =>
    fs
      .readdirSync(path.join(root, home))
      .filter((f) => f.endsWith('.lcars.json'))
      .map((f) => path.join(root, home, f))
  );
}

test('stamped nav in both homes matches layouts/shared-nav.json', () => {
  const res = run(repoRoot, '--check');
  assert.equal(res.status, 0, res.stderr);
});

test('regeneration is idempotent and propagates a shared-definition change', () => {
  const root = sandbox();
  try {
    assert.equal(run(root).status, 0);
    const once = layoutFiles(root).map((f) => fs.readFileSync(f, 'utf8'));
    assert.equal(run(root).status, 0);
    assert.deepEqual(
      layoutFiles(root).map((f) => fs.readFileSync(f, 'utf8')),
      once
    );

    // Rename a label in the shared definition (and its active map):
    // every one of the 40 stamped copies must follow.
    const defPath = path.join(root, 'layouts/shared-nav.json');
    const def = JSON.parse(fs.readFileSync(defPath, 'utf8'));
    def.items[1].label = 'ENERGY USE';
    def.activeByScreen['opensolarpi-energy'] = 'ENERGY USE';
    fs.writeFileSync(defPath, JSON.stringify(def, null, 2) + '\n');
    assert.equal(run(root, '--check').status, 1, 'stale copies must fail check');
    assert.equal(run(root).status, 0);
    for (const f of layoutFiles(root)) {
      const doc = JSON.parse(fs.readFileSync(f, 'utf8'));
      const nav = doc.widgets.find((w) => w.label === 'NAVIGATION');
      assert.equal(nav.items[1].label, 'ENERGY USE', f);
    }
    assert.equal(run(root, '--check').status, 0);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('hand-editing a stamped nav copy fails the check', () => {
  const root = sandbox();
  try {
    const file = path.join(
      root,
      'web/src/lib/layouts/opensolarpi-energy.lcars.json'
    );
    fs.writeFileSync(
      file,
      fs.readFileSync(file, 'utf8').replace('"ENERGY"', '"POWER"')
    );
    const res = run(root, '--check');
    assert.equal(res.status, 1);
    assert.match(res.stderr, /opensolarpi-energy/);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

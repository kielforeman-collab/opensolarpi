// Shared LCARS chrome: layouts/shared-chrome.json is the single
// source of truth for the chrome (config, title bar, elbows, nav,
// settings sections, SAVE, STATUS strip, footer bar) stamped into
// all 20 egui screens by layouts/generate-chrome.mjs. These tests
// fail loudly if a stamped copy goes stale, and prove regeneration
// is idempotent and propagates.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const generator = path.join(repoRoot, 'layouts/generate-chrome.mjs');

function run(root, ...extra) {
  return spawnSync('node', [generator, '--root', root, ...extra], {
    encoding: 'utf8'
  });
}

function sandbox() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'osp-chrome-'));
  for (const rel of [
    'layouts',
    'pi-native-egui/layouts'
  ]) {
    fs.mkdirSync(path.join(root, rel), { recursive: true });
    for (const f of fs.readdirSync(path.join(repoRoot, rel))) {
      fs.copyFileSync(path.join(repoRoot, rel, f), path.join(root, rel, f));
    }
  }
  return root;
}

function layoutFiles(root) {
  return ['pi-native-egui/layouts'].flatMap((home) =>
    fs
      .readdirSync(path.join(root, home))
      .filter((f) => f.endsWith('.lcars.json'))
      .map((f) => path.join(root, home, f))
  );
}

test('stamped chrome matches layouts/shared-chrome.json', () => {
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

    // Rename a nav label and the footer text in the shared
    // definition: every one of the 20 stamped copies must follow.
    const defPath = path.join(root, 'layouts/shared-chrome.json');
    const def = JSON.parse(fs.readFileSync(defPath, 'utf8'));
    def.nav.items[1].label = 'ENERGY USE';
    def.nav.activeByScreen['opensolarpi-energy'] = 'ENERGY USE';
    def.footerBar.widget.label = 'FOOTER CHANGED';
    fs.writeFileSync(defPath, JSON.stringify(def, null, 2) + '\n');
    assert.equal(run(root, '--check').status, 1, 'stale copies must fail check');
    assert.equal(run(root).status, 0);
    for (const f of layoutFiles(root)) {
      const doc = JSON.parse(fs.readFileSync(f, 'utf8'));
      const nav = doc.widgets.find((w) => w.label === 'NAVIGATION');
      assert.equal(nav.items[1].label, 'ENERGY USE', f);
      assert.ok(
        doc.widgets.some((w) => w.label === 'FOOTER CHANGED'),
        `${f}: footer bar did not follow shared-chrome.json`
      );
    }
    assert.equal(run(root, '--check').status, 0);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('hand-editing a stamped chrome copy fails the check', () => {
  const root = sandbox();
  try {
    const file = path.join(
      root,
      'pi-native-egui/layouts/opensolarpi-energy.lcars.json'
    );
    fs.writeFileSync(
      file,
      fs.readFileSync(file, 'utf8').replace('"ENERGY"', '"POWER"')
    );
    const elbowFile = path.join(
      root,
      'pi-native-egui/layouts/opensolarpi-settings-mqtt.lcars.json'
    );
    fs.writeFileSync(
      elbowFile,
      fs.readFileSync(elbowFile, 'utf8').replace('"OPENSOLARPI"', '"HAND EDITED"')
    );
    const res = run(root, '--check');
    assert.equal(res.status, 1);
    assert.match(res.stderr, /opensolarpi-energy/);
    assert.match(res.stderr, /opensolarpi-settings-mqtt/);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

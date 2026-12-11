// Web cleanup P0: every row in the layout Settings menu must navigate.
// SETTING_SECTIONS (src/lib/layout.ts) is matched by label against the
// statusItems in opensolarpi-settings.lcars.json, and each stem must
// name a real file in src/lib/layouts/. The old table matched only
// 3 of 14 rows; this test keeps all of them live.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const webDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const layoutTs = fs.readFileSync(path.join(webDir, 'src/lib/layout.ts'), 'utf8');
const block = layoutTs.match(/SETTING_SECTIONS[^=]*=\s*\[([\s\S]*?)\];/)[1];
const sections = [...block.matchAll(/\['([^']+)',\s*'([^']+)'\]/g)].map((m) => [m[1], m[2]]);

const settingsDoc = JSON.parse(
  fs.readFileSync(path.join(webDir, 'src/lib/layouts/opensolarpi-settings.lcars.json'), 'utf8')
);
const menuLabels = settingsDoc.widgets
  .filter((w) => w.type === 'status-list')
  .flatMap((w) => (w.statusItems ?? []).map((i) => i.label));

test('every Settings menu row has a SETTING_SECTIONS entry', () => {
  assert.ok(menuLabels.length > 0);
  for (const label of menuLabels) {
    assert.ok(
      sections.some(([name]) => name.toUpperCase() === label.toUpperCase()),
      `menu row "${label}" has no SETTING_SECTIONS entry (dead row)`
    );
  }
});

test('every SETTING_SECTIONS stem names a real layout file', () => {
  assert.equal(sections.length, menuLabels.length);
  for (const [name, stem] of sections) {
    const file = path.join(webDir, 'src/lib/layouts', `${stem}.lcars.json`);
    assert.ok(fs.existsSync(file), `"${name}" -> ${stem}.lcars.json does not exist`);
  }
});

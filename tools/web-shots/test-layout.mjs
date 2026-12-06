// Unit-test web/src/lib/layout.ts under plain node.
// import.meta.glob is a Vite compile-time feature, so the test bundles
// a copy of layout.ts with the glob stubbed to {} (loadAllLayouts is
// not under test here — the vite build already proves the glob works).
import { createRequire } from 'node:module';
const require = createRequire(import.meta.url);
const { build } = require('/home/hatch/workspace/opensolarpi-layout-loader/web/node_modules/esbuild/lib/main.js');
import fs from 'node:fs';
import path from 'node:path';

const webDir = path.resolve(import.meta.dirname, '../../web');
const src = fs.readFileSync(path.join(webDir, 'src/lib/layout.ts'), 'utf8');
const stubbed = src.replace(
  /const rawLayouts = import\.meta\.glob\([^\n]*\n/,
  'const rawLayouts: Record<string, string> = {};\n'
);
if (stubbed === src) throw new Error('glob stub pattern did not match — layout.ts changed?');
const tmpSrc = '/tmp/layout-under-test.ts';
fs.writeFileSync(tmpSrc, stubbed);
await build({
  entryPoints: [tmpSrc],
  bundle: true,
  format: 'esm',
  platform: 'node',
  outfile: '/tmp/layout-under-test.mjs',
  logLevel: 'silent'
});

const L = await import('/tmp/layout-under-test.mjs');
const layoutsDir = path.join(webDir, 'src/lib/layouts');

let failures = 0;
function check(name, cond, extra = '') {
  if (cond) console.log(`ok   ${name}`);
  else { failures++; console.log(`FAIL ${name} ${extra}`); }
}

// 1. All 20 embedded layouts validate clean.
const files = fs.readdirSync(layoutsDir).filter((f) => f.endsWith('.lcars.json'));
check('20 layout files present', files.length === 20, `got ${files.length}`);
const docs = new Map();
for (const f of files) {
  const text = fs.readFileSync(path.join(layoutsDir, f), 'utf8');
  const issues = L.validateLayout(JSON.parse(text));
  check(`validate ${f}`, issues.length === 0, issues.join('; '));
  docs.set(f.replace(/\.lcars\.json$/, ''), L.parseLayoutJson(text));
}

// 2. Picard tokens match the Studio exactly.
const picard = L.themePalette('picard');
check('picard primary', picard.primary === '#6d748c', picard.primary);
check('picard accent', picard.accent === '#ff977b', picard.accent);
check('picard alert', picard.alert === '#e7442a', picard.alert);
check('red-alert background', L.themePalette('red-alert').background === '#080000');

// 3. Binding resolution against a fabricated snapshot.
const snap = {
  totals: { pv_power_w: 10400, load_power_w: 3200, battery_soc_pct: 75, battery_power_w: -1200 },
  inverters: [{ model: 'RUiXU RX-12K', mppts: [{ power_w: 2600 }, { power_w: 2600 }, { power_w: 2600 }, { power_w: 2600 }] }],
  battery_bank: { soc_pct: 75 },
  system: { cpu_temp_c: 52.4, uptime_seconds: 86400 }
};
const pv = L.resolveBinding(snap, { source: 'opensolarpi', path: 'totals.pv_power_w', format: 'number', unit: 'W', decimals: 0 });
check('pv binding resolves', pv !== null && pv.text === '10400 W', pv?.text ?? 'null');
const soc = L.resolveBinding(snap, { source: 'opensolarpi', path: 'totals.battery_soc_pct', format: 'percent', decimals: 0 });
check('soc binding resolves', soc !== null && soc.text === '75%', soc?.text ?? 'null');
const missing = L.resolveBinding(snap, { source: 'opensolarpi', path: 'totals.nope', format: 'number' });
check('missing path → null (renders —)', missing === null);
const demo = L.resolveBinding(snap, { source: 'demo', path: 'x' });
check('demo source → null', demo === null);
const mppt = L.resolvePath(snap, 'inverters[0].mppts[2].power_w');
check('indexed path resolves', mppt === 2600, String(mppt));
const thresh = L.resolveBinding(snap, { source: 'opensolarpi', path: 'system.cpu_temp_c', format: 'number', decimals: 0, thresholds: { warn: 50, alert: 70 } });
check('threshold warn status', thresh !== null && thresh.status === 'caution', thresh?.status ?? 'null');

// 4. Grid geometry: 1-based grid, 1024×600 design space.
const pf = docs.get('opensolarpi-power-flow');
const g = L.gridGeom(pf);
check('design space 1024x600', g.designW === 1024 && g.designH === 600, `${g.designW}x${g.designH}`);
const first = pf.widgets[0];
const r = L.widgetRect(pf, first);
check('first widget rect sane', r.x >= 0 && r.y >= 0 && r.w > 0 && r.h > 0, JSON.stringify(r));
// A widget at col 1 row 1 must start at the origin.
const origin = pf.widgets.find((w) => w.col === 1 && w.row === 1);
if (origin) {
  const ro = L.widgetRect(pf, origin);
  check('col 1 row 1 starts at 0,0', ro.x === 0 && ro.y === 0, JSON.stringify(ro));
} else {
  console.log('note: no col-1 row-1 widget in power-flow; origin check skipped');
}

// 5. Power-flow helpers.
check('formatPower <1kW', L.formatPower(850) === '850 W', L.formatPower(850));
check('formatPower kW', L.formatPower(10400) === '10.40 kW', L.formatPower(10400));
check('nodeBoxHeight solar 4 strings', L.nodeBoxHeight(30, 14, 'solar', undefined, undefined, 4) === Math.round(24 + 30 * 1.15 + 14 * 2.8 + 16) + 4 * 13 + 6);
check('RX-12K spec lines', L.inverterSpecLines('RUiXU RX-12K').length === 2);
check('unknown model has no spec lines', L.inverterSpecLines('Other').length === 0);

// 6. Validation rejects bad docs with named issues.
const bad = { version: 3, config: { columns: 12, rows: 12, rowHeight: 44, gap: 6, themeId: 'nope' }, widgets: [] };
const badIssues = L.validateLayout(bad);
check('bad version + theme rejected', badIssues.length >= 2, badIssues.join('; '));
const dup = JSON.parse(JSON.stringify(pf));
dup.widgets.push({ ...dup.widgets[0] });
check('duplicate id rejected', L.validateLayout(dup).some((i) => i.includes('duplicate id')));
const overflow = JSON.parse(JSON.stringify(pf));
overflow.widgets[0] = { ...overflow.widgets[0], col: 12, colSpan: 2 };
check('grid overflow rejected', L.validateLayout(overflow).some((i) => i.includes('grid bounds')));

console.log(failures === 0 ? '\nALL LAYOUT TESTS PASSED' : `\n${failures} FAILURES`);
process.exit(failures === 0 ? 0 : 1);

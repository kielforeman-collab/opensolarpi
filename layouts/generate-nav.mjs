#!/usr/bin/env node
// Stamp the shared LCARS navigation widget into every layout screen.
//
// The 20 screens exist twice — pi-native-egui/layouts/ (embedded in the
// Pi GUI) and web/src/lib/layouts/ (web preview) — byte-identical,
// enforced by the egui guard test `web_layout_copies_match_embedded`.
// Each screen used to carry a hand-copied nav button-group; the single
// source of truth is now layouts/shared-nav.json.
//
// Usage:
//   node layouts/generate-nav.mjs           regenerate (writes changes)
//   node layouts/generate-nav.mjs --check   fail loudly if any stamped
//                                           copy is stale (CI/tests)
//   node layouts/generate-nav.mjs --root D  operate on repo root D
//                                           (used by the web tests)
//
// Generation is deterministic and idempotent. It preserves each file's
// existing serialization style (minified Studio export vs indent-2),
// key order, widget id, and item ids — only the fields owned by
// shared-nav.json (widget geometry/label/colour, item
// label/code/colour, and which item is active per screen) are stamped.
// Layouts stay self-contained schema-v2 documents, so the Studio
// designer round-trips them unchanged.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const args = process.argv.slice(2);
const check = args.includes('--check');
const rootIdx = args.indexOf('--root');
const root =
  rootIdx >= 0
    ? path.resolve(args[rootIdx + 1])
    : path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

const HOMES = ['pi-native-egui/layouts', 'web/src/lib/layouts'];

const def = JSON.parse(
  fs.readFileSync(path.join(root, 'layouts/shared-nav.json'), 'utf8')
);
const screens = Object.keys(def.activeByScreen);
const labels = def.items.map((i) => i.label);
for (const [stem, active] of Object.entries(def.activeByScreen)) {
  if (!labels.includes(active)) {
    throw new Error(
      `shared-nav.json: active label "${active}" for ${stem} is not one of ${labels.join(', ')}`
    );
  }
}

// Reorder `obj` keys to match `template` (an existing object) where
// possible; keys not in the template keep their construction order at
// the end. Keeps regenerated files byte-stable in each home's style.
function orderLike(obj, template) {
  const out = {};
  for (const k of Object.keys(template ?? {})) {
    if (k in obj) out[k] = obj[k];
  }
  for (const k of Object.keys(obj)) {
    if (!(k in out)) out[k] = obj[k];
  }
  return out;
}

function buildNav(existing, stem) {
  const items = def.items.map((item, i) => {
    const built = {
      id: existing.items?.[i]?.id ?? `n${i + 1}`,
      label: item.label,
      code: item.code,
      color: item.color
    };
    if (item.label === def.activeByScreen[stem]) built.active = true;
    return orderLike(built, existing.items?.[i] ?? existing.items?.[0]);
  });
  return orderLike({ id: existing.id, ...def.widget, items }, existing);
}

// Find the [start, end) span of every top-level object in the
// "widgets" array, respecting strings/escapes. The generator replaces
// only the nav widget's span, so everything else in the file —
// formatting, floats like 56.0, designer key order — stays byte-exact.
function widgetSpans(raw, file) {
  const key = raw.indexOf('"widgets"');
  if (key < 0) throw new Error(`${file}: no "widgets" key`);
  let i = raw.indexOf('[', key);
  if (i < 0) throw new Error(`${file}: "widgets" is not an array`);
  const spans = [];
  i++;
  while (i < raw.length) {
    while (i < raw.length && /[\s,]/.test(raw[i])) i++;
    if (raw[i] === ']') return spans;
    if (raw[i] !== '{') throw new Error(`${file}: unexpected widget entry`);
    const start = i;
    let depth = 0;
    let inStr = false;
    for (; i < raw.length; i++) {
      const c = raw[i];
      if (inStr) {
        if (c === '\\') i++;
        else if (c === '"') inStr = false;
      } else if (c === '"') inStr = true;
      else if (c === '{' || c === '[') depth++;
      else if (c === '}' || c === ']') {
        depth--;
        if (depth === 0) {
          i++;
          break;
        }
      }
    }
    spans.push([start, i]);
  }
  throw new Error(`${file}: unterminated "widgets" array`);
}

function stamp(raw, stem, file) {
  const navs = widgetSpans(raw, file)
    .map(([start, end]) => ({ start, end, widget: JSON.parse(raw.slice(start, end)) }))
    .filter((s) => s.widget.type === 'button-group' && s.widget.label === def.widget.label);
  if (navs.length !== 1) {
    throw new Error(
      `${file}: expected exactly one "${def.widget.label}" button-group, found ${navs.length}`
    );
  }
  const { start, end, widget } = navs[0];
  const nav = buildNav(widget, stem);
  // Minified Studio exports have no newline; everything else is
  // indent-2, widgets nested one level (4-space base indent, read
  // from the existing span's line so we match whatever is there).
  let text;
  if (raw.includes('\n')) {
    const lineStart = raw.lastIndexOf('\n', start) + 1;
    const indent = raw.slice(lineStart, start);
    text = JSON.stringify(nav, null, 2)
      .split('\n')
      .map((line, n) => (n === 0 ? line : indent + line))
      .join('\n');
  } else {
    text = JSON.stringify(nav);
  }
  return raw.slice(0, start) + text + raw.slice(end);
}

let stale = [];
let written = [];
for (const home of HOMES) {
  const dir = path.join(root, home);
  const onDisk = fs
    .readdirSync(dir)
    .filter((f) => f.endsWith('.lcars.json'))
    .map((f) => f.replace(/\.lcars\.json$/, ''))
    .sort();
  const expected = [...screens].sort();
  if (JSON.stringify(onDisk) !== JSON.stringify(expected)) {
    throw new Error(
      `${home}: screens on disk (${onDisk.join(', ')}) do not match ` +
        `shared-nav.json activeByScreen (${expected.join(', ')}) — ` +
        `add/remove the screen in shared-nav.json too`
    );
  }
  for (const stem of screens) {
    const file = path.join(dir, `${stem}.lcars.json`);
    const raw = fs.readFileSync(file, 'utf8');
    const next = stamp(raw, stem, file);
    if (next !== raw) {
      if (check) stale.push(path.relative(root, file));
      else {
        fs.writeFileSync(file, next);
        written.push(path.relative(root, file));
      }
    }
  }
}

if (check && stale.length > 0) {
  console.error(
    `Stale nav in ${stale.length} layout file(s):\n  ${stale.join('\n  ')}\n` +
      `Run: node layouts/generate-nav.mjs`
  );
  process.exit(1);
}
console.log(
  check
    ? `nav check OK: ${screens.length} screens x ${HOMES.length} homes match layouts/shared-nav.json`
    : written.length
      ? `regenerated nav in:\n  ${written.join('\n  ')}`
      : `nav already up to date: ${screens.length} screens x ${HOMES.length} homes`
);

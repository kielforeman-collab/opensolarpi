#!/usr/bin/env node
// Stamp the shared LCARS chrome into every layout screen.
//
// The 20 screens live in pi-native-egui/layouts/ (embedded in the
// Pi GUI). Each screen used to hand-copy the same chrome — grid
// config, title bar, top/bottom elbows, NAVIGATION button-group,
// SETTINGS SECTIONS list, SAVE button, STATUS strip, hardware
// footer bar; the single source of truth is now
// layouts/shared-chrome.json. (Nav alone was generated from
// shared-nav.json from Dec 11, 2026; this generalizes that to all
// chrome. The web app carried a second copy of the screens for its
// dev-only layout preview until Dec 12, 2026, when the web layout
// renderer was deleted.)
//
// Usage:
//   node layouts/generate-chrome.mjs           regenerate (writes changes)
//   node layouts/generate-chrome.mjs --check   fail loudly if any stamped
//                                              copy is stale (CI/tests)
//   node layouts/generate-chrome.mjs --root D  operate on repo root D
//                                              (used by the web tests)
//
// Generation is deterministic and idempotent. It preserves each
// file's existing serialization style (minified Studio export vs
// indent-2), key order, widget id, and item ids — only the fields
// owned by shared-chrome.json are stamped. Layouts stay
// self-contained schema-v2 documents, so the Studio designer
// round-trips them unchanged.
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

const HOME = 'pi-native-egui/layouts';

const def = JSON.parse(
  fs.readFileSync(path.join(root, 'layouts/shared-chrome.json'), 'utf8')
);
const screens = Object.keys(def.screenClass);
const navLabels = def.nav.items.map((i) => i.label);
for (const [stem, active] of Object.entries(def.nav.activeByScreen)) {
  if (!navLabels.includes(active)) {
    throw new Error(
      `shared-chrome.json: nav active label "${active}" for ${stem} is not one of ${navLabels.join(', ')}`
    );
  }
}
for (const [stem, open] of Object.entries(def.sections.openByScreen)) {
  if (!def.sections.items.includes(open)) {
    throw new Error(
      `shared-chrome.json: sections open label "${open}" for ${stem} is not in sections.items`
    );
  }
}

// Reorder `obj` keys to match `template` (an existing object) where
// possible, recursing into nested objects and arrays of objects
// (matched by index); keys not in the template keep their
// construction order at the end. Keeps regenerated files byte-stable
// in each file's style.
function orderLike(obj, template) {
  if (Array.isArray(obj)) {
    return obj.map((v, i) => orderLike(v, Array.isArray(template) ? template[i] : undefined));
  }
  if (obj && typeof obj === 'object') {
    const out = {};
    for (const k of Object.keys(template ?? {})) {
      if (k in obj) out[k] = orderLike(obj[k], template[k]);
    }
    for (const k of Object.keys(obj)) {
      if (!(k in out)) out[k] = orderLike(obj[k], undefined);
    }
    return out;
  }
  return obj;
}

// Build one stamped widget: shared definition fields plus the
// existing widget's id, key-ordered like the existing widget.
function build(existing, fields) {
  return orderLike({ id: existing.id, ...fields }, existing);
}

function buildNav(existing, stem) {
  const items = def.nav.items.map((item, i) => {
    const built = {
      id: existing.items?.[i]?.id ?? `n${i + 1}`,
      label: item.label,
      code: item.code,
      color: item.color
    };
    if (item.label === def.nav.activeByScreen[stem]) built.active = true;
    return built;
  });
  return build(existing, { ...def.nav.widget, items });
}

function buildSections(existing, stem) {
  const statusItems = def.sections.items.map((label, i) => {
    const open = label === def.sections.openByScreen[stem];
    return {
      id: existing.statusItems?.[i]?.id ?? `s${i + 1}`,
      label,
      value: open ? 'OPEN ›' : '›',
      status: 'nominal',
      color: open ? 'accent' : 'ice'
    };
  });
  return build(existing, { ...def.sections.widget, statusItems });
}

function buildStatusStrip(existing) {
  const stripItems = def.statusStrip.stripItems.map((item, i) => ({
    id: existing.stripItems?.[i]?.id ?? `st${i + 1}`,
    ...item
  }));
  return build(existing, { ...def.statusStrip, stripItems });
}

// A chrome widget is found by its shared label or by its shared
// geometry, so renaming a label (or moving the widget) in the
// definition still finds the stale stamped copy to restamp.
function isChrome(w, defWidget) {
  return (
    (defWidget.label !== undefined && w.label === defWidget.label) ||
    (w.type === defWidget.type &&
      w.row === defWidget.row &&
      w.col === defWidget.col &&
      w.colSpan === defWidget.colSpan &&
      w.rowSpan === defWidget.rowSpan)
  );
}

// Chrome pieces expected on a screen, by class. Each entry finds
// its widget in the file and rebuilds it from the shared definition.
function chromeFor(stem) {
  const cls = def.screenClass[stem];
  const title = def.titleBar.titleByScreen[stem];
  const pieces = [
    {
      name: 'title bar',
      match: (w) => w.row === 1 && w.col === 3 && w.type === 'bar',
      build: (w) =>
        build(w, {
          ...def.titleBar.widget,
          label: `${title.barTitle} // ${def.titleBar.headline}`
        })
    },
    {
      name: 'top elbow',
      match: (w) => w.type === 'elbow' && w.corner === 'top-left',
      build: (w) => build(w, def.topElbow)
    },
    {
      name: 'bottom elbow',
      match: (w) => w.type === 'elbow' && w.corner === 'bottom-left',
      build: (w) => build(w, def.bottomElbow)
    },
    {
      name: 'NAVIGATION button-group',
      match: (w) => isChrome(w, def.nav.widget),
      build: (w) => buildNav(w, stem)
    },
    {
      name: 'hardware footer bar',
      match: (w) => isChrome(w, def.footerBar.widget),
      build: (w) =>
        build(w, {
          ...def.footerBar.widget,
          ...(cls === 'settings' ? { binding: def.footerBar.settingsBinding } : {})
        })
    }
  ];
  if (cls === 'settings') {
    pieces.push(
      {
        name: 'SETTINGS SECTIONS list',
        match: (w) => isChrome(w, def.sections.widget),
        build: (w) => buildSections(w, stem)
      },
      {
        name: 'SAVE button',
        match: (w) => isChrome(w, def.save),
        build: (w) => build(w, def.save)
      }
    );
  } else {
    pieces.push({
      name: 'STATUS strip',
      match: (w) => isChrome(w, def.statusStrip),
      build: (w) => buildStatusStrip(w)
    });
  }
  return pieces;
}

// Find the [start, end) span of every top-level object in the
// "widgets" array, respecting strings/escapes. The generator
// replaces only chrome widgets' spans, so everything else in the
// file — formatting, floats like 56.0, designer key order — stays
// byte-exact.
function objectSpan(raw, from, file, what) {
  let i = raw.indexOf('{', from);
  if (i < 0) throw new Error(`${file}: no ${what} object`);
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
      if (depth === 0) return [start, i + 1];
    }
  }
  throw new Error(`${file}: unterminated ${what}`);
}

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
    const [start, end] = objectSpan(raw, i, file, 'widget');
    spans.push([start, end]);
    i = end;
  }
  throw new Error(`${file}: unterminated "widgets" array`);
}

// Serialize a stamped object in the file's style: minified Studio
// exports have no newline; everything else is indent-2, nested at
// the existing span's indent.
function serialize(raw, start, obj) {
  if (!raw.includes('\n')) return JSON.stringify(obj);
  const lineStart = raw.lastIndexOf('\n', start) + 1;
  // Leading whitespace of the span's line (the span may follow a
  // `"config": ` key on the same line).
  const indent = raw.slice(lineStart).match(/^[ \t]*/)[0];
  return JSON.stringify(obj, null, 2)
    .split('\n')
    .map((line, n) => (n === 0 ? line : indent + line))
    .join('\n');
}

function stamp(raw, stem, file) {
  const replacements = [];

  // Grid config: shared fields, per-screen title.
  const configKey = raw.indexOf('"config"');
  if (configKey < 0) throw new Error(`${file}: no "config" key`);
  const [cStart, cEnd] = objectSpan(raw, configKey, file, 'config');
  const existingConfig = JSON.parse(raw.slice(cStart, cEnd));
  const config = orderLike(
    { ...def.config, title: def.titleBar.titleByScreen[stem].configTitle },
    existingConfig
  );
  replacements.push([cStart, cEnd, serialize(raw, cStart, config)]);

  const spans = widgetSpans(raw, file).map(([start, end]) => ({
    start,
    end,
    widget: JSON.parse(raw.slice(start, end))
  }));
  for (const piece of chromeFor(stem)) {
    const found = spans.filter((s) => piece.match(s.widget));
    if (found.length !== 1) {
      throw new Error(
        `${file}: expected exactly one ${piece.name}, found ${found.length}`
      );
    }
    const { start, end, widget } = found[0];
    replacements.push([start, end, serialize(raw, start, piece.build(widget))]);
  }

  // Apply back to front so earlier offsets stay valid.
  replacements.sort((a, b) => b[0] - a[0]);
  let out = raw;
  for (const [start, end, text] of replacements) {
    out = out.slice(0, start) + text + out.slice(end);
  }
  return out;
}

const dir = path.join(root, HOME);
const onDisk = fs
  .readdirSync(dir)
  .filter((f) => f.endsWith('.lcars.json'))
  .map((f) => f.replace(/\.lcars\.json$/, ''))
  .sort();
const expected = [...screens].sort();
if (JSON.stringify(onDisk) !== JSON.stringify(expected)) {
  throw new Error(
    `${HOME}: screens on disk (${onDisk.join(', ')}) do not match ` +
      `shared-chrome.json screenClass (${expected.join(', ')}) — ` +
      `add/remove the screen in shared-chrome.json too`
  );
}

let stale = [];
let written = [];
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

if (check && stale.length > 0) {
  console.error(
    `Stale chrome in ${stale.length} layout file(s):\n  ${stale.join('\n  ')}\n` +
      `Run: node layouts/generate-chrome.mjs`
  );
  process.exit(1);
}
console.log(
  check
    ? `chrome check OK: ${screens.length} screens match layouts/shared-chrome.json`
    : written.length
      ? `regenerated chrome in:\n  ${written.join('\n  ')}`
      : `chrome already up to date: ${screens.length} screens`
);

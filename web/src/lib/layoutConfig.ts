// Layout control wiring helpers (Phase 4 #25) — DOM-free, unit-tested.
// Mirrors pi-native-egui/src/layout_controls.rs: a toggle/slider
// carries `configPath` (`offgrid.*` | `app.*` | `plugins.*` → the
// matching config endpoint, fetch-modify-save); a button carries
// `action`. Edits stage locally and flush on SAVE. GEN actions stay
// two-tap safety-gated in the UI; the daemon also evaluates its AGS
// interlocks on the command.

export type LayoutConfigSection = 'app' | 'offgrid' | 'plugins';

export const KNOWN_LAYOUT_ACTIONS = [
  'ags:start',
  'ags:stop',
  'ags:exercise',
  'save',
  'ota:rollback'
] as const;

export type LayoutAction = (typeof KNOWN_LAYOUT_ACTIONS)[number];

/** First segment of a `configPath` → its section, or null. */
export function configSectionForPath(path: string): LayoutConfigSection | null {
  switch (path.split('.')[0]) {
    case 'app':
      return 'app';
    case 'offgrid':
      return 'offgrid';
    case 'plugins':
      return 'plugins';
    default:
      return null;
  }
}

/** The path inside its document (`offgrid.ags.enabled` → `ags.enabled`). */
export function configSubpath(path: string): string | null {
  const i = path.indexOf('.');
  return i < 0 ? null : path.slice(i + 1);
}

export function isValidConfigPath(path: string): boolean {
  return configSectionForPath(path) !== null && (configSubpath(path)?.length ?? 0) > 0;
}

export function isValidLayoutAction(action: string): boolean {
  return (KNOWN_LAYOUT_ACTIONS as readonly string[]).includes(action);
}

export interface LayoutConfigDocs {
  app?: Record<string, unknown> | null;
  offgrid?: Record<string, unknown> | null;
  plugins?: Record<string, unknown> | null;
}

/** Walk a dotted path inside a plain JSON object. */
export function resolveConfigPath(doc: unknown, path: string): unknown {
  let cur: unknown = doc;
  for (const seg of path.split('.')) {
    if (cur === null || cur === undefined || typeof cur !== 'object') return undefined;
    cur = (cur as Record<string, unknown>)[seg];
  }
  return cur;
}

/** Value a wired control should display: staged edit, then live
 * config, then undefined (fall back to the authored value). */
export function resolveConfigValue(
  docs: LayoutConfigDocs,
  pending: Record<string, unknown>,
  path: string
): unknown {
  if (path in pending) return pending[path];
  const section = configSectionForPath(path);
  const sub = configSubpath(path);
  if (!section || !sub) return undefined;
  const doc = docs[section];
  if (!doc) return undefined;
  return resolveConfigPath(doc, sub);
}

/** Set a dotted path inside a plain JSON object, creating intermediate
 * objects as needed. Mutates `doc`. */
export function setConfigPath(doc: Record<string, unknown>, path: string, value: unknown): void {
  const segs = path.split('.');
  const last = segs.pop()!;
  let cur: Record<string, unknown> = doc;
  for (const seg of segs) {
    const next = cur[seg];
    if (typeof next !== 'object' || next === null || Array.isArray(next)) {
      cur[seg] = {};
    }
    cur = cur[seg] as Record<string, unknown>;
  }
  cur[last] = value;
}

/** Coerce a staged number to the field's current JSON type, so an
 * integer config field never receives `2000.0` (which the daemon
 * would reject on deserialization). */
export function coerceConfigNumber(value: number, current: unknown): number {
  if (typeof current === 'number' && Number.isInteger(current)) return Math.round(value);
  if (current === undefined || current === null) {
    return Number.isInteger(value) ? value : Math.round(value * 10) / 10;
  }
  return Math.round(value * 10) / 10;
}

/** Apply staged edits to clones of the three config documents.
 * Returns only the documents that actually had edits. */
export function applyPendingEdits(
  pending: Record<string, unknown>,
  docs: LayoutConfigDocs
): Partial<LayoutConfigDocs> {
  const out: Partial<LayoutConfigDocs> = {};
  for (const [path, value] of Object.entries(pending)) {
    const section = configSectionForPath(path);
    const sub = configSubpath(path);
    if (!section || !sub) continue;
    const base = docs[section];
    if (!base) continue;
    if (!out[section]) out[section] = JSON.parse(JSON.stringify(base)) as Record<string, unknown>;
    const doc = out[section]!;
    const current = resolveConfigPath(doc, sub);
    const coerced = typeof value === 'number' ? coerceConfigNumber(value, current) : value;
    setConfigPath(doc, sub, coerced);
  }
  return out;
}

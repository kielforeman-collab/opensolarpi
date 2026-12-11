// Layout loader for LCARdS Studio v2 documents (OpenSolarPi).
//
// Mirrors pi-native-egui/src/layout.rs: same validation rules, same
// binding semantics, same Studio token hexes. The three targets
// (egui / web / Slint) must agree on what a layout means, so when
// this file and layout.rs disagree, the Studio schema
// (docs/layout-schema.md) and its zod source (layoutSchema.ts) win.
//
// Live-data rules (schema §5): a binding that is stale (> 5 s),
// errored or unresolvable shows `—`, never a frozen number.

import { isValidConfigPath, isValidLayoutAction } from './layoutConfig';

export type ColorToken =
  | 'primary'
  | 'secondary'
  | 'accent'
  | 'info'
  | 'highlight'
  | 'muted'
  | 'ice'
  | 'alert';

export type ThemeId =
  | 'classic'
  | 'voyager'
  | 'lower-decks'
  | 'lower-decks-padd'
  | 'nemesis-blue'
  | 'picard'
  | 'red-alert'
  | 'custom';

export type BindingSource = 'demo' | 'opensolarpi' | 'home-assistant';
export type BindingFormat = 'number' | 'percent' | 'word';
export type BindingStatus = 'nominal' | 'caution' | 'alert';

export interface Binding {
  source: BindingSource;
  path: string;
  format?: BindingFormat;
  unit?: string;
  decimals?: number;
  scale?: number;
  thresholds?: { warn?: number; alert?: number };
}

/** A power-flow node's binding may be a legacy plain string (demo path). */
export type NodeBinding = Binding | string;

export interface CustomTheme {
  primary?: string;
  secondary?: string;
  accent?: string;
  info?: string;
  highlight?: string;
  muted?: string;
  ice?: string;
  alert?: string;
}

export interface ThemePalette {
  primary: string;
  secondary: string;
  accent: string;
  info: string;
  highlight: string;
  muted: string;
  ice: string;
  alert: string;
  background: string;
  textOnDark: string;
  textOnBlock: string;
}

/** Exact LCARS-26 SDK hexes from the Studio's themes.ts. */
export const STUDIO_THEMES: Record<Exclude<ThemeId, 'custom'>, ThemePalette> = {
  classic: {
    primary: '#eb943a', secondary: '#baa4e5', accent: '#ea9c72', info: '#8899ff',
    highlight: '#edb378', muted: '#c47d69', ice: '#fcc19f', alert: '#cf4f4f',
    background: '#000000', textOnDark: '#baa4e5', textOnBlock: '#000000'
  },
  voyager: {
    primary: '#ffbb33', secondary: '#828cad', accent: '#ffe1ca', info: '#2288ff',
    highlight: '#fb9004', muted: '#74788b', ice: '#99ccff', alert: '#ff3300',
    background: '#000000', textOnDark: '#70b5ff', textOnBlock: '#000000'
  },
  'lower-decks': {
    primary: '#ff7700', secondary: '#ff4400', accent: '#ffaa44', info: '#ffcc99',
    highlight: '#ff9911', muted: '#cc5500', ice: '#ffeecc', alert: '#ff3300',
    background: '#000000', textOnDark: '#ff9911', textOnBlock: '#000000'
  },
  'lower-decks-padd': {
    primary: '#5588ee', secondary: '#7799dd', accent: '#66ccff', info: '#88eeff',
    highlight: '#99ccff', muted: '#455580', ice: '#f3f3fc', alert: '#ff3300',
    background: '#000000', textOnDark: '#7799dd', textOnBlock: '#000000'
  },
  'nemesis-blue': {
    primary: '#2266ff', secondary: '#6699ff', accent: '#d29270', info: '#88bbff',
    highlight: '#ff8833', muted: '#52526a', ice: '#ebf0ff', alert: '#da2537',
    background: '#000000', textOnDark: '#6699ff', textOnBlock: '#000000'
  },
  picard: {
    primary: '#6d748c', secondary: '#9ea5ba', accent: '#ff977b', info: '#37a6d1',
    highlight: '#d2d5df', muted: '#52596e', ice: '#41c4f7', alert: '#e7442a',
    background: '#000000', textOnDark: '#9ea5ba', textOnBlock: '#000000'
  },
  'red-alert': {
    primary: '#ee2222', secondary: '#aa1111', accent: '#ff6655', info: '#cc3322',
    highlight: '#ff9988', muted: '#881111', ice: '#ffbbbb', alert: '#ff0000',
    background: '#080000', textOnDark: '#ff4433', textOnBlock: '#000000'
  }
};

export function themePalette(themeId: ThemeId, custom?: CustomTheme): ThemePalette {
  if (themeId === 'custom' && custom) {
    const base = STUDIO_THEMES.picard;
    return {
      primary: custom.primary ?? base.primary,
      secondary: custom.secondary ?? base.secondary,
      accent: custom.accent ?? base.accent,
      info: custom.info ?? base.info,
      highlight: custom.highlight ?? base.highlight,
      muted: custom.muted ?? base.muted,
      ice: custom.ice ?? base.ice,
      alert: custom.alert ?? base.alert,
      background: base.background,
      textOnDark: base.textOnDark,
      textOnBlock: base.textOnBlock
    };
  }
  return STUDIO_THEMES[themeId === 'custom' ? 'picard' : themeId];
}

export function tokenColor(pal: ThemePalette, token: ColorToken | undefined): string {
  switch (token) {
    case 'secondary': return pal.secondary;
    case 'accent': return pal.accent;
    case 'info': return pal.info;
    case 'highlight': return pal.highlight;
    case 'muted': return pal.muted;
    case 'ice': return pal.ice;
    case 'alert': return pal.alert;
    default: return pal.primary;
  }
}

/** Studio typography defaults (typography.ts DEFAULT_ROLE_SIZES): [value, label, sublabel]. */
export const TYPOGRAPHY: Record<string, [number, number, number]> = {
  elbow: [14, 14, 10],
  bar: [24, 24, 11],
  'text-bar': [30, 30, 12],
  button: [16, 16, 11],
  'button-group': [14, 14, 10],
  slider: [14, 14, 12],
  toggle: [14, 14, 12],
  readout: [30, 12, 10],
  'bar-graph': [11, 12, 9],
  gauge: [22, 12, 8],
  'status-list': [11, 12, 11],
  'power-flow': [30, 16, 14],
  'power-node': [30, 16, 14],
  'flow-line': [30, 16, 14],
  dpad: [14, 16, 14],
  'alert-symbol': [14, 16, 14],
  'hero-readout': [64, 16, 14],
  'status-strip': [16, 16, 14],
  'line-chart': [16, 16, 14]
};

export function typeSizes(type: string, overrides?: { value?: number; label?: number; sublabel?: number }): [number, number, number] {
  const d = TYPOGRAPHY[type] ?? [16, 16, 12];
  return [overrides?.value ?? d[0], overrides?.label ?? d[1], overrides?.sublabel ?? d[2]];
}

// ---------------------------------------------------------------------------
// Document model (mirrors layout.rs)
// ---------------------------------------------------------------------------

export interface TypeScale { base?: number; ratio?: number }
export interface CanvasConfig {
  title?: string;
  columns: number;
  rows: number;
  rowHeight: number;
  gap: number;
  themeId: ThemeId;
  customTheme?: CustomTheme;
  snapToGrid?: boolean;
  typeScale?: TypeScale;
  targetWidth?: number;
  targetHeight?: number;
}

export interface ButtonItem { id: string; label: string; code?: string; color?: ColorToken; icon?: string; sublabel?: string }
export interface StatusItem { id: string; label: string; value?: string; binding?: Binding; color?: ColorToken; status?: 'nominal' | 'caution' | 'alert' }
export interface BarItem { label: string; value?: number; binding?: Binding; color?: ColorToken; max?: number }
export interface BulletItem { label: string; color?: ColorToken }
export interface AccordionItem { title: string; body?: string }
export interface ChartSeries { id: string; label: string; color: ColorToken; binding?: Binding; values?: number[] }
export interface PowerFlowNode {
  id: string; kind: string; label: string; sublabel?: string; code?: string;
  value?: number; unit?: string; color?: ColorToken; binding?: NodeBinding;
  x: number; y: number; state?: string; model?: string; specLines?: string[];
  secondaryValue?: number; secondaryUnit?: string; showIcon?: boolean;
  showSecondary?: boolean; showStrings?: boolean; showGraph?: boolean; showState?: boolean;
}
export interface PowerFlowEdge { id: string; from: string; to: string; fromFace?: string; toFace?: string; widthExtra?: number; duration?: number; speed?: number; color?: ColorToken; altColor?: ColorToken; alternateColors?: boolean; showArrow?: boolean }
export interface FlowLineRef { from: string; to: string; fromFace?: string; toFace?: string; widthExtra?: number; duration?: number; speed?: number; color?: ColorToken; altColor?: ColorToken; alternateColors?: boolean; showArrow?: boolean }

export interface Widget {
  id: string;
  type: string;
  col: number; row: number; colSpan: number; rowSpan: number;
  colOff?: number; rowOff?: number; colSpanOff?: number; rowSpanOff?: number;
  label?: string; sublabel?: string; code?: string; entityId?: string;
  binding?: Binding; color?: ColorToken; secondaryColor?: ColorToken;
  sound?: string; locked?: boolean; hidden?: boolean; padding?: number; opacity?: number;
  corner?: string; elbowBarSize?: number; elbowPillarSize?: number; elbowStyle?: string;
  elbowOuterCurve?: number; elbowInnerCurve?: number; elbowGap?: number; elbowDiagonalAngle?: number;
  capStyle?: string; orientation?: string; align?: string; notchPosition?: string;
  active?: boolean; value?: number; min?: number; max?: number; unit?: string;
  onLabel?: string; offLabel?: string;
  /** Config path this control writes, e.g. `offgrid.ags.enabled` (Phase 4 #25).
   * First segment selects the config document / daemon endpoint:
   * `offgrid.*` → PUT /api/v1/offgrid/config, `app.*` → PUT /api/v1/config,
   * `plugins.*` → PUT /api/v1/plugins/config. Only on toggle/slider. */
  configPath?: string;
  /** Button action: `ags:start` | `ags:stop` | `ags:exercise` | `save` |
   * `ota:rollback` (Phase 4 #25). Only on button/flatside-button. */
  action?: string;
  items?: ButtonItem[]; accordionItems?: AccordionItem[];
  keypadFooterLabels?: string[]; keypadBuffer?: string;
  bars?: BarItem[]; statusItems?: StatusItem[]; bulletItems?: BulletItem[];
  alertLog?: boolean; // status-list bound to the daemon's alert history
  schematicPreset?: string; animated?: boolean; cascadeCols?: number; cascadeBullets?: boolean;
  bodyText?: string; imageUrl?: string;
  powerFlowPreset?: string; nodes?: PowerFlowNode[]; edges?: PowerFlowEdge[];
  flowWidthExtra?: number; flowAlternateColors?: boolean; flowShowArrow?: boolean;
  stringGraphs?: boolean; hiddenStrings?: boolean;
  powerNodeKind?: string; powerNodeRole?: string; powerNodeState?: string; powerNodeModel?: string;
  powerNodeSpecLines?: string[]; powerNodeSecondaryValue?: number; powerNodeSecondaryUnit?: string;
  powerNodeShowIcon?: boolean; powerNodeShowSecondary?: boolean; powerNodeShowStrings?: boolean;
  powerNodeShowGraph?: boolean; powerNodeShowState?: boolean;
  flowLineFrom?: string; flowLineTo?: string; flowLineFromFace?: string; flowLineToFace?: string;
  flowLineWidthExtra?: number; flowLineDuration?: number; flowLineSpeed?: number;
  flowLineColor?: ColorToken; flowLineAltColor?: ColorToken; flowLineAlternateColors?: boolean;
  flowLineShowArrow?: boolean;
  dpadSegments?: number; dpadShowLabels?: boolean;
  fontSizePercent?: number; fontSize?: number; labelSize?: number; sublabelSize?: number;
  fontWeight?: number; chartSeries?: ChartSeries[]; alertBandStyle?: string; alertBandGrow?: number;
  alertBandSpeed?: number; showClock?: boolean; stripItems?: StatusItem[];
  renderHint?: string; [key: string]: unknown;
}

export interface LayoutDoc {
  version?: number;
  target?: string;
  config: CanvasConfig;
  widgets: Widget[];
}

export const WIDGET_TYPES = new Set([
  'elbow', 'bar', 'text-bar', 'button', 'button-group', 'toggle', 'slider',
  'readout', 'hero-readout', 'bar-graph', 'gauge', 'status-list', 'status-strip',
  'line-chart', 'power-flow', 'power-node', 'flow-line', 'alert-symbol',
  'heading', 'blockquote', 'bullet-list', 'clock', 'keypad', 'dpad',
  'accordion', 'cascade', 'schematic', 'image-frame', 'emblem', 'group',
  'spacer', 'alert-band', 'divider'
]);

const THEME_IDS = new Set(['classic', 'voyager', 'lower-decks', 'lower-decks-padd', 'nemesis-blue', 'picard', 'red-alert', 'custom']);
const COLOR_TOKENS = new Set(['primary', 'secondary', 'accent', 'info', 'highlight', 'muted', 'ice', 'alert']);
const HEX = /^#[0-9a-fA-F]{6}$/;

function isNum(v: unknown): v is number { return typeof v === 'number' && Number.isFinite(v); }
function range(issues: string[], where: string, v: number | undefined, lo: number, hi: number) {
  if (v !== undefined && (!isNum(v) || v < lo || v > hi)) issues.push(`${where} must be ${lo}–${hi}, got ${v}`);
}

// ---------------------------------------------------------------------------
// Validation — mirrors the zod schema ranges plus the cross-references
// the zod schema does not check (duplicate ids, grid bounds, dangling
// flow-line / group / edge references).
// ---------------------------------------------------------------------------

export function validateLayout(doc: unknown): string[] {
  const issues: string[] = [];
  if (!doc || typeof doc !== 'object') return ['document must be an object'];
  const d = doc as Record<string, unknown>;
  if (d.version !== undefined && d.version !== 1 && d.version !== 2) issues.push(`version must be 1 or 2, got ${d.version}`);
  if (d.target !== undefined && d.target !== 'opensolarpi') issues.push(`target must be "opensolarpi", got ${d.target}`);
  const cfg = d.config as Record<string, unknown> | undefined;
  if (!cfg || typeof cfg !== 'object') return [...issues, 'config is required'];
  for (const f of ['columns', 'rows', 'rowHeight', 'gap']) {
    if (!isNum(cfg[f] as number)) issues.push(`config.${f} is required and must be a number`);
  }
  range(issues, 'config.columns', cfg.columns as number, 1, 64);
  range(issues, 'config.rows', cfg.rows as number, 1, 64);
  range(issues, 'config.rowHeight', cfg.rowHeight as number, 8, 256);
  range(issues, 'config.gap', cfg.gap as number, 0, 64);
  range(issues, 'config.targetWidth', cfg.targetWidth as number | undefined, 320, 3840);
  range(issues, 'config.targetHeight', cfg.targetHeight as number | undefined, 240, 2160);
  if (typeof cfg.themeId !== 'string' || !THEME_IDS.has(cfg.themeId)) issues.push(`config.themeId unknown: ${cfg.themeId}`);
  if (cfg.themeId === 'custom' && !cfg.customTheme) issues.push('config.themeId is custom but customTheme is missing');
  if (cfg.customTheme && typeof cfg.customTheme === 'object') {
    for (const [k, v] of Object.entries(cfg.customTheme as Record<string, unknown>)) {
      if (typeof v === 'string' && !HEX.test(v)) issues.push(`customTheme.${k} must be a #rrggbb hex, got ${v}`);
    }
  }
  const ts = cfg.typeScale as Record<string, unknown> | undefined;
  if (ts) {
    range(issues, 'config.typeScale.base', ts.base as number | undefined, 8, 32);
    if (ts.ratio !== undefined && ts.ratio !== 1.2 && ts.ratio !== 1.25) issues.push(`config.typeScale.ratio must be 1.2 or 1.25, got ${ts.ratio}`);
  }
  const widgets = d.widgets as unknown[];
  if (!Array.isArray(widgets)) return [...issues, 'widgets must be an array'];
  const ids = new Set<string>();
  const cols = (cfg.columns as number) || 12;
  const rows = (cfg.rows as number) || 12;
  for (const wRaw of widgets) {
    const w = wRaw as Record<string, unknown>;
    const where = `widget ${String(w.id ?? '?')}`;
    if (typeof w.id !== 'string' || !w.id) { issues.push('widget without an id'); continue; }
    if (ids.has(w.id)) issues.push(`${where}: duplicate id`);
    ids.add(w.id);
    if (typeof w.type !== 'string' || !WIDGET_TYPES.has(w.type)) { issues.push(`${where}: unknown type ${w.type}`); continue; }
    const col = w.col as number, row = w.row as number, cs = w.colSpan as number, rs = w.rowSpan as number;
    if (!isNum(col) || !isNum(row) || !isNum(cs) || !isNum(rs)) { issues.push(`${where}: col/row/colSpan/rowSpan must be numbers`); continue; }
    if (col < 1 || row < 1 || cs < 1 || rs < 1 || col + cs - 1 > cols || row + rs - 1 > rows) {
      issues.push(`${where}: grid bounds exceeded (col ${col}+${cs}-1 > ${cols} or row ${row}+${rs}-1 > ${rows})`);
    }
    for (const f of ['colOff', 'rowOff', 'colSpanOff', 'rowSpanOff']) range(issues, `${where}.${f}`, w[f] as number | undefined, 0, 7);
    if (w.color !== undefined && !COLOR_TOKENS.has(String(w.color))) issues.push(`${where}.color unknown token ${w.color}`);
    if (w.secondaryColor !== undefined && !COLOR_TOKENS.has(String(w.secondaryColor))) issues.push(`${where}.secondaryColor unknown token ${w.secondaryColor}`);
    range(issues, `${where}.opacity`, w.opacity as number | undefined, 0.05, 1);
    range(issues, `${where}.padding`, w.padding as number | undefined, 0, 64);
    if (w.fontWeight !== undefined && ![400, 600, 700].includes(w.fontWeight as number)) issues.push(`${where}.fontWeight must be 400, 600 or 700, got ${w.fontWeight}`);
    range(issues, `${where}.alertBandGrow`, w.alertBandGrow as number | undefined, 1, 4);
    range(issues, `${where}.flowWidthExtra`, w.flowWidthExtra as number | undefined, 0, 32);
    range(issues, `${where}.flowLineWidthExtra`, w.flowLineWidthExtra as number | undefined, 0, 32);
    if (w.stripItems !== undefined && Array.isArray(w.stripItems) && w.stripItems.length > 4) issues.push(`${where}.stripItems must have at most 4 items`);
    if (w.dpadSegments !== undefined) range(issues, `${where}.dpadSegments`, w.dpadSegments as number, 1, 9);
    checkBinding(issues, `${where}.binding`, w.binding);
    // Phase 4 #25: control wiring must name a real config path /
    // action — a typo fails validation, never a button that looks
    // live and writes nowhere.
    if (w.configPath !== undefined) {
      if (!isValidConfigPath(w.configPath as string)) issues.push(`${where}.configPath unknown: ${w.configPath} (want offgrid.* | app.* | plugins.*)`);
      if (w.type !== 'toggle' && w.type !== 'slider') issues.push(`${where}.configPath is only meaningful on toggle/slider, not ${w.type}`);
    }
    if (w.action !== undefined) {
      if (!isValidLayoutAction(w.action as string)) issues.push(`${where}.action unknown: ${w.action}`);
      if (w.type !== 'button' && w.type !== 'flatside-button') issues.push(`${where}.action is only meaningful on button/flatside-button, not ${w.type}`);
    }
    if (Array.isArray(w.chartSeries)) {
      if (w.chartSeries.length > 4) issues.push(`${where}.chartSeries must have at most 4 series`);
      for (const sr of w.chartSeries as Record<string, unknown>[]) {
        checkBinding(issues, `${where}.chartSeries.${sr.id}.binding`, sr.binding);
        if (Array.isArray(sr.values) && sr.values.length > 288) issues.push(`${where}.chartSeries.${sr.id}.values must have at most 288 points`);
      }
    }
    if (Array.isArray(w.statusItems)) for (const it of w.statusItems as Record<string, unknown>[]) checkBinding(issues, `${where}.statusItems.${it.id}.binding`, it.binding);
    if (Array.isArray(w.bars)) for (const b of w.bars as Record<string, unknown>[]) checkBinding(issues, `${where}.bars.${b.label}.binding`, b.binding);
    if (Array.isArray(w.stripItems)) for (const it of w.stripItems as Record<string, unknown>[]) checkBinding(issues, `${where}.stripItems.${it.id}.binding`, it.binding);
  }
  // Dangling references.
  const byId = new Map(widgets.map((w) => [(w as Widget).id, w as Widget]));
  for (const w of widgets as Widget[]) {
    if (w.type === 'flow-line') {
      if (w.flowLineFrom && !byId.has(w.flowLineFrom)) issues.push(`widget ${w.id}: flowLineFrom ${w.flowLineFrom} does not exist`);
      if (w.flowLineTo && !byId.has(w.flowLineTo)) issues.push(`widget ${w.id}: flowLineTo ${w.flowLineTo} does not exist`);
    }
    if (w.type === 'power-flow' && w.nodes && w.edges) {
      const nodeIds = new Set(w.nodes.map((n) => n.id));
      for (const e of w.edges) {
        if (!nodeIds.has(e.from)) issues.push(`widget ${w.id}: edge ${e.id} from ${e.from} does not exist`);
        if (!nodeIds.has(e.to)) issues.push(`widget ${w.id}: edge ${e.id} to ${e.to} does not exist`);
      }
    }
  }
  return issues;
}

function checkBinding(issues: string[], where: string, b: unknown) {
  if (b === undefined || b === null) return;
  if (typeof b === 'string') return; // legacy plain-string demo binding
  const bb = b as Record<string, unknown>;
  if (!['demo', 'opensolarpi', 'home-assistant'].includes(String(bb.source))) issues.push(`${where}.source unknown: ${bb.source}`);
  if (typeof bb.path !== 'string' || !bb.path) issues.push(`${where}.path is required`);
  if (bb.format !== undefined && !['number', 'percent', 'word'].includes(String(bb.format))) issues.push(`${where}.format unknown: ${bb.format}`);
  range(issues, `${where}.decimals`, bb.decimals as number | undefined, 0, 6);
  if (bb.scale !== undefined && (!isNum(bb.scale as number) || (bb.scale as number) <= 0)) issues.push(`${where}.scale must be positive, got ${bb.scale}`);
}

/** Parse + validate a layout JSON string. Throws an Error listing every issue. */
export function parseLayoutJson(text: string): LayoutDoc {
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch (e) {
    throw new Error(`invalid JSON: ${(e as Error).message}`);
  }
  const issues = validateLayout(raw);
  if (issues.length > 0) throw new Error(`invalid layout: ${issues.join('; ')}`);
  return raw as LayoutDoc;
}

// ---------------------------------------------------------------------------
// Binding resolution — mirrors layout.rs resolve_binding.
// ---------------------------------------------------------------------------

export interface ResolvedBinding {
  text: string;
  status: BindingStatus;
  displayNumeric: number | null;
  rawNumeric: number | null;
}

export function resolvePath(snapshot: unknown, path: string): unknown {
  let cur: unknown = snapshot;
  for (const seg of path.split('.')) {
    if (cur === null || cur === undefined) return undefined;
    const m = /^([A-Za-z0-9_]+)(?:\[(\d+)\])?$/.exec(seg);
    if (!m) return undefined;
    cur = (cur as Record<string, unknown>)[m[1]];
    if (m[2] !== undefined) {
      if (!Array.isArray(cur)) return undefined;
      cur = cur[Number(m[2])];
    }
  }
  return cur;
}

export function nodeBinding(b: NodeBinding | undefined): Binding | undefined {
  if (b === undefined) return undefined;
  if (typeof b === 'string') return { source: 'demo', path: b };
  return b;
}

export function formatDemoValue(value: number, binding: Binding | undefined, unitOverride?: string | null): string {
  // No binding: the Studio shows the raw value (`String(value)`) — "0",
  // not "0.0".
  if (!binding) return String(value);
  const unit = unitOverride ?? binding.unit;
  const scaled = value * (binding.scale ?? 1);
  switch (binding.format ?? 'number') {
    case 'percent': return `${formatNumber(scaled, binding.decimals ?? 0)}%`;
    case 'word': return String(value);
    default: return unit ? `${formatNumber(scaled, binding.decimals ?? 1)} ${unit}` : formatNumber(scaled, binding.decimals ?? 1);
  }
}

export function formatNumber(v: number, decimals: number): string {
  if (decimals === 0) return Math.round(v).toString();
  return v.toFixed(decimals);
}

/**
 * Resolve a binding against the snapshot. Returns null when the value
 * is missing / not a number / the source is not opensolarpi — the
 * caller renders `—` for that. Thresholds apply to the displayed
 * (scaled) value.
 */
export function resolveBinding(snapshot: unknown, b: Binding): ResolvedBinding | null {
  if (b.source !== 'opensolarpi') return null;
  const raw = resolvePath(snapshot, b.path);
  if (typeof raw !== 'number' || !Number.isFinite(raw)) return null;
  const scaled = raw * (b.scale ?? 1);
  let status: BindingStatus = 'nominal';
  if (b.thresholds?.alert !== undefined && scaled >= b.thresholds.alert) status = 'alert';
  else if (b.thresholds?.warn !== undefined && scaled >= b.thresholds.warn) status = 'caution';
  const decimals = b.decimals ?? 1;
  let text: string;
  switch (b.format ?? 'number') {
    case 'percent': text = `${formatNumber(scaled, decimals)}%`; break;
    case 'word': text = String(raw); break;
    default: text = b.unit ? `${formatNumber(scaled, decimals)} ${b.unit}` : formatNumber(scaled, decimals);
  }
  return { text, status, displayNumeric: scaled, rawNumeric: raw };
}

/** Live value for a widget binding: null when unavailable (render `—`). */
export function liveValue(snapshot: unknown | null, fresh: boolean, b: Binding | undefined): ResolvedBinding | null {
  if (!b || !snapshot || !fresh) return null;
  if (b.source === 'demo') return null;
  return resolveBinding(snapshot, b);
}

export function statusColor(pal: ThemePalette, fallback: string, st: BindingStatus): string {
  if (st === 'alert') return pal.alert;
  if (st === 'caution') return pal.highlight;
  return fallback;
}

// ---------------------------------------------------------------------------
// Grid geometry (design space, px)
// ---------------------------------------------------------------------------

export interface Rect { x: number; y: number; w: number; h: number }

export function gridGeom(doc: LayoutDoc): { designW: number; designH: number; cellW: number; rowH: number; gap: number } {
  const cfg = doc.config;
  const gap = cfg.gap ?? 6;
  const rowH = cfg.rowHeight ?? 44;
  const designW = cfg.targetWidth ?? 1024;
  const designH = cfg.targetHeight ?? (cfg.rows * rowH + (cfg.rows - 1) * gap);
  const cellW = (designW - gap * (cfg.columns - 1)) / cfg.columns;
  return { designW, designH, cellW, rowH, gap };
}

/** A widget's rect in design px. The JSON grid is 1-based; sub-grid offsets are eighths of a cell. */
export function widgetRect(doc: LayoutDoc, w: Widget): Rect {
  const g = gridGeom(doc);
  const off = (v: number | undefined) => (v ?? 0) / 8;
  const unitX = g.cellW + g.gap;
  const unitY = g.rowH + g.gap;
  const x = (w.col - 1) * unitX + off(w.colOff) * unitX;
  const y = (w.row - 1) * unitY + off(w.rowOff) * unitY;
  const width = w.colSpan * g.cellW + (w.colSpan - 1) * g.gap + off(w.colSpanOff) * g.cellW;
  const height = w.rowSpan * g.rowH + (w.rowSpan - 1) * g.gap + off(w.rowSpanOff) * g.rowH;
  return { x, y, w: width, h: height };
}

export function visibleWidgets(doc: LayoutDoc): Widget[] {
  return doc.widgets.filter((w) => !w.hidden);
}

// ---------------------------------------------------------------------------
// Screen registries (the 20 embedded layouts)
// ---------------------------------------------------------------------------

export const SCREENS = [
  'opensolarpi-power-flow',
  'opensolarpi-energy',
  'opensolarpi-devices',
  'opensolarpi-controls',
  'opensolarpi-alerts',
  'opensolarpi-settings'
] as const;

export const SETTING_SUBPAGES = [
  'opensolarpi-settings-site-and-polling',
  'opensolarpi-settings-alerts-and-thresholds',
  'opensolarpi-settings-display-and-sound',
  'opensolarpi-settings-wifi-and-network',
  'opensolarpi-settings-system-and-power',
  'opensolarpi-settings-generator-and-ags',
  'opensolarpi-settings-user-and-admin',
  'opensolarpi-settings-devices-and-profiles',
  'opensolarpi-settings-remote-and-sites',
  'opensolarpi-settings-ecosystem-and-integrations',
  'opensolarpi-settings-tou-and-rates',
  'opensolarpi-settings-updates-and-backup',
  'opensolarpi-settings-appearance',
  'opensolarpi-settings-security-and-2fa'
] as const;

// Labels must match the statusItems in opensolarpi-settings.lcars.json
// exactly, and stems must name real files in ./layouts/ — the old
// table matched only 3 of 14 rows, leaving 11 dead rows (audit P0).
export const SETTING_SECTIONS: [string, string][] = [
  ['Site & Polling', 'opensolarpi-settings-site-and-polling'],
  ['Devices', 'opensolarpi-settings-devices'],
  ['Write Safety', 'opensolarpi-settings-write-safety'],
  ['Generator (AGS)', 'opensolarpi-settings-generator-ags'],
  ['Battery & CAN-BMS', 'opensolarpi-settings-battery-and-can-bms'],
  ['Load Shedding', 'opensolarpi-settings-load-shedding'],
  ['Alerts', 'opensolarpi-settings-alerts'],
  ['Homestead & Hardware', 'opensolarpi-settings-homestead-and-hardware'],
  ['MQTT', 'opensolarpi-settings-mqtt'],
  ['Plugins', 'opensolarpi-settings-plugins'],
  ['OTA & Appliance', 'opensolarpi-settings-ota-and-appliance'],
  ['Profiles', 'opensolarpi-settings-profiles'],
  ['Appearance', 'opensolarpi-settings-appearance'],
  ['Security & 2FA', 'opensolarpi-settings-security-and-2fa']
];

export type ViewKey = 'overview' | 'energy' | 'devices' | 'controls' | 'alerts' | 'settings';

export function stemForView(view: ViewKey): string {
  switch (view) {
    case 'overview': return 'opensolarpi-power-flow';
    case 'energy': return 'opensolarpi-energy';
    case 'devices': return 'opensolarpi-devices';
    case 'controls': return 'opensolarpi-controls';
    case 'alerts': return 'opensolarpi-alerts';
    case 'settings': return 'opensolarpi-settings';
  }
}

const rawLayouts = import.meta.glob('./layouts/*.lcars.json', { eager: true, query: '?raw', import: 'default' }) as Record<string, string>;

/** All embedded layouts, parsed + validated at load. Invalid files are logged, never silently accepted. */
export function loadAllLayouts(): Map<string, LayoutDoc> {
  const out = new Map<string, LayoutDoc>();
  for (const [path, text] of Object.entries(rawLayouts)) {
    const stem = path.split('/').pop()!.replace(/\.lcars\.json$/, '');
    try {
      out.set(stem, parseLayoutJson(text));
    } catch (e) {
      console.error(`layout ${stem}: ${(e as Error).message}`);
    }
  }
  return out;
}

// ---------------------------------------------------------------------------
// Power-flow helpers (powerFlow.ts)
// ---------------------------------------------------------------------------

export function formatPower(watts: number): string {
  if (Math.abs(watts) < 1000) return `${Math.round(watts)} W`;
  return `${(watts / 1000).toFixed(2)} kW`;
}

export function formatSecondary(value: number, unit?: string): string {
  const whole = Math.abs(value - Math.round(value)) < 1e-9;
  const num = whole ? Math.round(value).toString() : value.toFixed(1);
  return unit ? `${num} ${unit}` : num;
}

export function nodeKindColor(pal: ThemePalette, kind: string, alternate: boolean): string {
  const main: Record<string, string> = {
    solar: pal.primary, battery: pal.ice, inverter: pal.info,
    generator: pal.highlight, load: pal.secondary, grid: pal.muted
  };
  const alt: Record<string, string> = {
    solar: pal.highlight, battery: pal.info, inverter: pal.ice,
    generator: pal.primary, load: pal.accent, grid: pal.ice
  };
  return (alternate ? alt : main)[kind] ?? pal.primary;
}

/** The RX-12K nameplate spec lines (powerFlow.ts — the only model with specs). */
export function inverterSpecLines(model?: string, _sublabel?: string): string[] {
  if (model && model.includes('RX-12K')) {
    return ['OUT 11.4 kW · PV MAX 17.1 kW', 'BATT 228 A · 4 MPPT'];
  }
  return [];
}

const STATE_WORDS: Record<string, string> = {
  active: 'ACTIVE',
  idle: 'IDLE',
  standby: 'STANDBY',
  fault: 'FAULT',
};

/** Fit a "sublabel · STATE" line (powerFlow.ts fitStateLine): the state
 * word is never truncated; the sublabel gives way first. */
export function fitStateLine(sublabel: string | undefined, state: string | undefined, maxWidth: number, fontSize: number): string {
  const word = STATE_WORDS[(state ?? 'active').toLowerCase()] ?? (state ?? '').toUpperCase();
  if (!sublabel) return word;
  const full = `${sublabel} · ${word}`;
  if (full.length * fontSize * 0.62 <= maxWidth) return full;
  const budget = Math.max(0, Math.floor((maxWidth - (word.length + 3) * fontSize * 0.62) / (fontSize * 0.62)) - 1);
  return `${sublabel.slice(0, budget)}… · ${word}`;
}

/** Wrap spec lines onto as many lines as they need to fit `maxWidth`
 * at `fontSize` (mono estimate, 0.62 per char — the specs render in
 * the condensed Antonio, so the estimate is a safe upper bound):
 * split at " · " first, then by character if a single segment still
 * does not fit. Never truncates — the inverter box grows taller for
 * the extra lines instead. */
export function wrapSpecLines(lines: string[], maxWidth: number, fontSize: number): string[] {
  const charW = fontSize * 0.62;
  const fits = (s: string) => s.length * charW <= maxWidth;
  const out: string[] = [];
  for (const line of lines) {
    if (fits(line)) {
      out.push(line);
      continue;
    }
    let cur = '';
    for (const seg of line.split(' · ')) {
      const cand = cur === '' ? seg : `${cur} · ${seg}`;
      if (fits(cand)) {
        cur = cand;
        continue;
      }
      if (cur !== '') out.push(cur);
      let rest = seg;
      while (rest !== '' && !fits(rest)) {
        const n = Math.max(1, Math.floor(maxWidth / charW));
        out.push(rest.slice(0, n));
        rest = rest.slice(n);
      }
      cur = rest;
    }
    if (cur !== '') out.push(cur);
  }
  return out;
}

/** Node box height (powerFlow.ts / egui node_box_height): base + inverter icon/spec lines + solar string bars. */
export function nodeBoxHeight(
  valueSize: number,
  sublabelSize: number,
  kind: string,
  model?: string,
  sublabel?: string,
  stringBars = 0,
  specLines = 0
): number {
  const base = Math.round(24 + valueSize * 1.15 + sublabelSize * 2.8 + 16);
  let extra = 0;
  if (kind === 'inverter') {
    extra += 30 + 6;
    if (specLines > 0) extra += sublabelSize * 1.5 * specLines + 4;
  }
  if (kind === 'solar' && stringBars > 0) extra += stringBars * 13 + 6;
  return base + extra;
}

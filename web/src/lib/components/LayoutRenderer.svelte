<!--
  LayoutRenderer — renders one LCARdS Studio v2 layout document with
  live bindings to the daemon snapshot.
  Mirrors pi-native-egui/src/layout_render.rs: same geometry (1-based
  grid), same Studio token hexes (layout.ts), same live-data rules
  (stale > 5 s or unresolvable → `—`, never a frozen number).
  Buttons / toggles / sliders with a `configPath` / `action` are
  wired (Phase 4 #25): toggles flip the staged value, sliders stage
  a number on click/drag, SAVE flushes staged edits, GEN buttons
  fire the AGS command through the app's two-tap arm. A control
  with no wiring renders at its authored value and says so in its
  title — never silently presented as working. Nav button-groups
  navigate, settings section lists open subpages.
-->
<script lang="ts">
  import {
    type Binding,
    type LayoutDoc,
    type PowerFlowEdge,
    type PowerFlowNode,
    type Rect,
    type ResolvedBinding,
    type ThemePalette,
    type ViewKey,
    type Widget,
    formatDemoValue,
    formatNumber,
    formatPower,
    formatSecondary,
    fitStateLine,
    gridGeom,
    inverterSpecLines,
    liveValue,
    nodeBinding,
    nodeBoxHeight,
    nodeKindColor,
    resolveBinding,
    resolvePath,
    statusColor,
    themePalette,
    tokenColor,
    typeSizes,
    widgetRect,
    wrapSpecLines,
    SETTING_SECTIONS
  } from '../layout';
  import { coerceConfigNumber, resolveConfigValue } from '../layoutConfig';
  import type { AlertEventRecord, HistoryPoint, SiteSnapshot } from '../types';

  let {
    doc,
    snap = null,
    snapshotAt = null,
    history = [],
    alertMode = 'green',
    alertEvents = null,
    activeView = 'overview',
    appConfig = null,
    offgridConfig = null,
    pluginsConfig = null,
    pending = {},
    armedAction = null,
    notice = null,
    onNavigate,
    onSettingsSubpage,
    onSettingsMenu,
    onStage = () => {},
    onSave = () => {},
    onAgsCommand = () => {},
    onOtaRollback = () => {},
    onOpenChat = () => {}
  }: {
    doc: LayoutDoc;
    snap: SiteSnapshot | null;
    snapshotAt: number | null;
    history?: HistoryPoint[];
    alertMode?: 'green' | 'yellow' | 'red';
    alertEvents?: AlertEventRecord[] | null;
    activeView?: ViewKey;
    /** Config documents for control wiring (Phase 4 #25); null = not loaded yet. */
    appConfig?: Record<string, unknown> | null;
    offgridConfig?: Record<string, unknown> | null;
    pluginsConfig?: Record<string, unknown> | null;
    /** Staged (not yet saved) edits, keyed by `configPath`. */
    pending?: Record<string, unknown>;
    /** Action armed for its confirming second tap (`ags:start`, `ota:rollback`, …). */
    armedAction?: string | null;
    /** Transient notice to overlay at the bottom of the screen. */
    notice?: string | null;
    onNavigate: (view: ViewKey) => void;
    onSettingsSubpage: (stem: string) => void;
    onSettingsMenu: () => void;
    onStage?: (path: string, value: unknown) => void;
    onSave?: () => void;
    onAgsCommand?: (command: string) => void;
    onOtaRollback?: () => void;
    /** Chat lives in the hand-coded shell — the layout nav's CHAT item calls this. */
    onOpenChat?: () => void;
  } = $props();

  // --- Control wiring (Phase 4 #25) ---
  /** Value a wired control should display: staged edit, then live config, else undefined. */
  function configValue(w: Widget): unknown {
    if (!w.configPath) return undefined;
    return resolveConfigValue({ app: appConfig, offgrid: offgridConfig, plugins: pluginsConfig }, pending, w.configPath);
  }
  function controlBool(w: Widget): boolean | undefined {
    const v = configValue(w);
    return typeof v === 'boolean' ? v : undefined;
  }
  function controlNum(w: Widget): number | undefined {
    const v = configValue(w);
    return typeof v === 'number' ? v : undefined;
  }
  function fireAction(w: Widget): void {
    if (!w.action) return;
    if (w.action === 'save') onSave();
    else if (w.action === 'ota:rollback') onOtaRollback();
    else if (w.action.startsWith('ags:')) onAgsCommand(w.action.slice(4));
  }
  /** Slider drag state: widget id currently being dragged, if any. */
  let sliderDrag: string | null = $state(null);
  function sliderValueFromEvent(e: PointerEvent, w: Widget): number | null {
    if (!w.configPath) return null;
    const el = e.currentTarget as HTMLElement | null;
    if (!el) return null;
    const r = el.getBoundingClientRect();
    if (r.width <= 0) return null;
    const min = w.min ?? 0;
    const max = w.max ?? 100;
    const frac = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    const raw = min + frac * (max - min);
    return coerceConfigNumber(raw, configValue(w));
  }

  const pal: ThemePalette = $derived(themePalette(doc.config.themeId, doc.config.customTheme));
  const geom = $derived(gridGeom(doc));
  const designW = $derived(geom.designW);
  const designH = $derived(geom.designH);

  // Freshness + clock tick (1 s): a dead stream must flip live values
  // to `—` even though no new snapshot arrives.
  let now = $state(Date.now());
  $effect(() => {
    const t = setInterval(() => { now = Date.now(); }, 1000);
    return () => clearInterval(t);
  });
  // The daemon's explicit `stale` flag wins over the arrival clock: a
  // frame that only just arrived can still carry a dead poller's frozen
  // values (Phase 4 #24).
  const fresh = $derived(snap !== null && snap.stale !== true && snapshotAt !== null && now - snapshotAt <= 5000);
  const clock = $derived(new Date(now).toLocaleTimeString('en-GB', { hour12: false }));

  // Stage scaling: the 1024×600 design space scales to the wrapper width.
  let wrapEl: HTMLDivElement | null = $state(null);
  let scale = $state(1);
  $effect(() => {
    if (!wrapEl) return;
    const update = () => { scale = wrapEl!.clientWidth / designW; };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(wrapEl);
    return () => ro.disconnect();
  });

  function rectOf(w: Widget): Rect { return widgetRect(doc, w); }
  function sizes(w: Widget): [number, number, number] {
    return typeSizes(w.type, {
      value: w.fontSize, label: w.labelSize, sublabel: w.sublabelSize
    });
  }
  /** Live resolution for a binding, or null → render `—`. */
  function live(b: Binding | undefined) { return liveValue(snap, fresh, b); }
  /** Display text for a possibly-bound value: live text, else `—` for a
   * live binding that did not resolve, else the static value. */
  function displayFor(b: Binding | undefined, lv: ResolvedBinding | null, staticText: string): string {
    if (lv) return lv.text;
    if (b?.source === 'opensolarpi') return '—';
    return staticText;
  }
  function token(t: string | undefined): string { return tokenColor(pal, t as never); }
  /** RFC3339 "2026-12-06T08:15:00+00:00" → "12-06 08:15" for log rows. */
  function shortTime(ts: string): string {
    return ts.length >= 16 ? `${ts.slice(5, 10)} ${ts.slice(11, 16)}` : ts;
  }

  function viewForLabel(label: string | undefined): ViewKey | null {
    switch (label) {
      case 'POWER FLOW': return 'overview';
      case 'ENERGY': return 'energy';
      case 'DEVICES': return 'devices';
      case 'CONTROLS': return 'controls';
      case 'ALERTS': return 'alerts';
      case 'SETTINGS': return 'settings';
      default: return null;
    }
  }

  // ---- elbow path (port of egui elbow_points: two-arc polyline) ----
  function elbowPath(r: Rect, corner: string | undefined, barH: number, pillarW: number): string {
    const outer = Math.min(28, Math.min(r.w, r.h) / 2);
    const inner = Math.min(16, Math.max(4, barH * 0.45));
    const pts: [number, number][] = [];
    pts.push([r.w, 0], [outer, 0]);
    const arc = (cx: number, cy: number, rad: number, a0: number, a1: number) => {
      if (rad <= 0) return;
      const n = Math.max(4, Math.min(64, Math.ceil((rad * Math.abs(a1 - a0)) / 3)));
      for (let i = 0; i <= n; i++) {
        const a = a0 + ((a1 - a0) * i) / n;
        pts.push([cx + rad * Math.cos(a), cy + rad * Math.sin(a)]);
      }
    };
    arc(outer, outer, outer, -Math.PI / 2, -Math.PI);
    pts.push([0, r.h], [pillarW, r.h], [pillarW, barH + inner]);
    arc(pillarW + inner, barH + inner, inner, Math.PI, (3 * Math.PI) / 2);
    pts.push([r.w, barH]);
    const mx = corner === 'top-right' || corner === 'bottom-right';
    const my = corner === 'bottom-left' || corner === 'bottom-right';
    const mapped = pts.map(([x, y]) => [mx ? r.w - x : x, my ? r.h - y : y] as [number, number]);
    return 'M ' + mapped.map(([x, y]) => `${x.toFixed(1)} ${y.toFixed(1)}`).join(' L ') + ' Z';
  }

  // ---- power-flow helpers (powerFlow.ts) ----
  const IDLE_W = 50;
  const REF_W = 12000;
  function edgeWidth(watts: number, extra: number): number {
    return 3 + Math.max(0, extra) + 6 * Math.min(1, Math.sqrt(Math.max(0, watts) / REF_W));
  }
  function edgeDuration(watts: number): number | null {
    if (watts < IDLE_W) return null;
    return 1.5 - 0.9 * Math.min(1, Math.sqrt(watts / REF_W));
  }
  function dashPattern(width: number): [number, number, number] {
    const w = Math.max(0, Math.round(width));
    return w < 6 ? [6, 6, 12] : [w, 2 * w, 3 * w];
  }
  function routePoints(a: Rect, b: Rect): [number, number][] {
    const dx = (b.x + b.w / 2) - (a.x + a.w / 2);
    const dy = (b.y + b.h / 2) - (a.y + a.h / 2);
    const horiz = Math.abs(dx) >= Math.abs(dy);
    let start: [number, number], end: [number, number];
    if (horiz) {
      if (dx >= 0) { start = [a.x + a.w, a.y + a.h / 2]; end = [b.x, b.y + b.h / 2]; }
      else { start = [a.x, a.y + a.h / 2]; end = [b.x + b.w, b.y + b.h / 2]; }
    } else if (dy >= 0) {
      start = [a.x + a.w / 2, a.y + a.h]; end = [b.x + b.w / 2, b.y];
    } else {
      start = [a.x + a.w / 2, a.y]; end = [b.x + b.w / 2, b.y + b.h];
    }
    const pts: [number, number][] = [start];
    if (horiz) {
      if (Math.abs(start[1] - end[1]) > 1) {
        const midX = (start[0] + end[0]) / 2;
        pts.push([midX, start[1]], [midX, end[1]]);
      }
    } else if (Math.abs(start[0] - end[0]) > 1) {
      const midY = (start[1] + end[1]) / 2;
      pts.push([start[0], midY], [end[0], midY]);
    }
    pts.push(end);
    return pts;
  }
  function polyline(pts: [number, number][]): string {
    return pts.map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`).join(' ');
  }

  /** Placed power-flow nodes: rect + live value, per powerFlow.ts.
   * Live bindings replace values; a percent-bound battery node
   * resolves into its SoC secondary; unavailable → `—` and 0 W into
   * the flow math so edges dim instead of freezing. */
  interface PlacedNode {
    node: PowerFlowNode; rect: Rect; watts: number; idle: boolean;
    color: string; alt: string; secondary: string; unavailable: boolean; fault: boolean;
    specs: string[];
  }
  function solarStrings(w: Widget): { index: number; value: number | null }[] {
    const enabled = w.stringGraphs ?? true;
    if (!enabled) return [];
    const hidden = new Set<number>(w.hiddenStrings ?? []);
    const mppts = resolvePath(snap, 'inverters[0].mppts');
    const count = Array.isArray(mppts) && mppts.length > 0 ? mppts.length : 4;
    const out: { index: number; value: number | null }[] = [];
    for (let i = 0; i < count; i++) {
      if (hidden.has(i)) continue; // hidden strings leave no gap row (Studio)
      let v: number | null = null;
      if (fresh) {
        const raw = resolvePath(snap, `inverters[0].mppts[${i}].power_w`);
        v = typeof raw === 'number' ? raw : null;
      }
      out.push({ index: i, value: v });
    }
    return out;
  }
  function placeNodes(w: Widget, r: Rect): PlacedNode[] {
    const nodes = w.nodes ?? [];
    const [valueSize, , sublabelSize] = sizes(w);
    const boxW = Math.max(140, Math.min(230, Math.round(r.w * 0.27)));
    const strings = solarStrings(w);
    // Box height counts every visible string row (Studio: the box is
    // sized for all visible strings; stale ones render `—` inside it).
    // Breathing room between stacked nodes (grid gap, 6 px): the
    // solar box is tall (string bars) and its anchor y=0.22 clamps
    // it to the top of the diagram, leaving ~3 px to the generator
    // below. Same pass as the egui renderer.
    const placed = nodes.map((node) => {
      const b = nodeBinding(node.binding);
      const lv = b && b.source === 'opensolarpi' ? liveValue(snap, fresh, b) : null;
      let watts = node.value ?? 0;
      let secondary = node.secondaryValue !== undefined
        ? formatSecondary(node.secondaryValue, node.secondaryUnit)
        : '';
      let unavailable = false;
      let fault = false;
      if (lv) {
        if (lv.status === 'alert') fault = true;
        const isPercent = b?.format === 'percent';
        if (node.kind === 'battery' && isPercent) {
          if (lv.displayNumeric !== null) secondary = formatSecondary(lv.displayNumeric, '%');
        } else if (lv.rawNumeric !== null) {
          watts = lv.rawNumeric;
        }
      } else if (b?.source === 'opensolarpi') {
        watts = 0;
        unavailable = true;
      }
      const stringBars = node.kind === 'solar' ? strings.length : 0;
      // Inverter spec lines wrap to fit the box width and the box
      // grows taller for them; the wrapped lines are stored so the
      // template renders exactly the lines the height counted.
      const specs = node.kind === 'inverter'
        ? wrapSpecLines(inverterSpecLines(node.model, node.sublabel), boxW - 16, sublabelSize)
        : [];
      const boxH = nodeBoxHeight(valueSize, sublabelSize, node.kind, node.model, node.sublabel, stringBars, specs.length);
      // Widget-relative: the node divs live inside the widget's own
      // container, so the widget origin must NOT be added again.
      const cx = Math.min(Math.max(node.x * r.w, boxW / 2 + 2), r.w - boxW / 2 - 2);
      const cy = Math.min(Math.max(node.y * r.h, boxH / 2 + 2), r.h - boxH / 2 - 2);
      const color = node.color ? token(node.color) : nodeKindColor(pal, node.kind, false);
      const alt = nodeKindColor(pal, node.kind, true);
      return {
        node, rect: { x: cx - boxW / 2, y: cy - boxH / 2, w: boxW, h: boxH },
        watts, idle: watts < IDLE_W, color, alt, secondary, unavailable, fault, specs
      };
    });
    enforceVerticalGaps(placed, { x: 0, y: 0, w: r.w, h: r.h });
    return placed;
  }
  /** Keep one grid gap (6 px) between x-overlapping stacked nodes.
   *  Every pair, not just adjacent ones in y order: a box stacked
   *  under another in the same column is not necessarily adjacent
   *  in that order — a box from another column can sit between
   *  them in y (solar/generator on Power Flow, with the inverter
   *  between them). An adjacent-only pass silently did nothing
   *  there. Repeat until stable; n is tiny. */
  function enforceVerticalGaps(placed: PlacedNode[], bounds: Rect) {
    const minGap = 6;
    const order = placed
      .map((_, i) => i)
      .sort((a, b) => placed[a].rect.y + placed[a].rect.h / 2 - (placed[b].rect.y + placed[b].rect.h / 2));
    for (let pass = 0; pass < placed.length; pass++) {
      let moved = false;
      for (let ii = 0; ii < order.length; ii++) {
        for (let jj = ii + 1; jj < order.length; jj++) {
          const a = placed[order[ii]];
          const b = placed[order[jj]];
          if (a.rect.x + a.rect.w <= b.rect.x || b.rect.x + b.rect.w <= a.rect.x) continue;
          const g = b.rect.y - (a.rect.y + a.rect.h);
          if (g >= minGap) continue;
          let need = minGap - g;
          const downRoom = Math.max(0, bounds.y + bounds.h - 2 - (b.rect.y + b.rect.h));
          const down = Math.min(need, downRoom);
          if (down > 0) { b.rect.y += down; moved = true; }
          need -= down;
          if (need > 0) {
            const upRoom = Math.max(0, a.rect.y - bounds.y - 2);
            const up = Math.min(need, upRoom);
            if (up > 0) { a.rect.y -= up; moved = true; }
          }
        }
      }
      if (!moved) break;
    }
  }
  function nodeValueText(p: PlacedNode): string {
    if (p.unavailable) return '—';
    return formatPower(p.watts);
  }

  // ---- line-chart series values: real history when the binding maps, else demo ----
  function seriesValues(w: Widget, seriesId: string, binding: Binding | undefined, demo: number[] | undefined): number[] {
    if (!binding || binding.source !== 'opensolarpi') return demo ?? [];
    const path = binding.path;
    const pick = (h: HistoryPoint): number | undefined => {
      switch (path) {
        case 'totals.pv_power_w': return h.pv_w;
        case 'totals.load_power_w': return h.load_w;
        case 'totals.battery_soc_pct': return h.soc_pct;
        case 'totals.battery_power_w': return h.battery_w;
        case 'totals.grid_power_w': return h.grid_w;
        default: return undefined;
      }
    };
    const vals = history.map(pick).filter((v): v is number => v !== undefined);
    return vals.length > 0 ? vals : (demo ?? []);
  }

  // ---- alert band ----
  function bandColors(condition: string): [string, string] {
    switch (condition) {
      case 'red': return ['#ffb399', '#cc0000'];
      case 'yellow': return ['#f5f5dc', '#ffcc00'];
      case 'blue': return ['#93e1ff', '#0000ff'];
      case 'green': return ['#b8e0c1', '#33cc99'];
      case 'gray': return ['#dfe1e8', '#6d748c'];
      case 'black': return ['#737373', '#000000'];
      default: return ['#ffb399', '#cc0000'];
    }
  }
  function alertCondition(w: Widget): string {
    if (alertMode === 'red') return 'red';
    if (alertMode === 'yellow') return 'yellow';
    return (w as unknown as Record<string, string>).alertCondition ?? 'green';
  }
</script>

{#snippet elbowWidget(w: Widget)}
  {@const r = rectOf(w)}
  {@const barH = Math.min(Math.max(w.elbowBarSize ?? 28, 16), 64)}
  {@const pillarW = Math.min(Math.max(w.elbowPillarSize ?? 88, 64), 220)}
  {@const [valueSize, labelSize] = sizes(w)}
  {@const isLeft = !w.corner || w.corner === 'top-left' || w.corner === 'bottom-left'}
  {@const isTop = !w.corner || w.corner === 'top-left' || w.corner === 'top-right'}
  {@const labelLen = Math.max((w.label ?? '').length, (w.code ?? '').length)}
  {@const fitSize = Math.min(labelSize, (pillarW - 16) / Math.max(1, labelLen * 0.62))}
  <svg class="widget-svg" viewBox="0 0 {r.w} {r.h}" width={r.w} height={r.h}>
    <path d={elbowPath(r, w.corner, barH, pillarW)} fill={pal.primary} />
  </svg>
  {#if w.label}
    <div
      class="elbow-label"
      style="left:{isLeft ? 0 : r.w - pillarW}px; width:{pillarW}px; bottom:{isTop ? 6 : barH + 6}px; font-size:{fitSize}px; color:{pal.textOnBlock}; text-align:{isLeft ? 'right' : 'left'}; padding-{isLeft ? 'right' : 'left'}:8px;"
    >
      {#if w.code}<div style="opacity:0.75; font-size:{Math.round(fitSize * 0.8)}px;">{w.code}</div>{/if}
      {w.label}
    </div>
  {/if}
{/snippet}

{#snippet barWidget(w: Widget)}
  {@const r = rectOf(w)}
  {@const [, labelSize0] = sizes(w)}
  {@const capW = Math.min(40, r.w * 0.25)}
  {@const capColor = w.secondaryColor ? token(w.secondaryColor) : pal.accent}
  {@const alignLeft = w.align === 'left'}
  <!-- A bound bar appends its live reading as plain text after the
       label (Settings footer: "… 51.2 kWh · CPU 52.0 °C") — mirrors
       the egui renderer; the standalone CPU TEMP readout is gone. -->
  {@const lv = w.binding ? live(w.binding) : null}
  {@const barLabel = (w.label ?? '') + (w.binding ? ` · CPU ${displayFor(w.binding, lv, '—')}` : '')}
  {@const availW = Math.max(40, r.w - capW - 48)}
  {@const labelSize = Math.max(10, Math.min(labelSize0, availW / Math.max(1, barLabel.length * 0.62)))}
  {@const labelW = Math.min(barLabel.length * labelSize * 0.62 + 16, availW)}
  {@const capRadius = w.capStyle === 'square' ? '0' : `0 ${r.h / 2}px ${r.h / 2}px 0`}
  {@const barColor = token(w.color ?? 'primary')}
  <div class="bar-widget" style="height:100%;">
    {#if alignLeft}
      <div class="bar-label-zone" style="width:{labelW}px; color:{barColor}; font-size:{labelSize}px;">{barLabel}</div>
      <div class="bar-fill" style="background:{barColor};"></div>
    {:else}
      <div class="bar-fill" style="background:{barColor};"></div>
      <div class="bar-label-zone" style="width:{labelW}px; color:{barColor}; font-size:{labelSize}px;">{barLabel}</div>
    {/if}
    <div class="bar-cap" style="width:{capW}px; background:{capColor}; border-radius:{capRadius};"></div>
  </div>
{/snippet}

{#snippet textBarWidget(w: Widget)}
  {@const r = rectOf(w)}
  {@const [, labelSize0] = sizes(w)}
  {@const capColor = w.secondaryColor ? token(w.secondaryColor) : pal.accent}
  {@const zoneSize = w.fontSizePercent !== undefined
    ? Math.max(8, (34 * (Math.min(100, Math.max(1, w.fontSizePercent)) / 100)) / 0.86)
    : labelSize0}
  {@const labelSize = Math.min(labelSize0, zoneSize)}
  {@const labelW = Math.min((w.label ?? '').length * labelSize * 0.62 + 16, r.w - 2 * 36 - 16)}
  {@const labelX = w.align === 'right' ? r.w - 36 - labelW : w.align === 'center' ? r.w / 2 - labelW / 2 : 36}
  <div class="textbar-widget">
    <div class="textbar-bar" style="height:34px;">
      <span class="textbar-cap-left" style="background:{capColor};"></span>
      <span class="textbar-fill" style="background:{pal.primary};"></span>
      <span class="textbar-cap-right" style="background:{capColor};"></span>
      <span
        class="textbar-label-zone"
        style="left:{labelX}px; width:{labelW}px; background:{pal.background}; color:{pal.primary}; font-size:{labelSize}px;"
      >{w.label ?? ''}</span>
    </div>
  </div>
{/snippet}

{#snippet buttonGroupWidget(w: Widget)}
  {@const r = rectOf(w)}
  {@const [, labelSize] = sizes(w)}
  <div class="btn-group" style="gap:6px;">
    {#each w.items ?? [] as item}
      {@const view = viewForLabel(item.label)}
      {@const active = view !== null && view === activeView}
      <button
        class="btn-group-item"
        class:active
        style="font-size:{labelSize}px; background:{active ? '#ffffff' : pal.primary}; color:{active ? '#000000' : pal.textOnBlock}; border-radius:{w.capStyle === 'pill' ? '999px' : '0'};"
        onclick={() => { if (item.label === 'CHAT') onOpenChat(); else if (view) onNavigate(view); }}
      >
        {item.label}
        {#if item.code}<span class="btn-code">{item.code}</span>{/if}
      </button>
    {/each}
  </div>
{/snippet}

{#snippet statusStripWidget(w: Widget)}
  {@const [, , subSize] = sizes(w)}
  {@const items = w.stripItems ?? []}
  <div class="status-strip" style="border:2px solid {pal.primary}; border-radius:10px;">
    {#each items as item, i}
      {@const lv = item.binding ? live(item.binding) : null}
      {@const value = displayFor(item.binding, lv, item.value ?? '—')}
      {@const color = lv ? statusColor(pal, token(item.color), lv.status) : token(item.color)}
      <div class="strip-cell" style={i > 0 ? 'border-left:1px solid ' + pal.primary : ''}>
        <span class="strip-dot" style="background:{color};"></span>
        <span class="strip-label" style="font-size:{subSize}px; color:#e5e5e5;">{item.label}</span>
        <span class="strip-value" style="font-size:{subSize}px; color:{color};">{value}</span>
      </div>
    {/each}
    {#if w.showClock}
      <div class="strip-cell" style="border-left:1px solid {pal.primary};">
        <span class="strip-value mono" style="font-size:{subSize}px; color:{pal.textOnDark};">{clock}</span>
      </div>
    {/if}
  </div>
{/snippet}

{#snippet statusListWidget(w: Widget)}
  {@const r = rectOf(w)}
  {@const [valueSize, labelSize, subSize] = sizes(w)}
  {@const items = w.statusItems ?? []}
  {@const isSections = w.label === 'SETTINGS SECTIONS'}
  {@const isThemes = w.label === 'DISPLAY THEMES'}
  {@const headerH = Math.max(18, labelSize * 1.6 + 4)}
  {@const bodyH = Math.max(0, r.h - headerH - 12)}
  {@const rowH = w.alertLog ? 28 : items.length > 0 ? bodyH / items.length : 0}
  {@const rowLabelSize = Math.min(labelSize, rowH * 0.85)}
  {@const rowValueSize = Math.min(valueSize, rowH * 0.85)}
  <div class="panel" style="border-color:{pal.primary};">
    {#if w.label}
      <div class="panel-header" style="background:{pal.primary}; color:{pal.textOnBlock}; font-size:{labelSize}px;">{w.label}</div>
    {/if}
    <div class="status-list-body" style="padding:6px 10px;">
      {#if w.alertLog}
        <!-- Alert log: real history from GET /api/v1/alerts/events
             (newest first). No entries are ever invented: null means
             no daemon data, an empty list means none recorded. -->
        {#if alertEvents === null}
          <div class="status-row" style="justify-content:center; height:28px;"><span class="status-row-label" style="color:#e5e5e5; font-size:{rowLabelSize}px;">HISTORY UNAVAILABLE</span></div>
        {:else if alertEvents.length === 0}
          <div class="status-row" style="justify-content:center; height:28px;"><span class="status-row-label" style="color:#e5e5e5; font-size:{rowLabelSize}px;">NO ALERTS RECORDED</span></div>
        {:else}
          {#each alertEvents.slice(0, Math.max(1, Math.floor(bodyH / 28))) as ev}
            {@const sevColor = ev.resolved ? token('muted') : ['critical', 'error', 'alert', 'fault'].includes(ev.severity) ? pal.alert : ['warning', 'warn', 'caution'].includes(ev.severity) ? pal.highlight : token(w.color)}
            <div class="status-row" style="font-size:{rowValueSize}px; height:28px;">
              <span class="status-dot" style="background:{sevColor};"></span>
              <span class="status-row-label" style="color:#e5e5e5; font-size:{rowLabelSize}px;">{ev.title}</span>
              <span class="status-row-value mono" style="color:{sevColor}; font-size:{rowValueSize}px;">{shortTime(ev.timestamp)}</span>
            </div>
          {/each}
        {/if}
      {:else}
      {#each items as item}
        {@const lv = item.binding ? live(item.binding) : null}
        {@const value = displayFor(item.binding, lv, item.value ?? '')}
        {@const color = lv ? statusColor(pal, token(item.color), lv.status) : token(item.color)}
        {@const section = isSections ? SETTING_SECTIONS.find(([name]) => name.toUpperCase() === (item.label ?? '').toUpperCase()) : undefined}
        <!-- In the sections and themes lists the trailing "›" is a
             navigation arrow, not part of the state word: pin it to
             the list's right edge so every row's arrow lines up.
             The state word ("OPEN", "CURRENT") stays after its label. -->
        {@const showArrow = (isSections || isThemes) && value.trimEnd().endsWith('›')}
        {@const stateValue = showArrow ? value.trimEnd().slice(0, -1).trimEnd() : value}
        <button
          class="status-row"
          class:clickable={isSections && section !== undefined}
          onclick={() => { if (section) onSettingsSubpage(section[1]); }}
          style="font-size:{rowValueSize}px;"
        >
          <span class="status-dot" style="background:{color};"></span>
          <span class="status-row-label" style="color:#e5e5e5; font-size:{rowLabelSize}px;">{item.label}</span>
          <span class="status-row-value" style="color:{color}; font-size:{rowValueSize}px;">{stateValue}</span>
          {#if showArrow}<span class="status-row-arrow" style="color:{color}; font-size:{rowValueSize}px;">›</span>{/if}
        </button>
      {/each}
      {/if}
    </div>
  </div>
{/snippet}

{#snippet readoutWidget(w: Widget, hero = false)}
  {@const [valueSize, labelSize, subSize] = sizes(w)}
  {@const lv = live(w.binding)}
  {@const valueText = lv ? lv.text : (w.binding ? '—' : (w.value !== undefined ? formatDemoValue(w.value, w.binding, w.unit) : (w.label ?? '')))}
  {@const color = lv ? statusColor(pal, token(w.color), lv.status) : token(w.color)}
  <div class="panel readout" style="border-color:{pal.primary};">
    {#if w.label}
      <div class="panel-header" style="background:{pal.primary}; color:{pal.textOnBlock}; font-size:{labelSize}px;">{w.label}</div>
    {/if}
    <div class="readout-body">
      <div class="readout-value" style="font-size:{hero ? valueSize : valueSize}px; color:{color};">{valueText}</div>
      {#if w.sublabel}<div class="readout-sub" style="font-size:{subSize}px;">{w.sublabel}</div>{/if}
    </div>
  </div>
{/snippet}

{#snippet barGraphWidget(w: Widget)}
  {@const [valueSize, labelSize, subSize] = sizes(w)}
  {@const bars = w.bars ?? []}
  <div class="panel" style="border-color:{pal.primary};">
    {#if w.label}
      <div class="panel-header" style="background:{pal.primary}; color:{pal.textOnBlock}; font-size:{labelSize}px;">
        <span style="white-space:nowrap; overflow:hidden; text-overflow:ellipsis;">{w.label}</span>
        <span class="mono" style="font-size:{subSize}px;">{bars.length} CH</span>
      </div>
    {/if}
    <div class="bargraph-cols">
      {#each bars as bar}
        {@const clamped = Math.max(5, Math.min(100, bar.value ?? 0))}
        <div class="bargraph-col">
          <span class="mono" style="font-size:{subSize}px; color:#a3a3a3;">{Math.round(clamped)}</span>
          <div class="bargraph-col-track"><span class="bargraph-col-fill" style="height:{clamped}%; background:{token(bar.color)};"></span></div>
          <span style="font-size:{valueSize}px; font-weight:700; color:{token(bar.color)}; white-space:nowrap; overflow:hidden; text-overflow:ellipsis; max-width:100%;">{bar.label}</span>
        </div>
      {/each}
    </div>
  </div>
{/snippet}

{#snippet buttonWidget(w: Widget)}
  {@const [, labelSize, subSize] = sizes(w)}
  {@const armed = w.action !== undefined && w.action === armedAction}
  <button
    class="lcars-button"
    class:wired={!!w.action}
    style="background:{w.active ? pal.secondary : token(w.color ?? 'primary')}; color:{pal.textOnBlock}; font-size:{labelSize}px; border-radius:{w.capStyle === 'pill' ? '999px' : '6px'};"
    title={w.action ? `Action: ${w.action}` : 'Not wired to a setting yet — static'}
    onclick={() => fireAction(w)}
  >
    <span class="btn-code" style="font-size:{subSize}px;">{w.code ?? ''}</span>
    <span>{armed ? `CONFIRM ${w.label ?? ''}?` : (w.label ?? '')}</span>
  </button>
{/snippet}

{#snippet toggleWidget(w: Widget)}
  {@const [, labelSize, subSize] = sizes(w)}
  {@const on = controlBool(w) ?? w.active ?? false}
  {@const wired = !!w.configPath}
  <div
    class="toggle-widget"
    class:wired
    role={wired ? 'switch' : undefined}
    aria-checked={wired ? on : undefined}
    tabindex={wired ? 0 : undefined}
    title={wired ? `Writes ${w.configPath} on SAVE` : 'Not wired to a setting yet — static'}
    style="border:2px solid {on ? pal.secondary : pal.primary}; border-radius:10px;"
    onclick={() => { if (wired && w.configPath) onStage(w.configPath, !on); }}
    onkeydown={(e) => { if (wired && w.configPath && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); onStage(w.configPath, !on); } }}
  >
    <span class="toggle-label" style="font-size:{labelSize}px;">{w.label ?? ''}</span>
    <span class="toggle-pill" style="background:{on ? pal.secondary : pal.muted}; color:{pal.textOnBlock}; font-size:{subSize}px;">{on ? (w.onLabel ?? 'ONLINE') : (w.offLabel ?? 'STANDBY')}</span>
  </div>
{/snippet}

{#snippet sliderWidget(w: Widget)}
  {@const [, labelSize, subSize] = sizes(w)}
  {@const min = w.min ?? 0}
  {@const max = w.max ?? 100}
  {@const value = controlNum(w) ?? w.value ?? min}
  {@const frac = max > min ? (value - min) / (max - min) : 0}
  {@const filled = Math.round(frac * 20)}
  {@const wired = !!w.configPath}
  <div
    class="slider-widget"
    class:wired
    role={wired ? 'slider' : undefined}
    aria-valuemin={wired ? min : undefined}
    aria-valuemax={wired ? max : undefined}
    aria-valuenow={wired ? Math.round(value * 10) / 10 : undefined}
    title={wired ? `Writes ${w.configPath} on SAVE — click or drag to set` : 'Not wired to a setting yet — static'}
    onpointerdown={(e) => {
      if (!wired) return;
      sliderDrag = w.id;
      (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
      const v = sliderValueFromEvent(e, w);
      if (v !== null && w.configPath) onStage(w.configPath, v);
    }}
    onpointermove={(e) => {
      if (!wired || sliderDrag !== w.id) return;
      const v = sliderValueFromEvent(e, w);
      if (v !== null && w.configPath) onStage(w.configPath, v);
    }}
    onpointerup={() => { if (sliderDrag === w.id) sliderDrag = null; }}
    onpointercancel={() => { if (sliderDrag === w.id) sliderDrag = null; }}
  >
    <div class="slider-label" style="font-size:{labelSize}px;">{w.label ?? ''}</div>
    <div class="slider-segments">
      {#each Array.from({ length: 20 }, (_, i) => i) as i}
        <span class="slider-seg" style="background:{i < filled ? (i < 4 ? pal.secondary : pal.primary) : '#1a1c22'};"></span>
      {/each}
    </div>
    <div class="slider-value" style="font-size:{subSize}px; color:{pal.textOnDark};">{formatNumber(value, 0)}{w.unit ? ` ${w.unit}` : ''}</div>
  </div>
{/snippet}

{#snippet gaugeWidget(w: Widget)}
  {@const [valueSize, labelSize, subSize] = sizes(w)}
  {@const lv = live(w.binding)}
  {@const num = lv?.displayNumeric ?? (w.binding?.source === 'opensolarpi' ? 0 : (w.value ?? 0))}
  {@const min = w.min ?? 0}
  {@const max = w.max ?? 100}
  {@const frac = max > min ? Math.min(1, Math.max(0, (num - min) / (max - min))) : 0}
  {@const color = lv ? statusColor(pal, token(w.color), lv.status) : token(w.color)}
  {@const cx = 55}
  {@const cy = 54}
  {@const r = 42}
  {@const startAngle = 140}
  {@const span = 259.2}
  {@const polar = (a: number): [number, number] => [cx + r * Math.cos((a * Math.PI) / 180), cy + r * Math.sin((a * Math.PI) / 180)]}
  {@const [tx0, ty0] = polar(startAngle)}
  {@const [tx1, ty1] = polar(startAngle + span)}
  {@const [vx0, vy0] = polar(startAngle)}
  {@const [vx1, vy1] = polar(startAngle + span * frac)}
  <div class="panel" style="border-color:{pal.primary};">
    {#if w.label}
      <div class="panel-header" style="background:{pal.primary}; color:{pal.textOnBlock}; font-size:{labelSize}px;">{w.label}</div>
    {/if}
    <svg viewBox="0 0 110 100" class="gauge-svg">
      <path d="M {tx0.toFixed(1)} {ty0.toFixed(1)} A {r} {r} 0 1 1 {tx1.toFixed(1)} {ty1.toFixed(1)}" fill="none" stroke="#1a1d24" stroke-width="10" stroke-linecap="round" />
      {#if frac > 0}
        <path d="M {vx0.toFixed(1)} {vy0.toFixed(1)} A {r} {r} 0 {span * frac > 180 ? 1 : 0} 1 {vx1.toFixed(1)} {vy1.toFixed(1)}" fill="none" stroke={color} stroke-width="10" stroke-linecap="round" />
      {/if}
      <text x="55" y="52" text-anchor="middle" font-size={valueSize} font-weight="700" fill={color}>{displayFor(w.binding, lv, w.value !== undefined ? formatDemoValue(w.value, w.binding, w.unit) : '—')}</text>
      <text x="55" y="88" text-anchor="middle" font-size={subSize} fill="#a3a3a3">{formatNumber(min, 0)} – {formatNumber(max, 0)}{w.unit ? ` ${w.unit}` : ''}</text>
    </svg>
  </div>
{/snippet}

{#snippet lineChartWidget(w: Widget)}
  {@const [valueSize, labelSize, subSize] = sizes(w)}
  {@const series = w.chartSeries ?? []}
  {@const W = rectOf(w).w}
  {@const H = rectOf(w).h}
  {@const headerH = labelSize * 1.6 + 10}
  {@const plotW = W - 16}
  {@const plotY = headerH + 28}
  {@const plotH = H - plotY - 30}
  {@const plotX = 8}
  {@const allVals = series.flatMap((sr) => seriesValues(w, sr.id, sr.binding, sr.values))}
  {@const vMin = allVals.length ? Math.min(...allVals) : 0}
  {@const vMax = allVals.length ? Math.max(...allVals) : 1}
  {@const vSpan = vMax - vMin || 1}
  <div class="panel" style="border-color:{pal.primary};">
    {#if w.label}
      <div class="panel-header" style="background:{pal.primary}; color:{pal.textOnBlock}; font-size:{labelSize}px;">{w.label}</div>
    {/if}
    <div class="chart-legend" style="font-size:{subSize}px;">
      {#each series as sr}
        {@const lv = sr.binding ? live(sr.binding) : null}
        {@const vals = seriesValues(w, sr.id, sr.binding, sr.values)}
        {@const last = vals.length ? vals[vals.length - 1] : undefined}
        {@const legendText = displayFor(sr.binding, lv, last !== undefined ? formatDemoValue(last, sr.binding) : '—')}
        <span class="chart-legend-item">
          <span class="chart-dot" style="background:{token(sr.color)};"></span>
          {sr.label} <b style="color:{token(sr.color)};">{legendText}</b>
        </span>
      {/each}
    </div>
    <svg viewBox="0 0 {W} {H}" class="chart-svg" width={W} height={H}>
      {#each series as sr}
        {@const vals = seriesValues(w, sr.id, sr.binding, sr.values)}
        {@const pts = vals.map((v, i) => [plotX + (vals.length > 1 ? (i / (vals.length - 1)) * plotW : plotW / 2), plotY + plotH - ((v - vMin) / vSpan) * plotH] as [number, number])}
        {@const line = pts.map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`).join(' ')}
        {#if pts.length > 1}
          <polygon points="{line} {plotX + plotW},{plotY + plotH} {plotX},{plotY + plotH}" fill={token(sr.color)} opacity="0.12" />
          <polyline points={line} fill="none" stroke={token(sr.color)} stroke-width="1.5" />
        {/if}
      {/each}
      <text x={plotX} y={plotY + plotH + 14} font-size={subSize} fill="#a3a3a3">{formatNumber(vMin, 0)}</text>
      <text x={plotX + plotW} y={plotY + 2} text-anchor="end" font-size={subSize} fill="#a3a3a3">{formatNumber(vMax, 0)}</text>
    </svg>
  </div>
{/snippet}

{#snippet alertSymbolWidget(w: Widget)}
  {@const condition = alertCondition(w)}
  {@const [lead, trail] = bandColors(condition)}
  {@const speed = w.alertBandSpeed ?? 1}
  <div
    class="alert-band"
    style="--lead:{lead}; --trail:{trail}; animation-duration:{2000 / speed}ms;"
  >
    <span class="alert-emblem">!</span>
    <span class="alert-text">ALERT</span>
    <span class="alert-sub">CONDITION: {condition.toUpperCase()}</span>
  </div>
{/snippet}

{#snippet powerFlowWidget(w: Widget)}
  {@const r = rectOf(w)}
  {@const placed = placeNodes(w, r)}
  {@const strings = solarStrings(w)}
  {@const [valueSize, labelSize, subSize] = sizes(w)}
  <div class="powerflow">
    <svg class="powerflow-edges" width={r.w} height={r.h} viewBox="0 0 {r.w} {r.h}">
      {#each w.edges ?? [] as edge}
        {@const a = placed.find((p) => p.node.id === edge.from)}
        {@const b = placed.find((p) => p.node.id === edge.to)}
        {#if a && b}
          {@const pts = routePoints(a.rect, b.rect)}
          {@const width = edgeWidth(a.watts, w.flowWidthExtra ?? 0)}
          {@const dur = edgeDuration(a.watts)}
          {@const [dash, gap, period] = dashPattern(width)}
          {@const animated = (w.animated ?? true) && dur !== null}
          {@const opacity = a.idle ? 0.35 : 1}
          <polyline points={polyline(pts)} fill="none" stroke={a.color} stroke-width={width} stroke-linecap="round" opacity={opacity} />
          {#if animated}
            <polyline
              points={polyline(pts)} fill="none" stroke={a.alt} stroke-width={width} stroke-linecap="round"
              stroke-dasharray="{dash} {gap}" opacity={opacity}
              style="--dash-period:{period}px; animation: flow-dash {dur}s linear infinite;"
            />
          {/if}
          {@const end = pts[pts.length - 1]}
          {@const prev = pts[pts.length - 2]}
          {@const dx = end[0] - prev[0]}
          {@const dy = end[1] - prev[1]}
          {@const len = Math.hypot(dx, dy) || 1}
          {@const ux = dx / len}
          {@const uy = dy / len}
          {@const size = Math.round(14 + 3 * Math.max(0, width - 9))}
          {@const bx = end[0] - ux * size}
          {@const by = end[1] - uy * size}
          {@const px = -uy * size * 0.5}
          {@const py = ux * size * 0.5}
          <polygon points="{end[0]},{end[1]} {bx + px},{by + py} {bx - px},{by - py}" fill={a.color} opacity={opacity} />
        {/if}
      {/each}
    </svg>
    {#each placed as p}
      {@const specLines = p.specs}
      <div
        class="power-node"
        style="left:{p.rect.x}px; top:{p.rect.y}px; width:{p.rect.w}px; height:{p.rect.h}px; border-color:{p.fault ? pal.alert : p.color};"
      >
        <div class="power-node-head">
          <span style="color:{p.fault ? pal.alert : p.color}; font-size:{labelSize}px;">{p.node.label}</span>
        </div>
        <div class="power-node-value" style="color:{p.fault ? pal.alert : p.color}; font-size:{valueSize}px;">{nodeValueText(p)}</div>
        {#if p.secondary}<div class="power-node-secondary" style="font-size:{subSize}px; color:{p.color};">{p.secondary}</div>{/if}
        {#if specLines.length > 0}
          <div class="power-node-specs" style="font-size:{subSize}px;">
            {#each specLines as line}<div class="power-node-spec">{line}</div>{/each}
          </div>
        {/if}
        {#if p.node.kind === 'solar'}
          {@const stringMax = Math.max(0, ...strings.map((s) => s.value ?? 0))}
          <div class="power-node-strings">
            {#each strings as s}
              <div class="string-row">
                <span class="string-label">S{s.index + 1}</span>
                <span class="string-track"><span class="string-fill" style="width:{s.value !== null && stringMax > 0 ? Math.min(100, (s.value / stringMax) * 100) : 0}%; background:{p.color};"></span></span>
                <span class="string-value">{s.value !== null ? formatPower(s.value) : '—'}</span>
              </div>
            {/each}
          </div>
        {/if}
        <div class="power-node-state" style="font-size:{Math.max(9, subSize - 2)}px; color:{p.fault ? pal.alert : pal.textOnDark};">{fitStateLine(p.node.sublabel, p.fault ? 'fault' : p.node.state, p.rect.w - 16, Math.max(9, subSize - 2))}</div>
      </div>
    {/each}
  </div>
{/snippet}

{#snippet groupWidget(w: Widget)}
  {@const [, labelSize] = sizes(w)}
  <div class="panel group-panel" style="border-color:{pal.primary};">
    {#if w.label}
      <div class="panel-header" style="background:{pal.primary}; color:{pal.textOnBlock}; font-size:{labelSize}px;">{w.label}</div>
    {/if}
  </div>
{/snippet}

{#snippet headingWidget(w: Widget)}
  {@const [valueSize] = sizes(w)}
  <div class="heading-widget" style="font-size:{valueSize}px; color:{pal.textOnDark};">{w.label ?? ''}</div>
{/snippet}

{#snippet blockquoteWidget(w: Widget)}
  {@const [, labelSize] = sizes(w)}
  <div class="blockquote-widget" style="font-size:{labelSize}px; border-left:3px solid {pal.primary};">{w.bodyText ?? w.label ?? ''}</div>
{/snippet}

{#snippet bulletListWidget(w: Widget)}
  {@const [, labelSize] = sizes(w)}
  <div class="bullet-list">
    {#each w.bulletItems ?? [] as item}
      <div class="bullet-row" style="font-size:{labelSize}px;">
        <span class="bullet-dot" style="background:{token(item.color)};"></span>
        {item.label}
      </div>
    {/each}
  </div>
{/snippet}

{#snippet clockWidget(w: Widget)}
  {@const [valueSize] = sizes(w)}
  <div class="clock-widget mono" style="font-size:{valueSize}px; color:{pal.textOnDark};">{clock}</div>
{/snippet}

{#snippet placeholderWidget(w: Widget)}
  <div class="widget-placeholder" style="border:1px dashed {pal.muted}; color:{pal.muted};">
    {w.type} — not rendered in this build
  </div>
{/snippet}

{#snippet widgetFor(w: Widget)}
  {#if w.type === 'elbow'}{@render elbowWidget(w)}
  {:else if w.type === 'bar'}{@render barWidget(w)}
  {:else if w.type === 'text-bar'}{@render textBarWidget(w)}
  {:else if w.type === 'button-group'}{@render buttonGroupWidget(w)}
  {:else if w.type === 'status-strip'}{@render statusStripWidget(w)}
  {:else if w.type === 'status-list'}{@render statusListWidget(w)}
  {:else if w.type === 'readout'}{@render readoutWidget(w, false)}
  {:else if w.type === 'hero-readout'}{@render readoutWidget(w, true)}
  {:else if w.type === 'bar-graph'}{@render barGraphWidget(w)}
  {:else if w.type === 'button'}{@render buttonWidget(w)}
  {:else if w.type === 'toggle'}{@render toggleWidget(w)}
  {:else if w.type === 'slider'}{@render sliderWidget(w)}
  {:else if w.type === 'gauge'}{@render gaugeWidget(w)}
  {:else if w.type === 'line-chart'}{@render lineChartWidget(w)}
  {:else if w.type === 'power-flow'}{@render powerFlowWidget(w)}
  {:else if w.type === 'alert-symbol' || w.type === 'alert-band'}{@render alertSymbolWidget(w)}
  {:else if w.type === 'group'}{@render groupWidget(w)}
  {:else if w.type === 'heading'}{@render headingWidget(w)}
  {:else if w.type === 'blockquote'}{@render blockquoteWidget(w)}
  {:else if w.type === 'bullet-list'}{@render bulletListWidget(w)}
  {:else if w.type === 'clock'}{@render clockWidget(w)}
  {:else}{@render placeholderWidget(w)}
  {/if}
{/snippet}

<div class="layout-wrap" bind:this={wrapEl} style="height:{Math.round(designH * scale)}px;">
  <div
    class="layout-stage"
    style="width:{designW}px; height:{designH}px; transform:scale({scale}); background:{pal.background};"
  >
    {#each doc.widgets.filter((w) => !w.hidden) as w (w.id)}
      {@const r = rectOf(w)}
      <div
        class="layout-widget"
        style="left:{r.x}px; top:{r.y}px; width:{r.w}px; height:{r.h}px; opacity:{w.opacity ?? 1};"
      >
        {@render widgetFor(w)}
      </div>
    {/each}
    <!-- flow-line overlay: drawn after the widgets, like the Studio -->
    <svg class="flow-overlay" width={designW} height={designH} viewBox="0 0 {designW} {designH}">
      {#each doc.widgets.filter((w) => w.type === 'flow-line') as w (w.id)}
        {@const fromW = doc.widgets.find((x) => x.id === w.flowLineFrom)}
        {@const toW = doc.widgets.find((x) => x.id === w.flowLineTo)}
        {#if fromW && toW}
          {@const pts = routePoints(rectOf(fromW), rectOf(toW))}
          {@const width = 3 + (w.flowLineWidthExtra ?? 0) + 6}
          {@const color = w.flowLineColor ? token(w.flowLineColor) : pal.primary}
          {@const alt = w.flowLineAltColor ? token(w.flowLineAltColor) : pal.secondary}
          {@const [dash, gap, period] = dashPattern(width)}
          <polyline points={polyline(pts)} fill="none" stroke={color} stroke-width={width} stroke-linecap="round" />
          <polyline
            points={polyline(pts)} fill="none" stroke={alt} stroke-width={width} stroke-linecap="round"
            stroke-dasharray="{dash} {gap}" style="--dash-period:{period}px; animation: flow-dash {w.flowLineDuration ?? 1.2}s linear infinite;"
          />
        {/if}
      {/each}
    </svg>
    {#if notice}
      <div class="layout-notice">{notice}</div>
    {/if}
  </div>
</div>

<style>
  @keyframes flow-dash { to { stroke-dashoffset: calc(var(--dash-period, 12px) * -1); } }
  .layout-wrap { position: relative; width: 100%; overflow: hidden; }
  .layout-stage { position: relative; transform-origin: top left; font-family: 'Antonio', 'Arial Narrow', 'Helvetica Neue Condensed', sans-serif; }
  .layout-widget { position: absolute; box-sizing: border-box; }
  .widget-svg { display: block; }
  .flow-overlay { position: absolute; inset: 0; pointer-events: none; }
  .elbow-label { position: absolute; box-sizing: border-box; font-weight: 700; line-height: 1.1; overflow: hidden; }
  .panel { position: relative; background: #050507; border: 2px solid; border-radius: 14px; height: 100%; box-sizing: border-box; display: flex; flex-direction: column; overflow: hidden; padding: 0; }
  .panel-header { padding: 3px 10px; font-weight: 700; letter-spacing: 0.5px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; flex: none; margin: 0; display: flex; justify-content: space-between; align-items: center; gap: 8px; flex-wrap: nowrap; }
  .bar-widget { display: flex; height: 100%; align-items: stretch; }
  .bar-fill { flex: 1 1 auto; min-width: 0; border-radius: 0; }
  .bar-label-zone { flex: none; background: #000; display: flex; align-items: center; padding: 0 8px; font-weight: 700; white-space: nowrap; overflow: hidden; }
  .bar-cap { flex: none; height: 100%; }
  .textbar-widget { display: flex; align-items: center; height: 100%; }
  .textbar-bar { position: relative; display: flex; width: 100%; align-items: stretch; }
  .textbar-cap-left { flex: none; width: 36px; border-radius: 17px 0 0 17px; }
  .textbar-cap-right { flex: none; width: 36px; border-radius: 0 17px 17px 0; }
  .textbar-fill { flex: 1 1 auto; }
  .textbar-label-zone { position: absolute; top: 0; bottom: 0; display: flex; align-items: center; padding: 0 8px; font-weight: 700; white-space: nowrap; overflow: hidden; }
  .btn-group { display: flex; flex-direction: column; height: 100%; }
  .btn-group-item { flex: 1 1 0; min-height: 0; border: none; cursor: pointer; font-weight: 700; letter-spacing: 0.5px; text-align: left; padding: 0 12px; display: flex; align-items: center; justify-content: space-between; gap: 8px; overflow: hidden; white-space: nowrap; }
  .btn-group-item.active { outline: 2px solid #fff; outline-offset: -2px; }
  .btn-code { opacity: 0.7; font-weight: 400; }
  .status-strip { display: flex; height: 100%; background: #050507; align-items: stretch; overflow: hidden; }
  .strip-cell { flex: 1 1 0; display: flex; align-items: center; gap: 6px; padding: 0 10px; min-width: 0; overflow: hidden; white-space: nowrap; }
  .strip-dot { flex: none; width: 10px; height: 10px; border-radius: 50%; }
  .strip-label { color: #e5e5e5; overflow: hidden; text-overflow: ellipsis; }
  .strip-value { font-weight: 700; }
  .status-list-body { display: flex; flex-direction: column; flex: 1 1 auto; min-height: 0; overflow: hidden; }
  .status-row { display: flex; align-items: center; gap: 8px; background: none; border: none; padding: 0 2px; text-align: left; font-family: inherit; font-weight: 600; white-space: nowrap; overflow: hidden; flex: 1 1 0; min-height: 0; }
  .status-row.clickable { cursor: pointer; }
  .status-row.clickable:hover { background: rgba(255, 255, 255, 0.06); }
  .status-dot { flex: none; width: 16px; height: 8px; border-radius: 999px; }
  .status-row-label { flex: 1 1 auto; color: #e5e5e5; overflow: hidden; text-overflow: ellipsis; }
  .status-row-value { flex: none; font-family: ui-monospace, monospace; }
  .status-row-arrow { flex: none; font-family: ui-monospace, monospace; margin-left: auto; }
  .readout-body { flex: 1 1 auto; display: flex; flex-direction: column; justify-content: center; padding: 4px 12px; min-height: 0; }
  .readout-value { font-weight: 700; line-height: 1; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .readout-sub { color: #a3a3a3; margin-top: 2px; }
  .bargraph-cols { display: flex; align-items: stretch; gap: 8px; flex: 1 1 auto; min-height: 0; padding: 10px 12px 6px; }
  .bargraph-col { flex: 1 1 0; min-width: 0; display: flex; flex-direction: column; align-items: center; gap: 4px; line-height: 1.15; }
  .bargraph-col-track { flex: 1 1 auto; width: 100%; background: #13151b; border-radius: 4px 4px 0 0; display: flex; align-items: flex-end; overflow: hidden; padding: 2px; box-sizing: border-box; min-height: 0; }
  .bargraph-col-fill { display: block; width: 100%; border-radius: 2px 2px 0 0; }
  .lcars-button { width: 100%; height: 100%; border: none; cursor: default; font-weight: 700; letter-spacing: 0.5px; display: flex; align-items: flex-end; justify-content: space-between; padding: 8px 12px; }
  .lcars-button.wired { cursor: pointer; }
  .toggle-widget.wired { cursor: pointer; }
  .slider-widget.wired { cursor: pointer; touch-action: none; }
  .layout-notice { position: absolute; left: 50%; bottom: 12px; transform: translateX(-50%); background: #1a1a1a; border: 1px solid #888; border-radius: 8px; color: #e5e5e5; font-size: 13px; font-weight: 700; padding: 6px 14px; white-space: nowrap; max-width: 90%; overflow: hidden; text-overflow: ellipsis; z-index: 5; }
  .toggle-widget { display: flex; align-items: center; justify-content: space-between; height: 100%; background: #060608; padding: 0 12px; box-sizing: border-box; }
  .toggle-label { font-weight: 700; }
  .toggle-pill { border-radius: 999px; padding: 4px 14px; font-weight: 700; }
  .slider-widget { display: flex; flex-direction: column; justify-content: center; gap: 6px; height: 100%; }
  .slider-label { font-weight: 700; }
  .slider-segments { display: flex; gap: 2px; }
  .slider-seg { flex: 1 1 0; height: 18px; border-radius: 2px; }
  .slider-value { text-align: right; font-family: ui-monospace, monospace; }
  .gauge-svg { flex: 1 1 auto; min-height: 0; width: 100%; }
  .chart-legend { display: flex; gap: 14px; padding: 4px 10px 0; flex: none; }
  .chart-legend-item { display: flex; align-items: center; gap: 5px; white-space: nowrap; }
  .chart-dot { width: 9px; height: 9px; border-radius: 50%; flex: none; }
  .chart-svg { position: absolute; inset: 0; pointer-events: none; }
  .alert-band { position: relative; height: 100%; display: flex; align-items: center; justify-content: center; gap: 18px; overflow: hidden;
    background-color: var(--trail);
    background-image: repeating-linear-gradient(90deg, var(--lead) 0 8px, transparent 8px 20px);
    background-size: 20px 100%;
    animation: band-crawl 2s linear infinite; }
  @keyframes band-crawl { to { background-position-x: -20px; } }
  .alert-emblem { background: var(--lead); color: #000; font-weight: 700; font-size: 28px; line-height: 1; width: 52px; height: 52px; border-radius: 10px; display: flex; align-items: center; justify-content: center; flex: none; }
  .alert-text { color: #000; font-weight: 700; font-size: 30px; letter-spacing: 2px; background: var(--lead); padding: 4px 16px; border-radius: 6px; }
  .alert-sub { color: #fff; font-weight: 700; font-size: 14px; letter-spacing: 1px; text-shadow: 0 1px 2px rgba(0,0,0,0.8); }
  .powerflow { position: relative; width: 100%; height: 100%; }
  .powerflow-edges { position: absolute; inset: 0; }
  .power-node { position: absolute; background: #050507; border: 2px solid; border-radius: 10px; box-sizing: border-box; padding: 6px 10px; display: flex; flex-direction: column; }
  .power-node-head { display: flex; justify-content: space-between; align-items: baseline; gap: 8px; font-weight: 700; white-space: nowrap; }
  .power-node-value { font-weight: 700; line-height: 1.1; text-align: center; }
  .power-node-sub { color: #a3a3a3; text-align: center; }
  .power-node-state { margin-top: auto; text-align: center; letter-spacing: 1.5px; white-space: nowrap; overflow: hidden; }
  .power-node-secondary { font-weight: 700; text-align: center; }
  .power-node-specs { color: #a3a3a3; line-height: 1.3; text-align: center; }
  .power-node-spec { white-space: nowrap; }
  .power-node-strings { margin-top: 4px; display: flex; flex-direction: column; gap: 0; }
  .string-row { display: flex; align-items: center; gap: 6px; height: 13px; line-height: 13px; font-size: 10px; }
  .string-label { flex: none; width: 18px; color: #e5e5e5; }
  .string-track { flex: 1 1 auto; height: 8px; background: #13151b; border-radius: 4px; overflow: hidden; }
  .string-fill { display: block; height: 100%; }
  .string-value { flex: none; width: 58px; text-align: right; font-family: ui-monospace, monospace; color: #e5e5e5; }
  .group-panel { height: 100%; }
  .heading-widget { font-weight: 700; padding: 4px 0; }
  .blockquote-widget { padding: 6px 12px; font-style: italic; color: #e5e5e5; }
  .bullet-list { display: flex; flex-direction: column; gap: 4px; padding: 4px 0; }
  .bullet-row { display: flex; align-items: center; gap: 8px; color: #e5e5e5; }
  .bullet-dot { width: 8px; height: 8px; border-radius: 50%; flex: none; }
  .clock-widget { display: flex; align-items: center; justify-content: center; height: 100%; font-weight: 700; }
  .widget-placeholder { display: flex; align-items: center; justify-content: center; height: 100%; font-size: 12px; border-radius: 8px; text-align: center; padding: 8px; box-sizing: border-box; }
  .mono { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }
</style>

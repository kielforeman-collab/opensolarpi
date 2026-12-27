<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import type { SiteSnapshot } from '../types';
  import { fetchHistory, fetchTotals, fmtWatts } from '../api';
  import { THEMES } from '../themes';
  import WarpCoreFlow, { warpFromSnapshot, type WarpFlowData } from './WarpCoreFlow.svelte';
  import SoundToggle from './SoundToggle.svelte';
  import { playUiSound } from '../sounds';

  /**
   * KioskFlow — glanceable power-flow screen for the Pi touchscreen.
   *
   * Layout is ORIGINAL, inspired by the clean Victron GX / VRM style Kiel
   * asked for: dark background, very large numbers, four boxes (Solar,
   * Grid, Battery, Home) around a central inverter, connected by animated
   * flow lines, minimal clutter. No Victron assets, branding, or copied
   * artwork — only the general arrangement (boxes + flows + big numbers).
   *
   * Styling comes ENTIRELY from the active theme's CSS variables
   * (--bg/--surface/--text/--solar/--battery/--load/--grid), so every
   * theme plugin (LCARS, Dark, Light, Daylight, Mockup…) restyles this
   * screen for free and the theme picker keeps working here.
   *
   * Data: prefers the live 1–2s WebSocket snapshot passed in as `snap`.
   * When there is no snapshot (e.g. not signed in — read-only viewing
   * needs no password), it polls the unauthenticated /api/v1/history
   * endpoint every 5s instead, so the screen is never blank on a fresh
   * boot. Writes are never issued from this screen.
   */
  let {
    snap,
    themeId,
    onSelectTheme,
    onExit
  }: {
    snap: SiteSnapshot | null;
    themeId: string;
    onSelectTheme: (id: string) => void;
    onExit: () => void;
  } = $props();

  interface Flow {
    pvW: number;
    loadW: number;
    battW: number;
    gridW: number;
    soc: number;
    battV: number | null;
    pvTodayKwh: number | null;
    loadTodayKwh: number | null;
    ts: number;
    live: boolean;
  }

  let hist = $state<Flow | null>(null);
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let clock = $state(new Date());

  const flow = $derived<Flow | null>(
    snap
      ? {
          pvW: snap.totals.pv_power_w,
          loadW: snap.totals.load_power_w,
          battW: snap.totals.battery_power_w,
          gridW: snap.totals.grid_power_w,
          soc: snap.totals.battery_soc_pct,
          battV: snap.totals.battery_voltage_v,
          pvTodayKwh: snap.totals.pv_energy_today_kwh,
          loadTodayKwh: snap.totals.load_energy_today_kwh,
          ts: Date.parse(snap.timestamp),
          live: true
        }
      : hist
  );

  // Warp Core data: live snapshot when signed in (includes per-string
  // MPPTs), otherwise the history fallback — strings stay empty there
  // because /api/v1/history carries no per-string values, and the
  // component shows a single "live link needed" row instead of guessing.
  const warp = $derived<WarpFlowData | null>(
    snap
      ? warpFromSnapshot(snap)
      : flow
        ? {
            pvW: flow.pvW,
            pvTodayKwh: flow.pvTodayKwh,
            strings: [],
            battW: flow.battW,
            soc: flow.soc,
            battV: flow.battV,
            battRemainingKwh: null,
            battFullKwh: null,
            battPacks: 0,
            battRuntimeMin: null,
            gridW: flow.gridW,
            gridImpTodayKwh: null,
            gridExpTodayKwh: null,
            loadW: flow.loadW,
            loadTodayKwh: flow.loadTodayKwh,
            smartW: 0,
            invName: 'RX-12K',
            invModel: '',
            dcBusV: null,
            invTempC: null,
            loadPct: 0,
            deviceMode: '—',
            invOnline: false,
            faultCount: 0,
            live: false,
            ts: flow.ts
          }
        : null
  );

  let totalsAt = 0;
  let totalsCache: { pv: number | null; load: number | null } = { pv: null, load: null };
  async function pollHistory() {
    if (document.hidden) return;
    try {
      const pts = await fetchHistory(1);
      const last = pts[pts.length - 1];
      if (!last) return;
      // Day totals change slowly — at most once a minute, not on
      // every history poll.
      if (Date.now() - totalsAt > 60_000) {
        totalsAt = Date.now();
        try {
          const t = await fetchTotals();
          const today = t.days?.[t.days.length - 1];
          if (today) totalsCache = { pv: today.pv_kwh, load: today.load_kwh };
        } catch {
          // totals are best-effort in kiosk mode
        }
      }
      const pvToday = totalsCache.pv;
      const loadToday = totalsCache.load;
      hist = {
        pvW: last.pv_w,
        loadW: last.load_w,
        battW: last.battery_w,
        gridW: last.grid_w,
        soc: last.soc_pct,
        battV: last.battery_v,
        pvTodayKwh: pvToday,
        loadTodayKwh: loadToday,
        ts: last.ts * 1000,
        live: false
      };
    } catch {
      // keep last good values; the "waiting" state covers a cold start
    }
  }

  onMount(() => {
    // Logged-in kiosk rides the live stream; the history fallback
    // poll runs only while there is no snapshot, pauses while the
    // screen is hidden, and runs at 15 s (history step is 10 s).
    if (!snap) pollHistory();
    pollTimer = setInterval(() => {
      if (document.hidden) return;
      clock = new Date();
      if (!snap) pollHistory();
    }, 15_000);
  });

  onDestroy(() => {
    if (pollTimer) clearInterval(pollTimer);
  });

  const pvActive = $derived((flow?.pvW ?? 0) > 20);
  const battCharging = $derived((flow?.battW ?? 0) > 20);
  const battDischarging = $derived((flow?.battW ?? 0) < -20);
  const gridImporting = $derived((flow?.gridW ?? 0) > 20);
  const gridExporting = $derived((flow?.gridW ?? 0) < -20);
  const loadActive = $derived((flow?.loadW ?? 0) > 20);
  const siteName = $derived(snap?.site_name ?? 'OpenSolarPi');
</script>

<div class="kiosk">
  <header class="kiosk-top">
    <div class="kiosk-title">
      <span class="kiosk-name">{siteName}</span>
      <span class="kiosk-sub">
        {#if flow}
          {flow.live ? '● Live' : '● History'} · {new Date(flow.ts).toLocaleTimeString()}
        {:else}
          Waiting for telemetry…
        {/if}
      </span>
    </div>
    <div class="kiosk-clock mono">{clock.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}</div>
  </header>

  <div class="flow-stage">
    {#if themeId === 'lcars'}
      <!-- LCARS theme only: Warp Core layout. Other themes keep the
           classic kiosk flow below. -->
      <WarpCoreFlow data={warp} />
    {:else}
    <svg viewBox="0 0 1000 560" class="flow-svg" aria-hidden="true">
      <!-- guide tracks -->
      <path d="M 280 100 H 400 V 280 H 400" fill="none" stroke="var(--border-strong)" stroke-width="3" />
      <path d="M 720 100 H 600 V 280" fill="none" stroke="var(--border-strong)" stroke-width="3" />
      <path d="M 280 460 H 400 V 340" fill="none" stroke="var(--border-strong)" stroke-width="3" />
      <path d="M 720 460 H 600 V 340" fill="none" stroke="var(--border-strong)" stroke-width="3" />
      <!-- animated flows -->
      {#if pvActive}<path d="M 280 100 H 400 V 280" fill="none" stroke="var(--solar)" stroke-width="4" class="flow-line" />{/if}
      {#if gridImporting}<path d="M 720 100 H 600 V 280" fill="none" stroke="var(--grid)" stroke-width="4" class="flow-line-reverse" />{/if}
      {#if gridExporting}<path d="M 720 100 H 600 V 280" fill="none" stroke="var(--grid)" stroke-width="4" class="flow-line" />{/if}
      {#if battCharging}<path d="M 280 460 H 400 V 340" fill="none" stroke="var(--battery)" stroke-width="4" class="flow-line" />{/if}
      {#if battDischarging}<path d="M 280 460 H 400 V 340" fill="none" stroke="var(--battery)" stroke-width="4" class="flow-line-reverse" />{/if}
      {#if loadActive}<path d="M 720 460 H 600 V 340" fill="none" stroke="var(--load)" stroke-width="4" class="flow-line-reverse" />{/if}
    </svg>

    <div class="flow-box solar" style="left:6%;top:4%;">
      <div class="flow-label">SOLAR</div>
      <div class="flow-value mono">{flow ? fmtWatts(flow.pvW) : '—'}</div>
      <div class="flow-meta mono">{flow?.pvTodayKwh != null ? `${flow.pvTodayKwh.toFixed(1)} kWh today` : 'PV array'}</div>
    </div>

    <div class="flow-box grid" style="left:72%;top:4%;">
      <div class="flow-label">GRID</div>
      <div class="flow-value mono">{flow ? fmtWatts(Math.abs(flow.gridW)) : '—'}</div>
      <div class="flow-meta mono">
        {#if flow}{flow.gridW < -20 ? 'Exporting' : flow.gridW > 20 ? 'Importing' : 'Idle'}{:else}Utility{/if}
      </div>
    </div>

    <div class="flow-box inverter" style="left:40%;top:39%;">
      <div class="flow-label">INVERTER</div>
      <div class="flow-inv mono">RX-12K</div>
      <div class="flow-meta mono">Read-only</div>
    </div>

    <div class="flow-box battery" style="left:6%;top:72%;">
      <div class="flow-label">BATTERY</div>
      <div class="flow-value mono">{flow ? `${flow.soc.toFixed(0)}%` : '—'}</div>
      <div class="flow-meta mono">
        {#if flow}{fmtWatts(flow.battW)} · {flow.battV != null ? `${flow.battV.toFixed(1)} V` : ''}{:else}10 × RX-LFP48100{/if}
      </div>
      {#if flow}
        <div class="soc-bar"><div class="soc-fill" style="width:{Math.min(100, Math.max(0, flow.soc))}%"></div></div>
      {/if}
    </div>

    <div class="flow-box load" style="left:72%;top:72%;">
      <div class="flow-label">HOME LOAD</div>
      <div class="flow-value mono">{flow ? fmtWatts(flow.loadW) : '—'}</div>
      <div class="flow-meta mono">{flow?.loadTodayKwh != null ? `${flow.loadTodayKwh.toFixed(1)} kWh today` : 'Split-phase'}</div>
    </div>
    {/if}
  </div>

  <footer class="kiosk-foot">
    <button
      class="kiosk-btn"
      onclick={() => {
        playUiSound('view');
        onExit();
      }}>← Full app</button>
    {#if themeId === 'lcars'}
      <!-- LCARS only: synthesized sounds, off by default -->
      <SoundToggle />
    {/if}
    <div class="kiosk-themes" role="group" aria-label="Theme">
      {#each THEMES as t}
        <button
          class="kiosk-btn theme-btn"
          class:active={t.id === themeId}
          onclick={() => onSelectTheme(t.id)}
        >
          {t.name}
        </button>
      {/each}
    </div>
    <span class="kiosk-note mono">Read-only · writes need admin</span>
  </footer>
</div>

<style>
  .kiosk {
    min-height: 100dvh;
    display: flex;
    flex-direction: column;
    background: var(--bg);
    color: var(--text);
    padding: 12px 18px;
    box-sizing: border-box;
  }
  .kiosk-top {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    padding: 4px 6px 8px;
  }
  .kiosk-name {
    font-size: 26px;
    font-weight: 700;
    letter-spacing: 0.02em;
  }
  .kiosk-sub {
    margin-left: 14px;
    font-size: 14px;
    color: var(--text-muted);
  }
  .kiosk-clock {
    font-size: 26px;
    font-weight: 600;
  }
  .flow-stage {
    position: relative;
    flex: 1;
    width: 100%;
    aspect-ratio: 1000 / 560;
    max-height: calc(100dvh - 170px);
    margin: 0 auto;
  }
  .flow-svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  .flow-box {
    position: absolute;
    width: 22%;
    min-height: 96px;
    background: var(--surface);
    border: 2px solid var(--border-strong);
    border-radius: var(--radius);
    padding: 12px 14px;
    box-sizing: border-box;
  }
  .flow-box.solar { border-color: var(--solar); }
  .flow-box.grid { border-color: var(--grid); }
  .flow-box.battery { border-color: var(--battery); }
  .flow-box.load { border-color: var(--load); }
  .flow-box.inverter {
    text-align: center;
    display: flex;
    flex-direction: column;
    justify-content: center;
  }
  .flow-label {
    font-size: 13px;
    font-weight: 700;
    letter-spacing: 0.14em;
    color: var(--text-muted);
  }
  .flow-value {
    font-size: clamp(28px, 4.5vw, 52px);
    font-weight: 700;
    line-height: 1.15;
  }
  .flow-inv {
    font-size: clamp(22px, 3.4vw, 34px);
    font-weight: 700;
  }
  .flow-meta {
    font-size: 13px;
    color: var(--text-muted);
  }
  .soc-bar {
    margin-top: 8px;
    height: 10px;
    background: var(--surface-elevated);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    overflow: hidden;
  }
  .soc-fill {
    height: 100%;
    background: var(--battery);
  }
  .kiosk-foot {
    display: flex;
    align-items: center;
    gap: 12px;
    padding-top: 10px;
    flex-wrap: wrap;
  }
  .kiosk-btn {
    min-height: 48px;
    min-width: 48px;
    padding: 10px 18px;
    font-size: 16px;
    font-weight: 600;
    color: var(--text);
    background: var(--surface-elevated);
    border: 2px solid var(--border-strong);
    border-radius: var(--radius-sm);
    cursor: pointer;
  }
  .kiosk-btn.theme-btn.active {
    background: var(--solar);
    color: var(--bg);
    border-color: var(--solar);
  }
  .kiosk-themes {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  .kiosk-note {
    margin-left: auto;
    font-size: 13px;
    color: var(--text-muted);
  }
</style>

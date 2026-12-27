<script lang="ts">
  // App shell Sidebar — split from App.svelte (Phase 2.2). State lives in App; bindable props preserve it.
  import { type SiteSnapshot } from '../types';
  import { type View ,
    type SettingsSection
  } from '../mobileNav';
  let {
    activeView = $bindable(),
    alertCount,
    fmtUptime,
    goView,
    isMockupLayout,
    snap = $bindable(),
    wsConnected = $bindable(),
  }: {
    activeView: View;
    alertCount: number;
    fmtUptime: (seconds: number) => string;
    goView: (view: View, section?: SettingsSection) => void;
    isMockupLayout: boolean;
    snap: SiteSnapshot | null;
    wsConnected: boolean;
  } = $props();
</script>

  <!-- ============ SIDEBAR (232px, mockup shell) ============ -->
  <aside class="sidebar" aria-label="Primary">
    <div class="side-brand">
      <div class="brand-mark" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="4" /><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" /></svg>
      </div>
      <div>
        <div class="brand-name">OpenSolarPi</div>
        <div class="brand-sub">LOCAL MONITORING</div>
      </div>
    </div>

    <div class="navlabel">Monitor</div>
    <nav class="side-nav" aria-label="Monitor">
      <button class="nav-btn side-btn" class:active={activeView === 'overview'} onclick={() => goView('overview')}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="7" height="9" rx="1.5" /><rect x="14" y="3" width="7" height="5" rx="1.5" /><rect x="14" y="12" width="7" height="9" rx="1.5" /><rect x="3" y="16" width="7" height="5" rx="1.5" /></svg>
        Overview
      </button>
      <button class="nav-btn side-btn" class:active={activeView === 'energy'} onclick={() => goView('energy')}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 3v16a2 2 0 0 0 2 2h16" /><path d="M7 15l4-5 3 3 5-7" /></svg>
        Energy
      </button>
      <button class="nav-btn side-btn" class:active={activeView === 'devices'} onclick={() => goView('devices')}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="2" /><path d="M9 9h6v6H9zM4 10h-2M4 14H2M22 10h-2M22 14h-2M10 4V2M14 4V2M10 22v-2M14 22v-2" /></svg>
        Devices
      </button>
      <button class="nav-btn side-btn" class:active={activeView === 'controls'} onclick={() => goView('controls')}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 8h10M18 8h2M4 16h2M10 16h10" /><circle cx="16" cy="8" r="2.2" /><circle cx="8" cy="16" r="2.2" /></svg>
        Controls
        {#if isMockupLayout && alertCount > 0}<span class="badge">{alertCount}</span>{/if}
      </button>
    </nav>

    <div class="navlabel">System</div>
    <nav class="side-nav" aria-label="System">
      <button class="nav-btn side-btn" class:active={activeView === 'alerts'} onclick={() => goView('alerts')}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 8a6 6 0 0 1 12 0c0 7 3 8 3 8H3s3-1 3-8" /><path d="M10.3 21a1.9 1.9 0 0 0 3.4 0" /></svg>
        Alerts
        {#if !isMockupLayout && alertCount > 0}<span class="badge">{alertCount}</span>{/if}
      </button>
      <button class="nav-btn side-btn" class:active={activeView === 'settings'} onclick={() => goView('settings')}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1a2 2 0 1 1-2.9 2.9l-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.2a1.7 1.7 0 0 0-1-1.5 1.7 1.7 0 0 0-1.9.3l-.1.1a2 2 0 1 1-2.9-2.9l.1-.1a1.7 1.7 0 0 0 .3-1.9 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.2a1.7 1.7 0 0 0 1.5-1 1.7 1.7 0 0 0-.3-1.9l-.1-.1a2 2 0 1 1 2.9-2.9l.1.1a1.7 1.7 0 0 0 1.9.3h0a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.2a1.7 1.7 0 0 0 1 1.5h0a1.7 1.7 0 0 0 1.9-.3l.1-.1a2 2 0 1 1 2.9 2.9l-.1.1a1.7 1.7 0 0 0-.3 1.9v0a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.2a1.7 1.7 0 0 0-1.4 1z" /></svg>
        Settings
      </button>
    </nav>

    {#if isMockupLayout && snap?.active_tou_tier}
      <!-- The mockup topbar has no TOU slot; the tier lives here under the
           Mockup layout so the information is not dropped. -->
      <div class="side-tou mono">
        TOU: {snap.active_tou_tier} (${snap.active_tou_rate_usd?.toFixed(2)}/kWh)
      </div>
    {/if}

    <div class="side-foot">
      <div class="pi-card">
        <div class="row">
          <span style="display:flex; align-items:center; gap:8px; font-weight:600; font-size:13px;">
            <span class="dot" class:live={wsConnected}></span>Raspberry Pi
          </span>
          <span class="mono" style="font-size:11.5px; color:var(--text-muted);">{snap?.system.hostname ?? 'osp-edge'}</span>
        </div>
        <div class="pi-meta mono">
          <span>CPU <b>{snap?.system.cpu_temp_c !== null && snap?.system.cpu_temp_c !== undefined ? `${snap.system.cpu_temp_c.toFixed(0)}°C` : '—'}</b></span>
          <span>CPU use <b>{snap?.system.cpu_usage_pct !== null && snap?.system.cpu_usage_pct !== undefined ? `${snap.system.cpu_usage_pct.toFixed(0)}%` : '—'}</b></span>
          <span>Load <b>{snap ? snap.system.load_avg_1m.toFixed(2) : '—'}</b></span>
          <span>RAM <b>{snap ? `${snap.system.ram_used_mb.toFixed(0)} MB` : '—'}</b></span>
          <span>Uptime <b>{snap ? fmtUptime(snap.system.uptime_seconds) : '—'}</b></span>
        </div>
      </div>
      <div class="version mono">
        OpenSolarPi v{snap?.system.version ?? '0.1.4'}
      </div>
    </div>
  </aside>

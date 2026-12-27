<script lang="ts">
  // App shell MainViews — split from App.svelte (Phase 2.2). State lives in App; bindable props preserve it.
  import {
    type ActiveConnectionInfo,
    type AlertEventRecord,
    type AppConfig,
    type ApplianceSystemStatus,
    type DeviceProfileSummary,
    type EdgeAuthStatus,
    type HistoryPoint,
    type OffGridDashboardResponse,
    type SiteSnapshot,
    type TotalsResponse
  } from '../types';
  import { type View ,
    type SettingsSection,
    type AuxScope
  } from '../mobileNav';
  import type { ThemePlugin } from '../themes';
  let {
    ControlsView = $bindable(),
    DevicesView = $bindable(),
    EcosystemAndSystem = $bindable(),
    EnergyView = $bindable(),
    RemotePortal = $bindable(),
    Settings = $bindable(),
    activeConn = $bindable(),
    activeView = $bindable(),
    alertCount,
    alertEvents = $bindable(),
    alertFilter = $bindable(),
    config = $bindable(),
    edgeAuth = $bindable(),
    fmtEventTime,
    handleConnectionSwitched,
    historyHours = $bindable(),
    historyPoints = $bindable(),
    loadHistory,
    navigate,
    offgrid = $bindable(),
    profiles = $bindable(),
    refreshAuxData,
    resolveAlert,
    selectSettingsSection,
    selectTheme,
    settingsSection = $bindable(),
    showAuthPanel = $bindable(),
    snap = $bindable(),
    sysStatus = $bindable(),
    theme = $bindable(),
    totals = $bindable(),
    visibleAlertEvents,
  }: {
    ControlsView: any;
    DevicesView: any;
    EcosystemAndSystem: any;
    EnergyView: any;
    RemotePortal: any;
    Settings: any;
    activeConn: ActiveConnectionInfo;
    activeView: View;
    alertCount: number;
    alertEvents: AlertEventRecord[] | null;
    alertFilter: 'all' | 'unresolved';
    config: AppConfig | null;
    edgeAuth: EdgeAuthStatus | null;
    fmtEventTime: (ts: string) => string;
    handleConnectionSwitched: (info: ActiveConnectionInfo) => void;
    historyHours: number;
    historyPoints: HistoryPoint[];
    loadHistory: (hours: number) => Promise<void>;
    navigate: (view: 'energy' | 'devices' | 'controls' | 'alerts' | 'settings', detail?: string) => void;
    offgrid: OffGridDashboardResponse | null;
    profiles: DeviceProfileSummary[];
    refreshAuxData: (scope?: AuxScope, force?: boolean) => Promise<void>;
    resolveAlert: (id: number) => Promise<void>;
    selectSettingsSection: (section: SettingsSection) => void;
    selectTheme: (id: string) => void;
    settingsSection: SettingsSection;
    showAuthPanel: boolean;
    snap: SiteSnapshot | null;
    sysStatus: ApplianceSystemStatus | null;
    theme: ThemePlugin;
    totals: TotalsResponse | null;
    visibleAlertEvents: AlertEventRecord[];
  } = $props();
</script>

{#if activeView === 'energy'}
        {#if EnergyView}<EnergyView
          {snap}
          {totals}
          {config}
          {historyPoints}
          {historyHours}
          {theme}
          onLoadHistory={loadHistory}
          onTotalsRefresh={() => refreshAuxData('energy', true)}
          onConfigUpdated={(c: AppConfig) => (config = c)}
        />{:else}<section class="panel"><p class="panel-sub">Loading Energy…</p></section>{/if}
      {:else if !snap}
        <!-- No live snapshot yet. Energy above renders from public
             REST data (history/totals) even while logged out; every other
             view needs the authenticated WebSocket stream. Say so plainly
             instead of an endless "Connecting..." when the real blocker is
             sign-in. -->
        <section class="panel">
          <h2 class="panel-title">
            {edgeAuth && !edgeAuth.authenticated ? 'Sign In to See Live Data' : 'Connecting to OpenSolarPi Daemon...'}
          </h2>
          <p class="panel-sub">
            {#if edgeAuth && !edgeAuth.authenticated}
              Live 2-second telemetry needs an admin session.
              {#if edgeAuth.setup_required}
                First boot: scan the QR to pair your phone — no password needed.
              {:else}
                Sign in to unlock the live stream.
              {/if}
              Energy charts &amp; totals work without signing in.
            {:else}
              Waiting for live 2-second telemetry over WebSocket. Ensure your inverters or virtual Modbus simulators are running, or open <strong>Settings → Remote &amp; Sites</strong> to set up Tailscale remote access.
            {/if}
          </p>
          {#if edgeAuth && !edgeAuth.authenticated}
            <button class="btn primary" onclick={() => (showAuthPanel = true)}>
              {edgeAuth.setup_required ? 'Pair / Optional Password' : 'Sign In'}
            </button>
          {/if}
        </section>
{:else if activeView === 'devices'}
        {#if DevicesView}<DevicesView
          {snap}
          {config}
          {profiles}
          {offgrid}
          {sysStatus}
          {activeConn}
          onNavigate={navigate}
        />{:else}<section class="panel"><p class="panel-sub">Loading Devices…</p></section>{/if}
      {:else if activeView === 'controls'}
        {#if ControlsView}<ControlsView
          {config}
          {offgrid}
          {snap}
          onConfigUpdated={(c: AppConfig) => (config = c)}
          onNavigate={navigate}
        />{:else}<section class="panel"><p class="panel-sub">Loading Controls…</p></section>{/if}
      {:else if activeView === 'alerts'}
        <div class="pagehead">
          <div>
            <h1>Alerts</h1>
            <p>Alert events recorded on this Pi — newest first. Acknowledge resolves the event on the Pi.</p>
          </div>
          <div style="margin-left:auto;">
            <span class="live-pill"><span class="live-dot"></span>{alertCount} ACTIVE</span>
          </div>
        </div>
        <section class="panel alerts-panel">
          <div class="alerts-toolbar">
            <span class="mono" style="font-size:12px; color:var(--text-muted);">
              {visibleAlertEvents.length} of {(alertEvents ?? []).length} events
            </span>
            <div style="display:flex; gap:6px;" role="group" aria-label="Alert filter">
              <button class="btn sm" class:primary={alertFilter === 'all'} onclick={() => (alertFilter = 'all')}>All</button>
              <button class="btn sm" class:primary={alertFilter === 'unresolved'} onclick={() => (alertFilter = 'unresolved')}>Unresolved</button>
            </div>
          </div>
          {#if (alertEvents ?? []).length === 0}
            <p class="panel-sub" style="margin:0;">
              No alert events recorded yet.
              {#if !edgeAuth?.authenticated}Sign in as Edge Admin — the events endpoint needs an admin session.{/if}
            </p>
          {:else}
            <div class="events">
              {#each visibleAlertEvents as ev}
                <div class="event" style={ev.resolved ? 'opacity:0.55;' : ''}>
                  <span class="dot {ev.severity === 'critical' ? 'red' : ev.severity === 'warning' ? 'amber' : ''}"></span>
                  <p>
                    {ev.title} — <span>{ev.message}</span>
                    {#if ev.resolved}<span> · resolved</span>{/if}
                  </p>
                  <span class="when mono">{fmtEventTime(ev.timestamp)}</span>
                  {#if !ev.resolved}
                    <button class="btn sm" onclick={() => resolveAlert(ev.id)}>Acknowledge</button>
                  {/if}
                </div>
              {/each}
            </div>
          {/if}
        </section>
      {:else if activeView === 'settings'}
        <div class="pagehead">
          <div>
            <h1>Settings</h1>
            <p>Eight groups in setup order — System, Devices, Power, Safety, Alerts, Connections, Display &amp; Voice, Security. Remote &amp; Sites, Ecosystem &amp; Pi, and Kiosk live here too</p>
          </div>
        </div>
        <div style="display:flex; gap:8px; flex-wrap:wrap; margin-bottom:14px;" role="tablist" aria-label="Settings sections">
          <button class="btn sm" class:primary={settingsSection === 'settings'} onclick={() => selectSettingsSection('settings')}>Settings</button>
          <button class="btn sm" class:primary={settingsSection === 'remote'} onclick={() => selectSettingsSection('remote')}>Remote &amp; Sites</button>
          <button class="btn sm" class:primary={settingsSection === 'ecosystem'} onclick={() => selectSettingsSection('ecosystem')}>Ecosystem &amp; Pi</button>
          <button class="btn sm" class:primary={settingsSection === 'kiosk'} onclick={() => selectSettingsSection('kiosk')}>Kiosk</button>
        </div>
        {#if settingsSection === 'remote'}
          {#if RemotePortal}<RemotePortal
            {config}
            onConfigUpdated={(c: AppConfig) => (config = c)}
            onConnectionSwitched={handleConnectionSwitched}
          />{:else}<section class="panel"><p class="panel-sub">Loading Remote &amp; Sites…</p></section>{/if}
        {:else if settingsSection === 'ecosystem'}
          {#if EcosystemAndSystem}<EcosystemAndSystem {config} onConfigUpdated={() => refreshAuxData('settings', true)} />{:else}<section class="panel"><p class="panel-sub">Loading Ecosystem &amp; Pi…</p></section>{/if}
        {:else if settingsSection === 'kiosk'}
          <section class="panel">
            <div class="panel-header">
              <div>
                <h2 class="panel-title">Kiosk — Pi touchscreen view</h2>
                <div class="panel-sub">Glanceable Victron-style power-flow screen, read-only, no navigation. Same live data.</div>
              </div>
            </div>
            <p class="panel-sub">
              Kiosk mode opens this app with <span class="mono">?kiosk=1</span> — use it for the Pi's
              own touchscreen or a wall display. To have the Pi boot straight into it, set the HDMI
              mode to Kiosk in Ecosystem &amp; Pi.
            </p>
            <div style="display:flex; gap:8px; flex-wrap:wrap;">
              <button
                class="btn primary"
                onclick={() => {
                  const url = new URL(window.location.href);
                  url.searchParams.set('kiosk', '1');
                  window.location.href = url.toString();
                }}
              >
                Open kiosk view
              </button>
              <button class="btn" onclick={() => selectSettingsSection('ecosystem')}>HDMI mode in Ecosystem &amp; Pi</button>
            </div>
          </section>
        {:else if config && Settings}
          <Settings
            {config}
            {profiles}
            {snap}
            {theme}
            {edgeAuth}
            initialSysStatus={sysStatus}
            onThemeSelect={selectTheme}
            onConfigUpdated={() => refreshAuxData('settings', true)}
            onShowView={(view: string, section?: string) => navigate(view as 'energy' | 'devices' | 'controls' | 'alerts' | 'settings', section)}
          />
        {:else if config}
          <section class="panel"><p class="panel-sub">Loading Settings…</p></section>
        {:else}
          <section class="panel">
            <h2 class="panel-title">This Section Isn't Available Right Now</h2>
            <p class="panel-sub">
              {#if edgeAuth && !edgeAuth.authenticated}
                Settings need an admin session. Sign in above to unlock settings, control, and configuration — live charts and totals work without signing in.
              {:else}
                Its configuration data didn't load. Reload the page; if it keeps happening, check the daemon is running.
              {/if}
            </p>
            {#if edgeAuth && !edgeAuth.authenticated}
              <button class="btn primary" onclick={() => (showAuthPanel = true)}>
                {edgeAuth.setup_required ? 'Pair / Optional Password' : 'Sign In'}
              </button>
            {/if}
          </section>
        {/if}
      {:else}
        <section class="panel">
          <h2 class="panel-title">This Section Isn't Available Right Now</h2>
          <p class="panel-sub">Reload the page; if it keeps happening, check the daemon is running.</p>
        </section>
      {/if}


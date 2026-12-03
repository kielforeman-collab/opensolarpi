<script lang="ts">
  import { onMount, onDestroy } from 'svelte';
  import PowerFlow from './lib/components/PowerFlow.svelte';
  import KioskFlow from './lib/components/KioskFlow.svelte';
  import UplotChart from './lib/components/UplotChart.svelte';
  import CellChart from './lib/components/CellChart.svelte';
  import ThemePicker from './lib/components/ThemePicker.svelte';
  import SoundToggle from './lib/components/SoundToggle.svelte';
  import { playUiSound, playAlertSound, setLcarsActive } from './lib/sounds';
  import { applyTheme, getTheme, resolveInitialTheme } from './lib/themes';
  import PowerManagement from './lib/components/PowerManagement.svelte';
  import AutomationBuilder from './lib/components/AutomationBuilder.svelte';
  import TotalsAndForecast from './lib/components/TotalsAndForecast.svelte';
  import RemotePortal from './lib/components/RemotePortal.svelte';
  import EcosystemAndSystem from './lib/components/EcosystemAndSystem.svelte';
  import OffGridAutonomy from './lib/components/OffGridAutonomy.svelte';
  import Settings from './lib/components/Settings.svelte';
  import TotpSetup from './lib/components/TotpSetup.svelte';
  import {
    downloadAuthenticatedFile,
    getActiveConnection,
    loadEdgeToken,
    saveEdgeToken
  } from './lib/connection';
  import {
    connectLiveStream,
    fetchConfig,
    fetchEdgeAuthStatus,
    fetchHistory,
    fetchProfiles,
    fetchSerialPorts,
    fetchTotals,
    fmtDuration,
    fmtWatts,
    enableEdgeTotp,
    loginEdgeAdmin,
    logoutEdgeAdmin,
    refreshEdgeAdmin,
    runModbusScan,
    saveConfig,
    setupEdgeAdmin,
    setupEdgeTotp
  } from './lib/api';
  import type {
    ActiveConnectionInfo,
    AppConfig,
    DeviceProfileSummary,
    EdgeAuthStatus,
    HistoryPoint,
    ModbusScanResult,
    SiteSnapshot,
    TotalsResponse
  } from './lib/types';

  type Tab =
    | 'overview'
    | 'charts'
    | 'totals'
    | 'battery'
    | 'offgrid'
    | 'control'
    | 'automations'
    | 'remote'
    | 'ecosystem'
    | 'diagnostics'
    | 'settings';

  // Kiosk mode (?kiosk=1): glanceable Victron-style power-flow screen for
  // the Pi touchscreen / native app. Same live data, read-only, no nav.
  const kioskMode =
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('kiosk') === '1';

  let activeTab = $state<Tab>('overview');
  let activeConn = $state<ActiveConnectionInfo>(getActiveConnection());
  // Active display theme (a theme plugin from web/src/lib/themes).
  // Applied to <html> + persisted in localStorage by applyTheme().
  let theme = $state(resolveInitialTheme());
  let wsConnected = $state(false);
  let snap = $state<SiteSnapshot | null>(null);
  let historyPoints = $state<HistoryPoint[]>([]);
  let historyHours = $state(6);
  let totals = $state<TotalsResponse | null>(null);
  let config = $state<AppConfig | null>(null);
  let profiles = $state<DeviceProfileSummary[]>([]);
  let serialPorts = $state<Array<{ path: string; persistent_by_id: string | null; description: string }>>([]);

  // Modbus scanner form state
  let scanHost = $state('127.0.0.1');
  let scanPort = $state(15020);
  let scanUnit = $state(1);
  let scanSpace = $state<'holding' | 'input'>('holding');
  let scanStart = $state(16384);
  let scanCount = $state(48);
  let scanLoading = $state(false);
  let scanError = $state<string | null>(null);
  let scanResult = $state<ModbusScanResult | null>(null);

  // Local Edge API auth state
  let edgeAuth = $state<EdgeAuthStatus | null>(null);
  let showAuthPanel = $state(false);
  // First-boot setup opens itself once (below) so a fresh Pi greets the
  // user with "set a password" instead of a collapsed chip.
  let authPanelAutoOpened = $state(false);
  let authPassword = $state('');
  let authPasswordConfirm = $state('');
  let authError = $state<string | null>(null);
  let authBusy = $state(false);
  // Second factor on sign-in: shown when the server says a code is required
  // (or the admin is known to have TOTP on). First boot offers an optional
  // enrolment step right after the password is created.
  let authTotpCode = $state('');
  let authTotpRequired = $state(false);
  let showFirstBootTotp = $state(false);

  let stopStream: (() => void) | null = null;
  let edgeRefreshTimer: ReturnType<typeof setInterval> | null = null;

  function stopEdgeTokenRefresh() {
    if (edgeRefreshTimer) {
      clearInterval(edgeRefreshTimer);
      edgeRefreshTimer = null;
    }
  }

  function scheduleEdgeTokenRefresh() {
    stopEdgeTokenRefresh();
    if (activeConn.transport !== 'lan' || !loadEdgeToken()) return;
    // Edge session TTL is 60 min; refresh via Bearer token every 45 min (works over plain HTTP & HTTPS)
    edgeRefreshTimer = setInterval(async () => {
      if (activeConn.transport !== 'lan' || !loadEdgeToken()) {
        stopEdgeTokenRefresh();
        return;
      }
      try {
        const refreshed = await refreshEdgeAdmin();
        if (refreshed?.token) {
          saveEdgeToken(refreshed.token);
          restartLiveStream();
        }
      } catch {
        // Session expired or revoked; prompt re-auth on next status refresh
        saveEdgeToken(null);
        stopEdgeTokenRefresh();
        await refreshAuxData();
      }
    }, 45 * 60 * 1000);
  }

  function selectTheme(id: string) {
    theme = getTheme(id);
    applyTheme(theme);
    setLcarsActive(theme.id === 'lcars');
    playUiSound('blip');
  }

  // LCARS sounds are theme-gated in sounds.ts; keep the gate in sync
  // whenever the theme changes (including the initial theme on load).
  $effect(() => {
    setLcarsActive(theme.id === 'lcars');
  });

  // Soft alert chirp on status transitions — battery low (SOC < 20%),
  // grid outage (primary inverter reports no grid), or a new inverter
  // fault. Edge-triggered: one chirp per transition, not per snapshot.
  // playAlertSound() itself enforces off-by-default, LCARS-only, and
  // the autoplay rule (silent until the user has interacted once).
  let prevAlert = { battLow: false, gridOut: false, fault: false };
  $effect(() => {
    if (!snap) return;
    const inv =
      snap.inverters.find((i) => i.model.includes('RX-12K')) ?? snap.inverters[0];
    const battLow = snap.totals.battery_soc_pct < 20;
    const gridOut = inv ? !inv.grid_present : false;
    const fault = (inv?.fault_codes.length ?? 0) > 0;
    if (
      (battLow && !prevAlert.battLow) ||
      (gridOut && !prevAlert.gridOut) ||
      (fault && !prevAlert.fault)
    ) {
      playAlertSound();
    }
    prevAlert = { battLow, gridOut, fault };
  });

  // Tab navigation with a view-change chirp (a user gesture, so the
  // AudioContext may start here). Preserves each tab's refresh behaviour.
  function goTab(tab: Tab) {
    activeTab = tab;
    playUiSound('view');
    if (tab === 'charts') loadHistory(historyHours);
    if (
      tab === 'totals' ||
      tab === 'control' ||
      tab === 'remote' ||
      tab === 'ecosystem' ||
      tab === 'settings'
    ) {
      refreshAuxData();
    }
  }

  async function loadHistory(hours: number) {
    historyHours = hours;
    try {
      historyPoints = await fetchHistory(hours);
    } catch {
      // keep existing
    }
  }

  async function refreshAuxData() {
    try {
      const [authRes, tRes, pRes] = await Promise.allSettled([
        fetchEdgeAuthStatus(),
        fetchTotals(),
        fetchProfiles()
      ]);
      if (authRes.status === 'fulfilled') {
        edgeAuth = authRes.value;
        // First boot: open the setup panel on its own the first time we
        // learn a password is needed. Never force it open again after the
        // user closes it.
        if (!authPanelAutoOpened && edgeAuth.setup_required && !edgeAuth.authenticated) {
          authPanelAutoOpened = true;
          showAuthPanel = true;
        }
      }
      if (tRes.status === 'fulfilled') totals = tRes.value;
      if (pRes.status === 'fulfilled') profiles = pRes.value;

      if (edgeAuth?.authenticated || activeConn.transport === 'relay') {
        const [cRes, portsRes] = await Promise.allSettled([fetchConfig(), fetchSerialPorts()]);
        if (cRes.status === 'fulfilled') config = cRes.value;
        if (portsRes.status === 'fulfilled') serialPorts = portsRes.value;
      } else {
        config = null;
      }
    } catch {
      // handled gracefully
    }
  }

  async function handleEdgeAuthSubmit() {
    authBusy = true;
    authError = null;
    try {
      if (edgeAuth?.setup_required) {
        // GUI-only first boot: no token, no terminal — just a password.
        // The server only accepts this from the local network inside the
        // 24h first-boot window; anything else gets a 401 with the reason.
        if (authPassword.length < 8) {
          throw new Error('Password must be at least 8 characters long');
        }
        if (authPassword !== authPasswordConfirm) {
          throw new Error('Passwords do not match');
        }
      }
      const res = edgeAuth?.setup_required
        ? await setupEdgeAdmin(authPassword)
        : await loginEdgeAdmin(authPassword, authTotpCode || undefined);
      saveEdgeToken(res.token);
      scheduleEdgeTokenRefresh();
      restartLiveStream();
      authPassword = '';
      authPasswordConfirm = '';
      authTotpCode = '';
      authTotpRequired = false;
      if (edgeAuth?.setup_required) {
        // First boot done — offer the optional authenticator step in the
        // same panel instead of closing it; Skip finishes setup.
        showFirstBootTotp = true;
      } else {
        showAuthPanel = false;
      }
      await refreshAuxData();
    } catch (e: any) {
      if (e?.totpRequired) {
        authTotpRequired = true;
        authError = 'Two-factor sign-in is on — enter the 6-digit code from your authenticator app.';
      } else {
        authError = e?.message ?? 'Authentication failed';
      }
    } finally {
      authBusy = false;
    }
  }

  function handleFirstBootTotpDone(freshToken?: string) {
    if (freshToken) saveEdgeToken(freshToken);
    showFirstBootTotp = false;
    showAuthPanel = false;
    refreshAuxData();
  }

  async function handleEdgeLogout() {
    try {
      await logoutEdgeAdmin();
    } finally {
      stopEdgeTokenRefresh();
      saveEdgeToken(null);
      config = null;
      showFirstBootTotp = false;
      authTotpCode = '';
      authTotpRequired = false;
      restartLiveStream();
      await refreshAuxData();
    }
  }

  function applyScanPreset(preset: 'rx12k' | 'eg4' | 'bms') {
    if (preset === 'rx12k') {
      scanHost = '127.0.0.1';
      scanPort = 15020;
      scanSpace = 'holding';
      scanStart = 16384;
      scanCount = 56;
    } else if (preset === 'eg4') {
      scanHost = '127.0.0.1';
      scanPort = 15021;
      scanSpace = 'input';
      scanStart = 0;
      scanCount = 139; // rebuilt map: input blocks run 0..139 (core/totals/BMS/gen+EPS)
    } else {
      scanHost = '127.0.0.1';
      scanPort = 15022;
      scanSpace = 'holding';
      scanStart = 0;
      scanCount = 32;
    }
  }

  async function handleModbusScan() {
    scanLoading = true;
    scanError = null;
    try {
      scanResult = await runModbusScan({
        host: scanHost,
        port: Number(scanPort),
        unit_id: Number(scanUnit),
        space: scanSpace,
        start: Number(scanStart),
        count: Number(scanCount)
      });
    } catch (e: any) {
      scanError = e?.message ?? String(e);
      scanResult = null;
    } finally {
      scanLoading = false;
    }
  }

  function restartLiveStream() {
    stopStream?.();
    stopStream = connectLiveStream(
      (s) => {
        snap = s;
      },
      (c) => {
        wsConnected = c;
      }
    );
  }

  function handleConnectionSwitched(info: ActiveConnectionInfo) {
    activeConn = info;
    snap = null;
    restartLiveStream();
    loadHistory(historyHours);
    refreshAuxData();
  }

  onMount(() => {
    applyTheme(theme);
    scheduleEdgeTokenRefresh();
    restartLiveStream();
    loadHistory(6);
    refreshAuxData();
  });

  onDestroy(() => {
    stopEdgeTokenRefresh();
    stopStream?.();
  });
</script>

<div class="shell">
  {#if kioskMode}
    <KioskFlow
      snap={snap}
      themeId={theme.id}
      onSelectTheme={selectTheme}
      onExit={() => {
        const url = new URL(window.location.href);
        url.searchParams.delete('kiosk');
        window.location.href = url.toString();
      }}
    />
  {:else}
  <header class="topbar">
    <div class="brand">
      <div class="brand-mark" aria-hidden="true">
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none">
          <circle cx="12" cy="10" r="5" fill="var(--solar)" />
          <rect x="4" y="18" width="16" height="3.5" rx="1.75" fill="var(--battery)" />
        </svg>
      </div>
      <div>
        <h1 class="brand-title">{snap?.site_name ?? activeConn.siteName ?? 'OpenSolarPi'}</h1>
        <div class="brand-sub">
          Local-First Raspberry Pi Solar Monitor · {snap?.system.arch ?? 'linux'} · v{snap?.system.version ?? '0.1.0'}
        </div>
      </div>
    </div>

    <div class="topbar-meta">
      <button
        class="status-chip mono"
        style="cursor:pointer; border-color:{activeConn.transport === 'relay' ? 'var(--grid)' : 'var(--border)'};"
        onclick={() => (activeTab = 'remote')}
        title="Click to switch sites or configure LAN ↔ Relay failover"
      >
        {activeConn.transport === 'relay' ? `Relay · ${activeConn.role}` : 'Direct LAN'}
      </button>
      {#if snap?.active_tou_tier}
        <span class="status-chip mono">
          TOU: {snap.active_tou_tier} (${snap.active_tou_rate_usd?.toFixed(2)}/kWh)
        </span>
      {/if}
      <span class="status-chip">
        <span class="status-dot" class:live={wsConnected} class:offline={!wsConnected}></span>
        {wsConnected ? 'Live 2s Stream' : 'Reconnecting'}
      </span>
      {#if activeConn.transport === 'lan' && edgeAuth}
        {#if edgeAuth.authenticated}
          <button
            class="status-chip mono"
            style="cursor:pointer; border-color:var(--battery);"
            onclick={handleEdgeLogout}
            title="Signed in as Edge Admin — click to lock session"
          >
            Admin Unlocked · Lock
          </button>
        {:else}
          <button
            class="status-chip mono"
            style="cursor:pointer; border-color:var(--solar);"
            onclick={() => (showAuthPanel = !showAuthPanel)}
            title="Edge API controls require Admin authentication"
          >
            {edgeAuth.setup_required ? 'Setup Admin' : 'Admin Sign In'}
          </button>
        {/if}
      {/if}
      <ThemePicker {theme} onSelect={selectTheme} />
      {#if theme.id === 'lcars'}
        <!-- LCARS only: synthesized sounds, off by default -->
        <SoundToggle />
      {/if}
    </div>
  </header>

  {#if activeConn.transport === 'lan' && edgeAuth && !edgeAuth.authenticated && showAuthPanel}
    <section class="panel" style="margin-bottom:14px; border-color:var(--solar);">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">
            {edgeAuth.setup_required ? 'First-Boot Edge Admin Setup' : 'Edge Admin Sign In'}
          </h2>
          <div class="panel-sub">
            {#if edgeAuth.setup_required}
              Welcome — this Pi has no admin password yet. Create one below and you're signed in. No terminal, no token, no copying keys.
              {#if !edgeAuth.local_setup_available}
                <span style="color:var(--danger);">Setup from this device isn't available right now — open this page from a device on your home network within 24 hours of first boot.</span>
              {/if}
            {:else}
              Sign in with your Edge Admin password to unlock settings, configuration, OTA updates, and hardware control.
            {/if}
          </div>
        </div>
        <button class="btn sm" onclick={() => { showAuthPanel = false; showFirstBootTotp = false; }}>Close</button>
      </div>
      <div style="display:flex; gap:10px; flex-wrap:wrap; align-items:flex-end;">
        {#if showFirstBootTotp}
          <div style="flex:1; min-width:280px;">
            <p class="kpi-meta" style="margin-bottom:10px;">
              Admin password created and you're signed in. Want a second factor?
              This is optional — you can skip it and turn it on later in
              Settings → Security &amp; 2FA.
            </p>
            <TotpSetup
              setup={setupEdgeTotp}
              enable={enableEdgeTotp}
              onEnabled={handleFirstBootTotpDone}
            />
            <button class="btn" onclick={() => handleFirstBootTotpDone()}>
              Skip — I'll Set This Up Later
            </button>
          </div>
        {:else}
          <div class="field" style="flex:1; min-width:220px;">
            <label for="edge-admin-pw">
              {edgeAuth.setup_required ? 'New Admin Password (min 8 chars)' : 'Admin Password'}
            </label>
            <input
              id="edge-admin-pw"
              class="input"
              type="password"
              placeholder="••••••••••••"
              bind:value={authPassword}
              onkeydown={(e) => e.key === 'Enter' && handleEdgeAuthSubmit()}
            />
          </div>
          {#if edgeAuth.setup_required}
            <div class="field" style="flex:1; min-width:220px;">
              <label for="edge-admin-pw2">Confirm Admin Password</label>
              <input
                id="edge-admin-pw2"
                class="input"
                type="password"
                placeholder="••••••••••••"
                bind:value={authPasswordConfirm}
                onkeydown={(e) => e.key === 'Enter' && handleEdgeAuthSubmit()}
              />
            </div>
          {:else}
            <div class="field" style="flex:1; min-width:180px;">
              <label for="edge-admin-totp">Authenticator Code (if 2FA is on)</label>
              <input
                id="edge-admin-totp"
                class="input mono"
                type="text"
                placeholder="123456"
                inputmode="numeric"
                maxlength="6"
                bind:value={authTotpCode}
                onkeydown={(e) => e.key === 'Enter' && handleEdgeAuthSubmit()}
              />
            </div>
          {/if}
          <button class="btn primary" onclick={handleEdgeAuthSubmit} disabled={authBusy}>
            {authBusy ? 'Verifying...' : edgeAuth.setup_required ? 'Create Admin Password & Sign In' : 'Sign In'}
          </button>
        {/if}
      </div>
      {#if authError}
        <div class="kpi-meta" style="margin-top:8px; color:var(--danger);">{authError}</div>
      {/if}
    </section>
  {/if}

  <nav class="nav" aria-label="Primary Navigation">
    <button class="nav-btn" class:active={activeTab === 'overview'} onclick={() => goTab('overview')}>
      Overview
    </button>
    <button
      class="nav-btn"
      class:active={activeTab === 'charts'}
      onclick={() => goTab('charts')}
    >
      Charts
    </button>
    <button
      class="nav-btn"
      class:active={activeTab === 'totals'}
      onclick={() => goTab('totals')}
    >
      Totals & Forecast
    </button>
    <button class="nav-btn" class:active={activeTab === 'battery'} onclick={() => goTab('battery')}>
      Battery & Cells
    </button>
    <button class="nav-btn" class:active={activeTab === 'offgrid'} onclick={() => goTab('offgrid')}>
      Off-Grid
    </button>
    <button
      class="nav-btn"
      class:active={activeTab === 'control'}
      onclick={() => goTab('control')}
    >
      Power & Control
    </button>
    <button class="nav-btn" class:active={activeTab === 'automations'} onclick={() => goTab('automations')}>
      Automations
    </button>
    <button
      class="nav-btn"
      class:active={activeTab === 'remote'}
      onclick={() => goTab('remote')}
    >
      Remote & Sites
    </button>
    <button
      class="nav-btn"
      class:active={activeTab === 'ecosystem'}
      onclick={() => goTab('ecosystem')}
    >
      Ecosystem & Pi
    </button>
    <button class="nav-btn" class:active={activeTab === 'diagnostics'} onclick={() => goTab('diagnostics')}>
      Modbus Scanner
    </button>
    <button
      class="nav-btn"
      class:active={activeTab === 'settings'}
      onclick={() => goTab('settings')}
    >
      Settings
    </button>
  </nav>

  <main class="main">
    {#if activeTab === 'remote'}
      <RemotePortal
        {config}
        onConfigUpdated={(c) => (config = c)}
        onConnectionSwitched={handleConnectionSwitched}
      />
    {:else if !snap && activeTab !== 'charts' && activeTab !== 'totals'}
      <!-- No live snapshot yet. Charts & Totals above render from public
           REST data (history/totals) even while logged out; every other tab
           needs the authenticated WebSocket stream. Say so plainly instead
           of an endless "Connecting..." when the real blocker is sign-in. -->
      <section class="panel">
        <h2 class="panel-title">
          {edgeAuth && !edgeAuth.authenticated ? 'Sign In to See Live Data' : 'Connecting to OpenSolarPi Daemon...'}
        </h2>
        <p class="panel-sub">
          {#if edgeAuth && !edgeAuth.authenticated}
            Live 2-second telemetry needs an admin session.
            {#if edgeAuth.setup_required}
              First boot: create your admin password — no terminal or token needed.
            {:else}
              Sign in to unlock the live stream.
            {/if}
            Charts &amp; Totals work without signing in.
          {:else}
            Waiting for live 2-second telemetry over WebSocket. Ensure your inverters or virtual Modbus simulators are running, or open <strong>Remote & Sites</strong> to connect via your Relay.
          {/if}
        </p>
        {#if edgeAuth && !edgeAuth.authenticated}
          <button class="btn primary" onclick={() => (showAuthPanel = true)}>
            {edgeAuth.setup_required ? 'Set Up Admin Password' : 'Sign In'}
          </button>
        {/if}
      </section>
    {:else if activeTab === 'overview'}
      <!-- KPI Strip -->
      <section class="kpi-grid">
        <div class="kpi">
          <div class="kpi-label"><span>Solar Production</span><span>Today</span></div>
          <div class="kpi-value mono c-solar">{fmtWatts(snap.totals.pv_power_w)}</div>
          <div class="kpi-meta mono">{snap.totals.pv_energy_today_kwh.toFixed(2)} kWh generated</div>
        </div>
        <div class="kpi">
          <div class="kpi-label"><span>Battery Bank</span><span class="mono">{snap.battery_bank.source}</span></div>
          <div class="kpi-value mono c-battery">{snap.totals.battery_soc_pct.toFixed(1)}%</div>
          <div class="kpi-meta mono">
            {fmtWatts(snap.totals.battery_power_w)} · {snap.totals.battery_voltage_v.toFixed(2)}V · {fmtDuration(snap.battery_bank.estimated_runtime_min)}
          </div>
        </div>
        <div class="kpi">
          <div class="kpi-label"><span>Home Load</span><span>Split-Phase</span></div>
          <div class="kpi-value mono c-load">{fmtWatts(snap.totals.load_power_w)}</div>
          <div class="kpi-meta mono">{snap.totals.load_energy_today_kwh.toFixed(2)} kWh today</div>
        </div>
        <div class="kpi">
          <div class="kpi-label">
            <span>{snap.totals.grid_power_w < -10 ? 'Grid Export' : 'Grid Import'}</span>
            <span>TOU Savings</span>
          </div>
          <div class="kpi-value mono c-grid">{fmtWatts(Math.abs(snap.totals.grid_power_w))}</div>
          <div class="kpi-meta mono">Est. ${snap.totals.estimated_savings_today_usd.toFixed(2)} saved today</div>
        </div>
      </section>

      <!-- Live Power Flow -->
      <section class="panel">
        <div class="panel-header">
          <div>
            <h2 class="panel-title">Live Power Flow</h2>
            <div class="panel-sub">
              Updated {new Date(snap.timestamp).toLocaleTimeString()} ·
              {config?.read_only_mode === false ? 'Verified Control Active (EEPROM Guard On)' : 'Read-Only Safety Mode Active'}
            </div>
          </div>
          <div class="status-chip mono">
            Cell Δ: {snap.battery_bank.cell_delta_mv !== null ? `${snap.battery_bank.cell_delta_mv} mV` : 'Closed-Loop'}
          </div>
        </div>
        <PowerFlow {snap} themeId={theme.id} />
      </section>

      <!-- Per-Inverter Split-Phase Cards -->
      <section class="two-col">
        {#each snap.inverters as inv}
          <article class="panel">
            <div class="panel-header">
              <div>
                <h3 class="panel-title">{inv.name}</h3>
                <div class="panel-sub">{inv.model} · {inv.transport_mode}</div>
              </div>
              <span class="status-chip">
                <span class="status-dot" class:live={inv.online} class:offline={!inv.online}></span>
                {inv.online ? `${inv.device_mode} · ${inv.poll_latency_ms}ms` : 'Offline'}
              </span>
            </div>

            {#if inv.last_error}
              <p class="c-danger mono" style="font-size:12px; margin:0 0 12px;">{inv.last_error}</p>
            {/if}

            <!-- Split-Phase L1 / L2 Leg Balance -->
            <div style="display:grid; gap:10px; margin-bottom:14px;">
              <div>
                <div class="kpi-label mono">
                  <span>Load Leg L1 ({inv.load_voltage_l1_v.toFixed(1)}V)</span>
                  <span>{fmtWatts(inv.load_power_l1_w)}</span>
                </div>
                <div class="bar-track">
                  <div class="bar-fill" style="width:{Math.min(100, (inv.load_power_l1_w / 6000) * 100)}%; background: var(--load);"></div>
                </div>
              </div>
              <div>
                <div class="kpi-label mono">
                  <span>Load Leg L2 ({inv.load_voltage_l2_v.toFixed(1)}V)</span>
                  <span>{fmtWatts(inv.load_power_l2_w)}</span>
                </div>
                <div class="bar-track">
                  <div class="bar-fill" style="width:{Math.min(100, (inv.load_power_l2_w / 6000) * 100)}%; background: var(--load);"></div>
                </div>
              </div>
            </div>

            <!-- Per-MPPT Table -->
            <div class="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>MPPT</th>
                    <th>Power</th>
                    <th>Voltage</th>
                    <th>Current</th>
                  </tr>
                </thead>
                <tbody class="mono">
                  {#each inv.mppts as m}
                    <tr>
                      <td>PV{m.index}</td>
                      <td class="c-solar">{fmtWatts(m.power_w)}</td>
                      <td>{m.voltage_v.toFixed(1)} V</td>
                      <td>{m.current_a.toFixed(2)} A</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>

            <div class="kpi-meta mono" style="margin-top:12px; display:flex; justify-content:space-between; flex-wrap:wrap; gap:8px;">
              <span>Grid: {inv.grid_voltage_l1_l2_v.toFixed(1)}V @ {inv.grid_frequency_hz.toFixed(2)}Hz</span>
              <span>Load: {inv.load_percentage.toFixed(1)}%</span>
              <span>Inv Temp: {inv.inverter_temp_c.toFixed(1)}°C</span>
              {#if inv.smart_load_power_w > 0}
                <span>Smart Load: {fmtWatts(inv.smart_load_power_w)}</span>
              {/if}
            </div>
          </article>
        {/each}
      </section>
    {:else if activeTab === 'charts'}
      <section class="panel">
        <div class="panel-header">
          <div>
            <h2 class="panel-title">Power Flow History</h2>
            <div class="panel-sub">Native uPlot canvas · Drag any interval for min/avg/max & integrated kWh</div>
          </div>
          <div style="display:flex; gap:8px; flex-wrap:wrap;">
            <div class="btn-group">
              {#each [1, 6, 12, 24] as h}
                <button class="btn sm" class:primary={historyHours === h} onclick={() => loadHistory(h)}>
                  {h}H
                </button>
              {/each}
            </div>
            <button class="btn sm" onclick={() => downloadAuthenticatedFile('/api/v1/history/export.csv', 'opensolarpi-history.csv')}>
              Export CSV
            </button>
          </div>
        </div>
        <UplotChart points={historyPoints} mode="power" {theme} />
      </section>

      <section class="panel">
        <div class="panel-header">
          <div>
            <h2 class="panel-title">Battery SOC, Pack Voltage & Cell Imbalance</h2>
            <div class="panel-sub">Tracks state of charge (%), DC bus voltage (V), and max cell delta (mV)</div>
          </div>
        </div>
        <UplotChart points={historyPoints} mode="battery" {theme} />
      </section>
    {:else if activeTab === 'totals'}
      <TotalsAndForecast
        {totals}
        {config}
        onTotalsRefresh={refreshAuxData}
        onConfigUpdated={(c) => (config = c)}
      />
    {:else if activeTab === 'control' && config}
      <PowerManagement {config} onConfigUpdated={(c) => (config = c)} />
    {:else if activeTab === 'automations'}
      <AutomationBuilder />
    {:else if activeTab === 'battery'}
      <section class="kpi-grid">
        <div class="kpi">
          <div class="kpi-label"><span>Bank SOC / SOH</span><span>{snap.battery_bank.source}</span></div>
          <div class="kpi-value mono c-battery">{snap.battery_bank.soc_pct.toFixed(1)}%</div>
          <div class="kpi-meta mono">SOH {snap.battery_bank.soh_pct.toFixed(1)}%</div>
        </div>
        <div class="kpi">
          <div class="kpi-label"><span>Remaining Energy</span></div>
          <div class="kpi-value mono">{snap.battery_bank.remaining_kwh.toFixed(2)} kWh</div>
          <div class="kpi-meta mono">of {snap.battery_bank.full_capacity_kwh.toFixed(2)} kWh</div>
        </div>
        <div class="kpi">
          <div class="kpi-label"><span>Cell Spread (Δ)</span></div>
          <div class="kpi-value mono c-solar">
            {snap.battery_bank.cell_delta_mv !== null ? `${snap.battery_bank.cell_delta_mv} mV` : 'N/A'}
          </div>
          <div class="kpi-meta mono">
            {snap.battery_bank.cell_min_mv ?? '—'}–{snap.battery_bank.cell_max_mv ?? '—'} mV
          </div>
        </div>
        <div class="kpi">
          <div class="kpi-label"><span>Max Pack Temp</span></div>
          <div class="kpi-value mono">{snap.battery_bank.max_temp_c.toFixed(1)}°C</div>
          <div class="kpi-meta mono">{snap.battery_bank.voltage_v.toFixed(2)}V · {snap.battery_bank.current_a.toFixed(1)}A</div>
        </div>
      </section>

      {#each snap.battery_bank.packs as pack}
        <section class="panel">
          <div class="panel-header">
            <div>
              <h2 class="panel-title">{pack.name}</h2>
              <div class="panel-sub mono">
                {pack.voltage_v.toFixed(2)}V · {pack.current_a.toFixed(2)}A · {pack.remaining_ah.toFixed(1)}/{pack.full_ah.toFixed(0)} Ah · {pack.cycles} cycles
              </div>
            </div>
            <div style="display:flex; gap:8px; flex-wrap:wrap;">
              <span class="status-chip">CHG MOSFET: {pack.mosfet_charge_on ? 'ON' : 'OFF'}</span>
              <span class="status-chip">DSG MOSFET: {pack.mosfet_discharge_on ? 'ON' : 'OFF'}</span>
              <span class="status-chip">{pack.balancing_active ? 'Balancing Active' : 'Balanced'}</span>
            </div>
          </div>

          <CellChart {pack} />

          <div class="kpi-meta mono" style="margin-top:12px; display:flex; gap:16px; flex-wrap:wrap;">
            <span>Min: C{pack.cell_min_index} ({pack.cell_min_mv} mV)</span>
            <span>Max: C{pack.cell_max_index} ({pack.cell_max_mv} mV)</span>
            <span>Imbalance: {pack.cell_delta_mv} mV</span>
            <span>NTC Temps: {pack.temperatures_c.map((t) => `${t.toFixed(1)}°C`).join(', ')}</span>
          </div>
        </section>
      {/each}
    {:else if activeTab === 'offgrid'}
      <OffGridAutonomy />
    {:else if activeTab === 'ecosystem'}
      <EcosystemAndSystem {config} onConfigUpdated={refreshAuxData} />
    {:else if activeTab === 'diagnostics'}
      <section class="panel">
        <div class="panel-header">
          <div>
            <h2 class="panel-title">Live Modbus Register Scanner & Hex Dumper</h2>
            <div class="panel-sub">Safely verify register addresses on your RUiXU RX-12K, EG4 12000XP, or BMS before enabling Phase 2 writes</div>
          </div>
          <div class="btn-group">
            <button class="btn sm" onclick={() => applyScanPreset('rx12k')}>RUiXU RX-12K</button>
            <button class="btn sm" onclick={() => applyScanPreset('eg4')}>EG4 12000XP</button>
            <button class="btn sm" onclick={() => applyScanPreset('bms')}>Lithi2-16 BMS</button>
          </div>
        </div>

        <div class="field-grid" style="margin-bottom:14px;">
          <div class="field">
            <label for="scan-host">Host / Waveshare IP</label>
            <input id="scan-host" class="input mono" bind:value={scanHost} />
          </div>
          <div class="field">
            <label for="scan-port">TCP Port</label>
            <input id="scan-port" class="input mono" type="number" bind:value={scanPort} />
          </div>
          <div class="field">
            <label for="scan-unit">Unit ID</label>
            <input id="scan-unit" class="input mono" type="number" bind:value={scanUnit} />
          </div>
          <div class="field">
            <label for="scan-space">Register Space</label>
            <select id="scan-space" class="select" bind:value={scanSpace}>
              <option value="holding">Holding (FC 0x03)</option>
              <option value="input">Input (FC 0x04)</option>
            </select>
          </div>
          <div class="field">
            <label for="scan-start">Start Address (Dec)</label>
            <input id="scan-start" class="input mono" type="number" bind:value={scanStart} />
          </div>
          <div class="field">
            <label for="scan-count">Count (1–125)</label>
            <input id="scan-count" class="input mono" type="number" bind:value={scanCount} />
          </div>
        </div>

        <button class="btn primary" onclick={handleModbusScan} disabled={scanLoading}>
          {scanLoading ? 'Scanning...' : 'Run Modbus Scan'}
        </button>

        {#if scanError}
          <p class="c-danger mono" style="margin-top:12px;">{scanError}</p>
        {/if}

        {#if scanResult}
          <div style="margin-top:16px; display:grid; gap:12px;">
            <div class="kpi-meta mono">
              Read {scanResult.count} {scanResult.space} registers from {scanResult.start} (0x{scanResult.start.toString(16).toUpperCase()}) in {scanResult.latency_ms} ms
            </div>
            <pre class="codebox">{scanResult.raw_hex}</pre>
            <div class="table-wrap" style="max-height:320px; overflow-y:auto;">
              <table>
                <thead>
                  <tr>
                    <th>Addr (Dec)</th>
                    <th>Addr (Hex)</th>
                    <th>U16</th>
                    <th>I16</th>
                  </tr>
                </thead>
                <tbody class="mono">
                  {#each Object.entries(scanResult.registers) as [addr, val]}
                    {@const signed = val > 32767 ? val - 65536 : val}
                    <tr>
                      <td>{addr}</td>
                      <td>0x{Number(addr).toString(16).toUpperCase().padStart(4, '0')}</td>
                      <td>{val}</td>
                      <td>{signed}</td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          </div>
        {/if}
      </section>

      <section class="panel">
        <h3 class="panel-title" style="margin-bottom:8px;">Detected Raspberry Pi USB-RS485 / Serial Interfaces</h3>
        {#if serialPorts.length === 0}
          <p class="panel-sub">No physical USB-RS485 adapters detected on this host (using Modbus TCP / simulator transport).</p>
        {:else}
          <div class="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Device Path</th>
                  <th>Persistent /dev/serial/by-id</th>
                  <th>Description</th>
                </tr>
              </thead>
              <tbody class="mono">
                {#each serialPorts as sp}
                  <tr>
                    <td>{sp.path}</td>
                    <td>{sp.persistent_by_id ?? '—'}</td>
                    <td>{sp.description}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      </section>
    {:else if activeTab === 'settings' && config}
      <Settings
        {config}
        {profiles}
        {snap}
        {theme}
        onThemeSelect={selectTheme}
        onConfigUpdated={refreshAuxData}
      />
    {:else}
      <!-- Reached when a tab's data isn't loaded — e.g. Control/Settings
           without a config (admin session missing or config fetch failed).
           Never a blank main area. -->
      <section class="panel">
        <h2 class="panel-title">This Section Isn't Available Right Now</h2>
        <p class="panel-sub">
          {#if edgeAuth && !edgeAuth.authenticated}
            It needs an admin session. Sign in above to unlock settings, control, and configuration — live charts and totals work without signing in.
          {:else}
            Its configuration data didn't load. Reload the page; if it keeps happening, check the daemon is running.
          {/if}
        </p>
        {#if edgeAuth && !edgeAuth.authenticated}
          <button class="btn primary" onclick={() => (showAuthPanel = true)}>
            {edgeAuth.setup_required ? 'Set Up Admin Password' : 'Sign In'}
          </button>
        {/if}
      </section>
    {/if}
  </main>
  {/if}
</div>

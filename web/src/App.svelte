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
    fetchMqttBridge,
    fetchProfiles,
    fetchSerialPorts,
    fetchTotals,
    fmtDuration,
    fmtWatts,
    loginEdgeAdmin,
    logoutEdgeAdmin,
    refreshEdgeAdmin,
    runModbusScan,
    saveConfig,
    setupEdgeAdmin,
    testAlertChannel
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
  let mqttBridgeConf = $state('');
  let serialPorts = $state<Array<{ path: string; persistent_by_id: string | null; description: string }>>([]);
  let saveBanner = $state<string | null>(null);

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

  // Quick alert test state
  let alertKind = $state('ntfy');
  let alertEndpoint = $state('https://ntfy.sh/opensolarpi-alerts');
  let alertToken = $state('');
  let alertStatus = $state<string | null>(null);

  // Local Edge API auth state
  let edgeAuth = $state<EdgeAuthStatus | null>(null);
  let showAuthPanel = $state(false);
  let authPassword = $state('');
  let authBootstrapToken = $state('');
  let authError = $state<string | null>(null);
  let authBusy = $state(false);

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
      if (authRes.status === 'fulfilled') edgeAuth = authRes.value;
      if (tRes.status === 'fulfilled') totals = tRes.value;
      if (pRes.status === 'fulfilled') profiles = pRes.value;

      if (edgeAuth?.authenticated || activeConn.transport === 'relay') {
        const [cRes, bridgeRes, portsRes] = await Promise.allSettled([
          fetchConfig(),
          fetchMqttBridge(),
          fetchSerialPorts()
        ]);
        if (cRes.status === 'fulfilled') config = cRes.value;
        if (bridgeRes.status === 'fulfilled') mqttBridgeConf = bridgeRes.value;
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
      const res = edgeAuth?.setup_required
        ? await setupEdgeAdmin(authPassword, authBootstrapToken)
        : await loginEdgeAdmin(authPassword);
      saveEdgeToken(res.token);
      scheduleEdgeTokenRefresh();
      restartLiveStream();
      authPassword = '';
      authBootstrapToken = '';
      showAuthPanel = false;
      await refreshAuxData();
    } catch (e: any) {
      authError = e?.message ?? 'Authentication failed';
    } finally {
      authBusy = false;
    }
  }

  async function handleEdgeLogout() {
    try {
      await logoutEdgeAdmin();
    } finally {
      stopEdgeTokenRefresh();
      saveEdgeToken(null);
      config = null;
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

  async function handleSaveConfig() {
    if (!config) return;
    try {
      config = await saveConfig(config);
      mqttBridgeConf = await fetchMqttBridge();
      saveBanner = 'Configuration saved to SQLite WAL.';
      setTimeout(() => (saveBanner = null), 3000);
    } catch (e: any) {
      saveBanner = `Save failed: ${e?.message}`;
    }
  }

  async function handleTestAlert() {
    alertStatus = 'Sending test notification...';
    try {
      const res = await testAlertChannel({
        id: 'test',
        name: 'Quick Test',
        kind: alertKind,
        endpoint: alertEndpoint,
        token_or_secret: alertToken || null,
        enabled: true
      });
      alertStatus = res.ok ? 'Notification delivered.' : `Error: ${res.error}`;
    } catch (e: any) {
      alertStatus = `Error: ${e?.message}`;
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
              Enter the bootstrap token from <code class="mono">{edgeAuth.token_file}</code> and set an admin password (8+ chars) to unlock inverter control, config, OTA, and off-grid actuation.
            {:else}
              Sign in with your Edge Admin password or bootstrap token to unlock settings, configuration, OTA updates, and hardware control.
            {/if}
          </div>
        </div>
        <button class="btn sm" onclick={() => (showAuthPanel = false)}>Close</button>
      </div>
      <div style="display:flex; gap:10px; flex-wrap:wrap; align-items:flex-end;">
        {#if edgeAuth.setup_required}
          <div class="field" style="flex:1; min-width:220px;">
            <label for="edge-boot-tok">Bootstrap Token (from Pi)</label>
            <input
              id="edge-boot-tok"
              class="input mono"
              type="password"
              placeholder="osp_admin_..."
              bind:value={authBootstrapToken}
            />
          </div>
        {/if}
        <div class="field" style="flex:1; min-width:220px;">
          <label for="edge-admin-pw">
            {edgeAuth.setup_required ? 'New Admin Password (min 8 chars)' : 'Admin Password or Bootstrap Token'}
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
        <button class="btn primary" onclick={handleEdgeAuthSubmit} disabled={authBusy}>
          {authBusy ? 'Verifying...' : edgeAuth.setup_required ? 'Initialize Admin & Unlock' : 'Sign In'}
        </button>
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
      Config
    </button>
  </nav>

  <main class="main">
    {#if activeTab === 'remote'}
      <RemotePortal
        {config}
        onConfigUpdated={(c) => (config = c)}
        onConnectionSwitched={handleConnectionSwitched}
      />
    {:else if !snap}
      <section class="panel">
        <h2 class="panel-title">Connecting to OpenSolarPi Daemon...</h2>
        <p class="panel-sub">
          Waiting for live 2-second telemetry over WebSocket. Ensure your inverters or virtual Modbus simulators are running, or open <strong>Remote & Sites</strong> to connect via your Relay.
        </p>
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
      {#if saveBanner}
        <div class="panel" style="border-color: var(--battery);">{saveBanner}</div>
      {/if}

      <div class="two-col">
        <!-- Remote Access & Hybrid Tunnel -->
        <section class="panel">
          <div class="panel-header">
            <div>
              <h2 class="panel-title">Remote App Access (Zero Port Forwarding)</h2>
              <div class="panel-sub">Zero solar telemetry stored in cloud — data always stays on your Raspberry Pi</div>
            </div>
          </div>

          <div class="field-grid" style="margin-bottom:12px;">
            <div class="field">
              <label for="remote-mode">Remote Mode</label>
              <select id="remote-mode" class="select" bind:value={config.remote.mode}>
                <option value="local_only">Local LAN Only (Offline)</option>
                <option value="open_relay">OpenSolarPi mTLS Reverse-Tunnel Relay</option>
                <option value="tailscale">Tailscale / Headscale Mesh VPN</option>
                <option value="cloudflare_tunnel">Cloudflare Tunnel (cloudflared)</option>
              </select>
            </div>
            <div class="field">
              <label for="relay-url">Self-Hosted Relay URL</label>
              <input id="relay-url" class="input mono" bind:value={config.remote.relay_url} />
            </div>
          </div>

          <div class="kpi-meta mono" style="margin-bottom:14px;">
            Device Claim Code: <strong>{config.remote.claim_code}</strong> · Installable PWA ready via Safari / Chrome "Add to Home Screen"
          </div>

          <button class="btn primary" onclick={handleSaveConfig}>Save Configuration</button>
        </section>

        <!-- Raspberry Pi System & SD Card Longevity -->
        <section class="panel">
          <div class="panel-header">
            <div>
              <h2 class="panel-title">Raspberry Pi Health & SD-Card Protection</h2>
              <div class="panel-sub">Batched {config.storage_flush_interval_s}s WAL flushes · Volatile logging recommended</div>
            </div>
          </div>
          <div class="table-wrap">
            <table class="mono">
              <tbody>
                <tr><td>Hostname / Arch</td><td>{snap.system.hostname} ({snap.system.arch})</td></tr>
                <tr><td>RAM Usage</td><td>{snap.system.ram_used_mb} / {snap.system.ram_total_mb} MB</td></tr>
                <tr><td>CPU Temp / Load</td><td>{snap.system.cpu_temp_c ?? '—'}°C · {snap.system.load_avg_1m.toFixed(2)}</td></tr>
                <tr><td>SD Writes Recorded</td><td>{snap.system.sd_writes_mb_total} MB</td></tr>
                <tr><td>Uptime</td><td>{Math.floor(snap.system.uptime_seconds / 3600)}h {Math.floor((snap.system.uptime_seconds % 3600) / 60)}m</td></tr>
              </tbody>
            </table>
          </div>
        </section>
      </div>

      <div class="two-col">
        <!-- MQTT & Home Assistant Auto-Discovery -->
        <section class="panel">
          <div class="panel-header">
            <div>
              <h2 class="panel-title">MQTT & Home Assistant Auto-Discovery</h2>
              <div class="panel-sub">Embedded Mosquitto broker or paste bridge config into existing HA Mosquitto</div>
            </div>
            <span class="status-chip">
              <span class="status-dot" class:live={snap.system.mqtt_connected}></span>
              {snap.system.mqtt_connected ? 'Broker Connected' : 'Disabled / Standby'}
            </span>
          </div>

          <div class="field-grid" style="margin-bottom:12px;">
            <div class="field">
              <label for="mqtt-host">Broker Host</label>
              <input id="mqtt-host" class="input mono" bind:value={config.mqtt.host} />
            </div>
            <div class="field">
              <label for="mqtt-prefix">Topic Prefix</label>
              <input id="mqtt-prefix" class="input mono" bind:value={config.mqtt.topic_prefix} />
            </div>
          </div>

          <div style="display:flex; gap:16px; margin-bottom:12px; font-size:13px; flex-wrap:wrap;">
            <label><input type="checkbox" bind:checked={config.mqtt.enabled} /> Enable MQTT</label>
            <label><input type="checkbox" bind:checked={config.mqtt.ha_discovery} /> HA Discovery</label>
            <label><input type="checkbox" bind:checked={config.mqtt.allow_setting_writes} /> Allow /set Writes</label>
          </div>

          <pre class="codebox">{mqttBridgeConf}</pre>
        </section>

        <!-- Self-Hosted Alert Channels -->
        <section class="panel">
          <div class="panel-header">
            <div>
              <h2 class="panel-title">Self-Hosted Alerts (Zero Cloud)</h2>
              <div class="panel-sub">Verify ntfy, Gotify, Telegram, Discord, or custom webhook directly from the Pi</div>
            </div>
          </div>

          <div class="field-grid" style="margin-bottom:12px;">
            <div class="field">
              <label for="alert-kind">Channel Type</label>
              <select id="alert-kind" class="select" bind:value={alertKind}>
                <option value="ntfy">ntfy</option>
                <option value="gotify">Gotify</option>
                <option value="telegram">Telegram Bot</option>
                <option value="discord">Discord Webhook</option>
                <option value="webhook">Generic Webhook</option>
              </select>
            </div>
            <div class="field">
              <label for="alert-url">Endpoint URL</label>
              <input id="alert-url" class="input mono" bind:value={alertEndpoint} />
            </div>
            <div class="field">
              <label for="alert-tok">Token / Chat ID (Optional)</label>
              <input id="alert-tok" class="input mono" bind:value={alertToken} />
            </div>
          </div>

          <button class="btn" onclick={handleTestAlert}>Send Test Alert</button>
          {#if alertStatus}
            <p class="kpi-meta mono" style="margin-top:10px;">{alertStatus}</p>
          {/if}
        </section>
      </div>

      <!-- Loaded YAML Device Profiles -->
      <section class="panel">
        <div class="panel-header">
          <div>
            <h2 class="panel-title">Loaded Declarative YAML Hardware Profiles</h2>
            <div class="panel-sub">Drop custom YAML files into /data/profiles/ to add new inverters without recompiling</div>
          </div>
        </div>
        <div class="table-wrap">
          <table>
            <thead>
              <tr>
                <th>Profile ID</th>
                <th>Vendor</th>
                <th>Model</th>
                <th>Kind</th>
                <th>Wiring Notes</th>
              </tr>
            </thead>
            <tbody>
              {#each profiles as prof}
                <tr>
                  <td class="mono">{prof.id}</td>
                  <td>{prof.vendor}</td>
                  <td>{prof.model}</td>
                  <td class="mono">{prof.kind}</td>
                  <td style="font-size:12px; color:var(--text-muted);">{prof.wiring_notes}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </section>
    {/if}
  </main>
  {/if}
</div>

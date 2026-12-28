<script lang="ts">
  import {
    onMount,
    onDestroy,
    type Component
  } from 'svelte';
  import { createKeyedRequestGate } from './lib/requestGate';
  import {
    playUiSound,
    playAlertSound,
    setLcarsActive
  } from './lib/sounds';
  import {
    PHONE_PAGES,
    isView,
    type AuxScope,
    type PhonePage,
    type SettingsSection,
    type View
  } from './lib/mobileNav';
  import {
    applyTheme,
    getTheme,
    resolveInitialTheme
  } from './lib/themes';
  import TitleBarVoice from './lib/components/TitleBarVoice.svelte';
  import * as appDerived from './lib/appDerived';
  import { createSwipeHandlers } from './lib/appSwipe';
  import Sidebar from './lib/app/Sidebar.svelte';
  import Topbar from './lib/app/Topbar.svelte';
  import AuthPanel from './lib/app/AuthPanel.svelte';
  import StatusStrip from './lib/app/StatusStrip.svelte';
  import Overview from './lib/app/Overview.svelte';
  import MainViews from './lib/app/MainViews.svelte';
  import MobileNav from './lib/app/MobileNav.svelte';
  import {
    getActiveConnection,
    loadEdgeToken,
    saveEdgeToken
  } from './lib/connection';
  import {
    connectLiveStream,
    fetchAlertEvents,
    resolveAlertEvent,
    fetchConfig,
    fetchEdgeAuthStatus,
    fetchHistory,
    fetchOffGridStatus,
    fetchProfiles,
    fetchSysStatus,
    fetchTotals,
    loginEdgeAdmin,
    loginLocal,
    setLocalPassword,
    logoutEdgeAdmin,
    refreshEdgeAdmin,
    sendAgsCommand,
    sendLoadOverride,
    setupEdgeAdmin
  } from './lib/api';
  import type {
    ActiveConnectionInfo,
    AlertEventRecord,
    ApplianceSystemStatus,
    AppConfig,
    DeviceProfileSummary,
    EdgeAuthStatus,
    HistoryPoint,
    OffGridDashboardResponse,
    SiteSnapshot,
    TotalsResponse
  } from './lib/types';

  // Six views: the mockup's Overview / Energy / Devices / Controls,
  // plus Alerts and Settings as the System group. The old 11 tabs live
  // on as sections inside these views — nothing was deleted. Chat is
  // not a view any more: the offline voice listener lives in the
  // title bar (TitleBarVoice) on every page.

  // Kiosk mode (?kiosk=1): glanceable Victron-style power-flow screen for
  // the Pi touchscreen / native app. Same live data, read-only, no nav.
  const kioskMode =
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('kiosk') === '1';

  // Phase 1 first-boot routes (also reachable as ?setup=1 / ?wizard=1 /
  // ?tailnet=1, which is how the screens link to each other and how the
  // vite preview serves them without SPA-fallback rewrites).
  const params = typeof window !== 'undefined' ? new URLSearchParams(window.location.search) : null;
  const pathname = typeof window !== 'undefined' ? window.location.pathname : '';
  const setupRoute = pathname === '/setup' || params?.get('setup') === '1';
  const wizardRoute = pathname === '/wizard' || params?.get('wizard') === '1';
  const tailnetRoute = pathname === '/tailnet' || params?.get('tailnet') === '1';

  // Deep link into a view (?view=devices etc.) — used by the setup
  // wizard's "View it in Devices" link after a device is confirmed.
  const initialView: View = ((): View => {
    const v = params?.get('view');
    return isView(v) ? v : 'overview';
  })();

  // Phase 1.4: every view except the Overview home screen is a lazy
  // chunk, loaded on first navigation (or at boot for a deep-linked
  // view / first-boot route / kiosk). The Pi kiosk's first paint no
  // longer parses Settings, the setup wizard, uPlot, etc.
  type LazyComp = Component<any>;
  let EnergyView = $state.raw<LazyComp | null>(null);
  let DevicesView = $state.raw<LazyComp | null>(null);
  let ControlsView = $state.raw<LazyComp | null>(null);
  let Settings = $state.raw<LazyComp | null>(null);
  let RemotePortal = $state.raw<LazyComp | null>(null);
  let EcosystemAndSystem = $state.raw<LazyComp | null>(null);
  let SetupScreen = $state.raw<LazyComp | null>(null);
  let SetupWizard = $state.raw<LazyComp | null>(null);
  let TailnetScreen = $state.raw<LazyComp | null>(null);
  let KioskFlow = $state.raw<LazyComp | null>(null);
  let UplotChart = $state.raw<LazyComp | null>(null);
  let MockupFlow = $state.raw<LazyComp | null>(null);
  let TotpSetup = $state.raw<LazyComp | null>(null);
  const lazyStarted = new Set<string>();
  function loadLazy(key: string, loader: () => Promise<{ default: LazyComp }>, assign: (c: LazyComp) => void) {
    if (lazyStarted.has(key)) return;
    lazyStarted.add(key);
    loader()
      .then((m) => assign(m.default))
      .catch(() => lazyStarted.delete(key));
  }
  function ensureViewLoaded(view: View, section?: SettingsSection) {
    if (view === 'energy')
      loadLazy('energy', () => import('./lib/components/EnergyView.svelte'), (c) => (EnergyView = c));
    if (view === 'devices')
      loadLazy('devices', () => import('./lib/components/DevicesView.svelte'), (c) => (DevicesView = c));
    if (view === 'controls')
      loadLazy('controls', () => import('./lib/components/ControlsView.svelte'), (c) => (ControlsView = c));
    if (view === 'overview')
      loadLazy('uplot', () => import('./lib/components/UplotChart.svelte'), (c) => (UplotChart = c));
    if (view === 'settings') {
      const sec = section ?? settingsSection;
      if (sec === 'remote')
        loadLazy('remote', () => import('./lib/components/RemotePortal.svelte'), (c) => (RemotePortal = c));
      else if (sec === 'ecosystem')
        loadLazy('ecosystem', () => import('./lib/components/EcosystemAndSystem.svelte'), (c) => (EcosystemAndSystem = c));
      else if (sec === 'settings')
        loadLazy('settings', () => import('./lib/components/Settings.svelte'), (c) => (Settings = c));
    }
  }

  let activeView = $state<View>(initialView);
  let settingsSection = $state<SettingsSection>('settings');
  let activeConn = $state.raw<ActiveConnectionInfo>(getActiveConnection());
  // Active display theme (a theme plugin from web/src/lib/themes).
  // Applied to <html> + persisted in localStorage by applyTheme().
  let theme = $state(resolveInitialTheme());
  // Mockup layout variant: the Mockup / Mockup Dark themes replicate the
  // GUI mockup's exact layout (shell, topbar, Overview order, flow, gaps)
  // on top of the new sidebar shell; every other theme keeps the sidebar
  // layout with the app's own topbar and SVG flow. Colours come from the
  // theme plugin either way — this only switches layout.
  const isMockupLayout = $derived(theme.id === 'mockup' || theme.id === 'mockup-dark');
  let wsConnected = $state(false);
  let snap = $state.raw<SiteSnapshot | null>(null);
  let historyPoints = $state.raw<HistoryPoint[]>([]);
  let historyHours = $state(6);
  let totals = $state.raw<TotalsResponse | null>(null);
  // config is deep $state, NOT raw: child editors (TotalsAndForecast,
  // TariffEditor, PowerManagement, RemotePortal) mutate it in place
  // and rely on reactivity. snap/historyPoints stay raw (replaced
  // wholesale, high churn).
  let config = $state<AppConfig | null>(null);
  let profiles = $state.raw<DeviceProfileSummary[]>([]);
  let offgrid = $state.raw<OffGridDashboardResponse | null>(null);
  let sysStatus = $state.raw<ApplianceSystemStatus | null>(null);
  let alertEvents = $state.raw<AlertEventRecord[] | null>(null);
  // Overview chart range under the Mockup layout: the mockup's 24 h / 7 d
  // segmented control. Other themes keep the 1/6/12/24 H buttons.
  let overviewRange = $state<'24h' | '7d'>('24h');

  // Overview phone pages: Flow / Battery / System / Log — tab menu +
  // Prev/Next + swipe (see lib/mobileNav.ts). On desktop the wrappers
  // are display:contents, so all four pages show stacked as before.
  let phonePage = $state<PhonePage>('flow');
  // Mobile hamburger drawer (≤900px): the full desktop menu plus the
  // lock / notifications / admin rows that leave the title bar.
  let menuOpen = $state(false);
  function setPhonePage(page: PhonePage) {
    if (!PHONE_PAGES.includes(page)) return;
    phonePage = page;
    if (window.matchMedia('(max-width: 900px)').matches) {
      window.scrollTo({ top: 0, behavior: 'smooth' });
    }
  }

  // Generator Start/Stop from the home screen (mockup flow controls):
  // the same real AGS command as Controls, with the same confirm.
  let flowGenBusy = $state(false);
  let flowGenMsg = $state<string | null>(null);
  const genRunning = $derived(
    offgrid?.ags.state === 'running' ||
      (snap ? snap.totals.generator_power_w > 20 : false)
  );
  async function handleFlowGenToggle() {
    if (flowGenBusy) return;
    const cmd = genRunning ? 'stop' : 'start';
    if (cmd === 'start' && !window.confirm('Start the generator now? This fires the AGS relay.'))
      return;
    flowGenBusy = true;
    flowGenMsg = null;
    try {
      const res = await sendAgsCommand(cmd);
      flowGenMsg = res.message;
      const og = await fetchOffGridStatus().catch(() => null);
      if (og) offgrid = og;
    } catch (e: any) {
      flowGenMsg = `AGS ${cmd} failed: ${e?.message ?? String(e)}`;
    } finally {
      flowGenBusy = false;
    }
  }

  // Live clock (topbar) + "updated Xs ago" ticker.
  let now = $state(Date.now());
  let clockTimer: ReturnType<typeof setInterval> | null = null;

  // Acknowledge resolves the alert server-side (Phase 3 #21: POST
  // /api/v1/alerts/events/:id/resolve, one-way + idempotent). The
  // resolved flag drives the list; nothing is dismissed locally.
  async function resolveAlert(id: number) {
    try {
      await resolveAlertEvent(id);
      alertEvents = (alertEvents ?? []).map((e) => (e.id === id ? { ...e, resolved: true } : e));
      playUiSound('blip');
    } catch {
      // Leave the row unresolved so the user can retry — never fake it.
    }
  }

  // Local Edge API auth state
  let edgeAuth = $state.raw<EdgeAuthStatus | null>(null);
  let showAuthPanel = $state(false);
  let authEmail = $state('');
  let authPassword = $state('');
  /** One-time prompt after first Google sign-in: set offline password. */
  let showSetLocalPassword = $state(false);
  let authPasswordConfirm = $state('');
  let authError = $state<string | null>(null);
  let authBusy = $state(false);
  /** Shown after a sign-in that spent a recovery code, until dismissed. */
  let recoveryNotice = $state<string | null>(null);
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
    // A paired-device token is durable — nothing to refresh, and the
    // refresh endpoint would trade it for a 1h session.
    if (loadEdgeToken()?.startsWith('osp_dev_')) return;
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
        await refreshAuxData('all', true);
      }
    }, 45 * 60 * 1000);
  }

  function selectTheme(id: string) {
    theme = getTheme(id);
    applyTheme(theme);
    setLcarsActive(theme.id === 'lcars');
    playUiSound('blip');
    // Entering the Mockup layout wants the mockup's 24 h Overview chart.
    if (id === 'mockup' || id === 'mockup-dark')
      loadLazy('mockup', () => import('./lib/components/MockupFlow.svelte'), (c) => (MockupFlow = c));
    if ((id === 'mockup' || id === 'mockup-dark') && historyHours !== 24 && historyHours !== 168) {
      overviewRange = '24h';
      loadHistory(24);
    }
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
    const gridOut = inv ? inv.grid_present === false : false;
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

  // View navigation with a view-change chirp (a user gesture, so the
  // AudioContext may start here). Preserves each view's refresh behaviour.
  function goView(view: View, section?: SettingsSection) {
    activeView = view;
    if (view === 'settings' && section) settingsSection = section;
    menuOpen = false;
    playUiSound('view');
    ensureViewLoaded(view, section);
    if (view === 'energy') loadHistory(historyHours);
    if (view === 'overview' && isMockupLayout) loadHistory(overviewRange === '7d' ? 168 : 24);
    refreshAuxData(view);
  }
  function selectSettingsSection(section: SettingsSection) {
    settingsSection = section;
    ensureViewLoaded('settings', section);
  }

  /** Child views navigate through this one callback (Devices/Controls). */
  function navigate(view: 'energy' | 'devices' | 'controls' | 'alerts' | 'settings', detail?: string) {
    if (view === 'settings') {
      goView('settings', (detail as SettingsSection) || 'settings');
    } else {
      goView(view);
    }
  }

  let historyInFlight: { hours: number; promise: Promise<void> } | null = null;
  async function loadHistory(hours: number) {
    historyHours = hours;
    if (historyInFlight?.hours === hours) return historyInFlight.promise;
    const promise = fetchHistory(hours)
      .then((pts) => {
        historyPoints = pts;
      })
      .catch(() => {
        // keep existing
      })
      .finally(() => {
        if (historyInFlight?.promise === promise) historyInFlight = null;
      });
    historyInFlight = { hours, promise };
    return promise;
  }

  async function loadOverviewRange(range: '24h' | '7d') {
    overviewRange = range;
    await loadHistory(range === '7d' ? 168 : 24);
  }

  // Auxiliary REST data, scoped to what the destination view reads
  // and gated (coalesced + 10 s TTL) so opening Settings no longer
  // fires 13 requests: App fetches auth/config/profiles/sys (4) and
  // Settings itself fetches nothing for its default System group —
  // the rest load lazily per group. Forced runs (auth change, save,
  // connection switch) bypass the TTL.
  // Per-resource gates: each resource has its own 10 s TTL, so a
  // view that skips profiles/sys cannot stamp a shared timestamp
  // and suppress the next view's never-fetched resources.
  type AuxResource = 'auth' | 'totals' | 'profiles' | 'config' | 'offgrid' | 'sys' | 'alerts';
  const auxGates = createKeyedRequestGate<AuxResource>(10_000);
  async function refreshAuxData(scope: AuxScope = 'all', force = false) {
    if (setupRoute || wizardRoute || tailnetRoute) return;
    const want: Record<AuxResource, boolean> = {
      auth: true,
      totals: scope === 'all' || scope === 'overview' || scope === 'energy',
      profiles: scope === 'all' || scope === 'devices' || scope === 'settings',
      config: scope !== 'alerts',
      offgrid:
        scope === 'all' || scope === 'overview' || scope === 'devices' || scope === 'controls',
      sys: scope === 'all' || scope === 'devices' || scope === 'settings',
      alerts: scope === 'all' || scope === 'overview' || scope === 'alerts'
    };
    // A failed fetch resolves undefined (same as a TTL skip): the
    // previous value stands and the resource's TTL still stamps, so
    // a down daemon is not hammered on every navigation.
    const fetchOrSkip = <T,>(resource: AuxResource, fn: () => Promise<T>) =>
      want[resource]
        ? auxGates.run(resource, () => fn().catch(() => undefined), { force })
        : Promise.resolve(undefined);
    // Auth, totals and profiles need no session; fetch in parallel.
    const [authRes, totalsRes, profilesRes] = await Promise.all([
      fetchOrSkip('auth', fetchEdgeAuthStatus),
      fetchOrSkip('totals', fetchTotals),
      fetchOrSkip('profiles', fetchProfiles)
    ]);
    if (authRes !== undefined) edgeAuth = authRes;
    if (totalsRes !== undefined) totals = totalsRes;
    if (profilesRes !== undefined) profiles = profilesRes;

    if (edgeAuth?.authenticated) {
      const [configRes, offgridRes, sysRes, alertsRes] = await Promise.all([
        fetchOrSkip('config', fetchConfig),
        fetchOrSkip('offgrid', fetchOffGridStatus),
        fetchOrSkip('sys', fetchSysStatus),
        fetchOrSkip('alerts', fetchAlertEvents)
      ]);
      if (configRes !== undefined) config = configRes;
      if (offgridRes !== undefined) offgrid = offgridRes;
      if (sysRes !== undefined) sysStatus = sysRes;
      if (alertsRes !== undefined) alertEvents = alertsRes;
    } else if (authRes !== undefined) {
      // Fresh auth status says signed out: drop admin-only data and
      // forget those resources' TTLs so the next sign-in refetches.
      config = null;
      offgrid = null;
      sysStatus = null;
      alertEvents = null;
      for (const resource of ['config', 'offgrid', 'sys', 'alerts'] as const)
        auxGates.invalidate(resource);
    }
  }

  async function handleEdgeAuthSubmit() {
    authBusy = true;
    authError = null;
    try {
      if (edgeAuth?.setup_required || showSetLocalPassword) {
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
      const res = showSetLocalPassword
        ? await setLocalPassword(authPassword)
        : edgeAuth?.setup_required && !authEmail.trim()
          ? await setupEdgeAdmin(authPassword)
          : authEmail.trim()
            ? await loginLocal(authEmail.trim(), authPassword, authTotpCode || undefined)
            : await loginEdgeAdmin(authPassword, authTotpCode || undefined);
      saveEdgeToken(res.token);
      scheduleEdgeTokenRefresh();
      restartLiveStream();
      authPassword = '';
      authPasswordConfirm = '';
      authTotpCode = '';
      authTotpRequired = false;
      if (
        'used_recovery_code' in res &&
        'recovery_codes_remaining' in res &&
        res.used_recovery_code
      ) {
        // A single-use recovery code was just spent — say so plainly, with
        // the count, so the admin regenerates a set before running out.
        recoveryNotice = `Signed in with a recovery code — ${res.recovery_codes_remaining ?? 0} unused left. Generate a fresh set in Settings → Security.`;
      }
      if (showSetLocalPassword) {
        showSetLocalPassword = false;
        showAuthPanel = false;
      } else if (edgeAuth?.setup_required && !authEmail.trim()) {
        // First boot done — offer the optional authenticator step in the
        // same panel instead of closing it; Skip finishes setup.
        showFirstBootTotp = true;
        loadLazy('totp', () => import('./lib/components/TotpSetup.svelte'), (c) => (TotpSetup = c));
      } else {
        showAuthPanel = false;
      }
      await refreshAuxData('all', true);
    } catch (e: any) {
      if (e?.totpRequired) {
        authTotpRequired = true;
        authError = 'Two-factor sign-in is on — enter the 6-digit code from your authenticator app, or a recovery code (XXXX-XXXX-XXXX) if the app is lost.';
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
    refreshAuxData('all', true);
  }

  async function handleEdgeLogout() {
    try {
      await logoutEdgeAdmin();
    } finally {
      stopEdgeTokenRefresh();
      saveEdgeToken(null);
      config = null;
      offgrid = null;
      sysStatus = null;
      alertEvents = null;
      showFirstBootTotp = false;
      authTotpCode = '';
      authTotpRequired = false;
      restartLiveStream();
      await refreshAuxData('all', true);
    }
  }

  async function handleLoadOverride(
    kind: 'shed' | 'dump',
    id: string,
    mode: 'shed' | 'restore' | 'force_on' | 'force_off' | 'auto'
  ) {
    try {
      await sendLoadOverride({ kind, id, mode });
      const og = await fetchOffGridStatus().catch(() => null);
      if (og) offgrid = og;
    } catch (e: any) {
      // Surface the failure in the Overview mini-card via a transient note.
      loadOverrideError = e?.message ?? String(e);
      setTimeout(() => (loadOverrideError = null), 5000);
    }
  }
  let loadOverrideError = $state<string | null>(null);

  let streamWanted = false;
  function restartLiveStream() {
    streamWanted = true;
    stopStream?.();
    stopStream = null;
    // Hidden tab / screen-off kiosk: no snapshot churn until visible.
    if (typeof document !== 'undefined' && document.hidden) return;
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
    auxGates.invalidate();
    restartLiveStream();
    loadHistory(historyHours);
    refreshAuxData('all', true);
  }

  onMount(() => {
    // Google sign-in returns here: session token in the URL fragment
    // (never sent to a server), flags in the query. Store + strip both.
    const hash = new URLSearchParams(location.hash.replace(/^#/, ''));
    const googleToken = hash.get('osp_token');
    const params = new URLSearchParams(location.search);
    if (googleToken) saveEdgeToken(googleToken);
    if (params.get('set_local_password') === '1') showSetLocalPassword = true;
    if (params.get('auth_error')) {
      authError = params.get('auth_error');
      showAuthPanel = true;
    }
    if (googleToken || params.has('auth') || params.has('auth_error')) {
      history.replaceState(null, '', location.pathname);
    }
    applyTheme(theme);
    document.addEventListener('visibilitychange', onVisibilityChange);
    if (setupRoute || wizardRoute || tailnetRoute) {
      // First-boot screens poll their own endpoints; the dashboard
      // stream/history/aux/clock would be pure waste behind them.
      if (setupRoute)
        loadLazy('setup', () => import('./lib/components/SetupScreen.svelte'), (c) => (SetupScreen = c));
      if (wizardRoute)
        loadLazy('wizard', () => import('./lib/components/SetupWizard.svelte'), (c) => (SetupWizard = c));
      if (tailnetRoute)
        loadLazy('tailnet', () => import('./lib/components/TailnetScreen.svelte'), (c) => (TailnetScreen = c));
      return;
    }
    scheduleEdgeTokenRefresh();
    restartLiveStream();
    if (kioskMode) {
      // Kiosk reads the live stream (KioskFlow history fallback when
      // logged out) — no aux batch, no 6 h history, no 1 Hz clock.
      loadLazy('kiosk', () => import('./lib/components/KioskFlow.svelte'), (c) => (KioskFlow = c));
      return;
    }
    ensureViewLoaded(initialView);
    if (isMockupLayout)
      loadLazy('mockup', () => import('./lib/components/MockupFlow.svelte'), (c) => (MockupFlow = c));
    if (initialView === 'overview' || initialView === 'energy')
      loadHistory(isMockupLayout ? 24 : 6);
    refreshAuxData(initialView);
    clockTimer = setInterval(() => {
      if (!document.hidden) now = Date.now();
    }, 1000);
    document.addEventListener('touchstart', onTouchStart, { passive: true });
    document.addEventListener('touchend', onTouchEnd, { passive: true });
    document.addEventListener('keydown', onKeydown);
  });

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') menuOpen = false;
  }

  function onVisibilityChange() {
    document.documentElement.classList.toggle('osp-hidden', document.hidden);
    if (document.hidden) {
      stopStream?.();
      stopStream = null;
    } else {
      now = Date.now();
      if (streamWanted && !stopStream) restartLiveStream();
      if (!kioskMode && !setupRoute && !wizardRoute && !tailnetRoute)
        refreshAuxData(activeView);
    }
  }

  onDestroy(() => {
    stopEdgeTokenRefresh();
    stopStream?.();
    if (clockTimer) clearInterval(clockTimer);
    document.removeEventListener('visibilitychange', onVisibilityChange);
    document.removeEventListener('touchstart', onTouchStart);
    document.removeEventListener('touchend', onTouchEnd);
    document.removeEventListener('keydown', onKeydown);
  });

  // Phone swipe (≤900px, every theme): inside Overview a swipe moves
  // between its four pages; on the other main views it moves between
  // Overview / Energy / Devices / Controls. Swipes starting on a
  // slider, switch, form field or the chart are left alone, as are
  // swipes while the hamburger drawer is open.
  const { onTouchStart, onTouchEnd } = createSwipeHandlers({
    isMenuOpen: () => menuOpen,
    getActiveView: () => activeView,
    getPhonePage: () => phonePage,
    setPhonePage,
    goView
  });

  // --- Derived Overview data (real hardware: RX-12K + RX-LFP48100
  // packs). Pure helpers live in lib/appDerived.ts (Phase 2.2). ---
  const primaryInv = $derived(appDerived.primaryInverter(snap));
  const packCount = $derived(appDerived.packCount(snap));
  const bankCapacityKwh = $derived(appDerived.bankCapacityKwh(snap, config));
  const siteName = $derived(appDerived.siteName(snap, config, activeConn));
  const hardwareLine = $derived(
    appDerived.hardwareLine(snap, primaryInv, packCount, bankCapacityKwh)
  );
  const lanHost = $derived(appDerived.lanHost(activeConn));
  const updatedSecs = $derived(appDerived.updatedSecs(snap, now));
  const clockTime = $derived(appDerived.clockTime(now));
  const clockDate = $derived(appDerived.clockDate(now));
  const arrayKwp = $derived(appDerived.arrayKwp(config));
  // Alerts: persisted events first; if none, derive live conditions so a
  // real problem still surfaces in the strip.
  const unresolvedEvents = $derived(appDerived.unresolvedEvents(alertEvents));
  const alertCount = $derived(unresolvedEvents.length);
  let alertFilter = $state<'all' | 'unresolved'>('all');
  const visibleAlertEvents = $derived(
    appDerived.visibleAlertEvents(alertEvents, unresolvedEvents, alertFilter)
  );
  const derivedAlert = $derived(appDerived.derivedAlert(snap, unresolvedEvents, primaryInv));
  const topAlert = $derived(appDerived.topAlert(unresolvedEvents, derivedAlert));
  // The stored event behind the strip alert, if any — derived live
  // conditions (low SOC, grid outage, inverter fault) have no event row
  // and therefore nothing to resolve server-side.
  const topAlertEventId = $derived(
    unresolvedEvents.length > 0 ? unresolvedEvents[0].id : null
  );
  const todayStr = $derived(appDerived.todayStr(now));
  const todayRow = $derived(appDerived.todayRow(totals, todayStr));
  const yesterdayRow = $derived(appDerived.yesterdayRow(totals, todayStr));
  const solarDeltaPct = $derived(appDerived.solarDeltaPct(todayRow, yesterdayRow));
  const peakSolar = $derived(appDerived.peakSolar(historyPoints));
  const selfSufficiencyToday = $derived(appDerived.selfSufficiencyToday(snap));
  const battState = $derived(appDerived.battState(snap));
  const battFoot = $derived(appDerived.battFoot(snap));
  const genState = $derived(appDerived.genState(offgrid));
  const fuelPct = $derived(appDerived.fuelPct(offgrid));
  const stripState = $derived(appDerived.stripState(snap, genRunning));
  const storedTodayKwh = $derived(appDerived.storedTodayKwh(snap));
  const ringCircumference = appDerived.RING_CIRCUMFERENCE;
  const ringOffset = $derived(appDerived.ringOffset(snap));
  const fmtUptime = appDerived.fmtUptime;
  const fmtEventTime = appDerived.fmtEventTime;
</script>

<div class="shell" class:mockup-layout={isMockupLayout}>
  {#if setupRoute}
    {#if SetupScreen}<SetupScreen />{:else}<p class="panel-sub" style="padding:24px;">Loading setup…</p>{/if}
  {:else if wizardRoute}
    {#if SetupWizard}<SetupWizard />{:else}<p class="panel-sub" style="padding:24px;">Loading setup…</p>{/if}
  {:else if tailnetRoute}
    {#if TailnetScreen}<TailnetScreen />{:else}<p class="panel-sub" style="padding:24px;">Loading…</p>{/if}
  {:else if kioskMode}
    {#if KioskFlow}<KioskFlow
      snap={snap}
      themeId={theme.id}
      onSelectTheme={selectTheme}
      onExit={() => {
        const url = new URL(window.location.href);
        url.searchParams.delete('kiosk');
        window.location.href = url.toString();
      }}
    />{:else}<p class="panel-sub" style="padding:24px;">Loading kiosk…</p>{/if}
  {:else}
  <Sidebar
    bind:activeView {alertCount} {fmtUptime} {goView} {isMockupLayout} bind:snap bind:wsConnected
  />
  <!-- ============ MAIN COLUMN ============ -->
  <div class="content-col">
    <Topbar
      bind:activeConn {alertCount} {bankCapacityKwh} {clockDate} {clockTime} bind:edgeAuth {goView}
      {handleEdgeLogout} {hardwareLine} {isMockupLayout} {lanHost} bind:showAuthPanel {siteName}
      bind:snap bind:theme bind:wsConnected
    />
    <main class="main" class:alerts-main={activeView === 'alerts'}>
      <AuthPanel
        bind:TotpSetup bind:activeConn bind:authBusy bind:authEmail bind:authError
        bind:authPassword bind:authPasswordConfirm bind:authTotpCode bind:edgeAuth
        {handleEdgeAuthSubmit} {handleFirstBootTotpDone} bind:recoveryNotice bind:showAuthPanel
        bind:showFirstBootTotp bind:showSetLocalPassword
      />
      <StatusStrip
        {clockTime} {goView} {isMockupLayout} {resolveAlert} bind:snap {stripState} {topAlert}
        {topAlertEventId} {updatedSecs} bind:wsConnected
      />
      {#if activeView === 'overview' && snap}
        <Overview
          bind:MockupFlow bind:UplotChart bind:alertEvents {arrayKwp} {bankCapacityKwh} {battFoot}
          {battState} bind:config bind:flowGenBusy bind:flowGenMsg {fmtEventTime} {fuelPct}
          {genState} {goView} {handleFlowGenToggle} {handleLoadOverride} {hardwareLine}
          bind:historyHours bind:historyPoints {isMockupLayout} {loadHistory}
          bind:loadOverrideError {loadOverviewRange} bind:now bind:offgrid bind:overviewRange
          {packCount} {peakSolar} bind:phonePage {primaryInv} {resolveAlert} {ringCircumference}
          {ringOffset} {selfSufficiencyToday} {setPhonePage} bind:snap {solarDeltaPct}
          {storedTodayKwh} bind:theme {topAlert} {topAlertEventId} {updatedSecs} bind:wsConnected
        />
      {:else}
        <MainViews
          bind:ControlsView bind:DevicesView bind:EcosystemAndSystem bind:EnergyView
          bind:RemotePortal bind:Settings bind:activeConn bind:activeView {alertCount}
          bind:alertEvents bind:alertFilter bind:config bind:edgeAuth {fmtEventTime}
          {handleConnectionSwitched} bind:historyHours bind:historyPoints {loadHistory} {navigate}
          bind:offgrid bind:profiles {refreshAuxData} {resolveAlert} {selectSettingsSection}
          {selectTheme} bind:settingsSection bind:showAuthPanel bind:snap bind:sysStatus bind:theme
          bind:totals {visibleAlertEvents}
        />
      {/if}
    </main>
  </div>
  <MobileNav
    bind:activeConn bind:activeView {alertCount} bind:edgeAuth {goView} {handleEdgeLogout}
    {lanHost} bind:menuOpen bind:showAuthPanel {siteName} bind:snap bind:theme bind:wsConnected
  />
  {/if}
</div>

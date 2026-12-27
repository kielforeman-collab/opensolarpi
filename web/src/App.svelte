<script lang="ts">
  import { onMount, onDestroy, type Component } from 'svelte';
  import PowerFlow from './lib/components/PowerFlow.svelte';
  import SoundToggle from './lib/components/SoundToggle.svelte';
  import { createRequestGate } from './lib/requestGate';
  import { playUiSound, playAlertSound, setLcarsActive } from './lib/sounds';
  import {
    MENU_GROUPS,
    PHONE_LABELS,
    PHONE_PAGES,
    VIEW_LABELS,
    isView,
    stepMainView,
    stepPhonePage,
    swipeStep,
    type PhonePage,
    type View
  } from './lib/mobileNav';
  import { applyTheme, getTheme, resolveInitialTheme } from './lib/themes';
  import TitleBarVoice from './lib/components/TitleBarVoice.svelte';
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
    fmtDuration,
    fmtWatts,
    enableEdgeTotp,
    loginEdgeAdmin,
    loginLocal,
    setLocalPassword,
    logoutEdgeAdmin,
    refreshEdgeAdmin,
    sendAgsCommand,
    sendLoadOverride,
    setupEdgeAdmin,
    setupEdgeTotp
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
  type SettingsSection = 'settings' | 'remote' | 'ecosystem' | 'kiosk';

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
  let config = $state.raw<AppConfig | null>(null);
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
  const auxGate = createRequestGate(10_000);
  type AuxScope = View | 'all';
  async function refreshAuxData(scope: AuxScope = 'all', force = false) {
    if (setupRoute || wizardRoute || tailnetRoute) return;
    await auxGate.run(
      async () => {
        const want = {
          totals: scope === 'all' || scope === 'overview' || scope === 'energy',
          profiles: scope === 'all' || scope === 'devices' || scope === 'settings',
          config:
            scope === 'all' || scope !== 'alerts',
          offgrid: scope === 'all' || scope === 'overview' || scope === 'devices' || scope === 'controls',
          sys: scope === 'all' || scope === 'devices' || scope === 'settings',
          alerts: scope === 'all' || scope === 'overview' || scope === 'alerts'
        };
        try {
          const [authRes, tRes, pRes] = await Promise.allSettled([
            fetchEdgeAuthStatus(),
            want.totals ? fetchTotals() : Promise.reject(new Error('skip')),
            want.profiles ? fetchProfiles() : Promise.reject(new Error('skip'))
          ]);
          if (authRes.status === 'fulfilled') edgeAuth = authRes.value;
          if (tRes.status === 'fulfilled') totals = tRes.value;
          if (pRes.status === 'fulfilled') profiles = pRes.value;

          if (edgeAuth?.authenticated) {
            const skip = () => Promise.reject(new Error('skip'));
            const [cRes, ogRes, sysRes, evRes] = await Promise.allSettled([
              want.config ? fetchConfig() : skip(),
              want.offgrid ? fetchOffGridStatus() : skip(),
              want.sys ? fetchSysStatus() : skip(),
              want.alerts ? fetchAlertEvents() : skip()
            ]);
            if (cRes.status === 'fulfilled') config = cRes.value;
            if (ogRes.status === 'fulfilled') offgrid = ogRes.value;
            if (sysRes.status === 'fulfilled') sysStatus = sysRes.value;
            if (evRes.status === 'fulfilled') alertEvents = evRes.value;
          } else if (authRes.status === 'fulfilled') {
            config = null;
            offgrid = null;
            sysStatus = null;
            alertEvents = null;
          }
        } catch {
          // handled gracefully
        }
      },
      { force }
    );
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
    auxGate.invalidate();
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
  let swipeX: number | null = null;
  let swipeY: number | null = null;
  let swipeSkip = false;
  function onTouchStart(e: TouchEvent) {
    if (e.touches.length !== 1) {
      swipeX = null;
      return;
    }
    const t = e.touches[0];
    swipeX = t.clientX;
    swipeY = t.clientY;
    swipeSkip = !!(
      e.target &&
      (e.target as Element).closest &&
      (e.target as Element).closest('input, select, textarea, .switch, .chart-box')
    );
  }
  function onTouchEnd(e: TouchEvent) {
    if (swipeX === null || swipeY === null || swipeSkip) {
      swipeX = null;
      return;
    }
    if (menuOpen || !window.matchMedia('(max-width: 900px)').matches) {
      swipeX = null;
      return;
    }
    const t = e.changedTouches[0];
    const dir = swipeStep(t.clientX - swipeX, t.clientY - swipeY);
    swipeX = null;
    if (dir === 0) return;
    if (activeView === 'overview') {
      setPhonePage(stepPhonePage(phonePage, dir));
    } else {
      const nv = stepMainView(activeView, dir);
      if (nv !== activeView) goView(nv);
    }
  }

  // --- Derived Overview data (real hardware: RX-12K + RX-LFP48100 packs) ---
  const primaryInv = $derived(
    snap ? (snap.inverters.find((i) => i.model.includes('RX-12K')) ?? snap.inverters[0]) : null
  );
  const packCount = $derived(snap?.battery_bank.packs.length ?? 0);
  const bankCapacityKwh = $derived(
    snap?.battery_bank.full_capacity_kwh ?? config?.offgrid.battery_bank_capacity_kwh ?? 51.2
  );
  const siteName = $derived(snap?.site_name ?? config?.site_name ?? activeConn.siteName);
  const hardwareLine = $derived(
    snap
      ? `${primaryInv?.model ?? 'RX-12K'} · ${packCount} × RX-LFP48100 · ${bankCapacityKwh.toFixed(1)} kWh — polling every 2 s over Modbus TCP & CAN`
      : 'RUiXU RX-12K · 10 × RX-LFP48100 · 51.2 kWh'
  );
  const lanHost = $derived(
    activeConn.baseUrl
      ? activeConn.baseUrl.replace(/^https?:\/\//, '')
      : typeof window !== 'undefined'
        ? window.location.host
        : ''
  );
  const updatedSecs = $derived(
    snap ? Math.max(0, Math.round((now - new Date(snap.timestamp).getTime()) / 1000)) : 0
  );
  const clockTime = $derived(
    new Date(now).toLocaleTimeString('en-US', { hour: '2-digit', minute: '2-digit', hour12: false })
  );
  const clockDate = $derived(
    new Date(now).toLocaleDateString('en-US', { weekday: 'short', month: 'short', day: 'numeric' })
  );
  const arrayKwp = $derived(
    config ? config.forecast.arrays.reduce((s, a) => s + a.kwp, 0) : null
  );

  // Alerts: persisted events first; if none, derive live conditions so a
  // real problem still surfaces in the strip.
  const unresolvedEvents = $derived(
    (alertEvents ?? []).filter((e) => !e.resolved)
  );
  const alertCount = $derived(unresolvedEvents.length);
  let alertFilter = $state<'all' | 'unresolved'>('all');
  const visibleAlertEvents = $derived(
    alertFilter === 'unresolved' ? unresolvedEvents : (alertEvents ?? [])
  );
  const derivedAlert = $derived.by(() => {
    if (!snap || unresolvedEvents.length > 0) return null;
    const inv = primaryInv;
    if (snap.totals.battery_soc_pct < 20)
      return {
        id: 'derived-battlow',
        title: `Battery low — ${snap.totals.battery_soc_pct.toFixed(0)}% remaining.`,
        message: 'Load shedding is armed below the configured SoC thresholds.'
      };
    if (inv && inv.grid_present === false)
      return { id: 'derived-gridout', title: 'Grid outage — running off-grid.', message: 'The inverter reports no grid present.' };
    if (inv && inv.fault_codes.length > 0)
      return { id: 'derived-fault', title: `Inverter fault: ${inv.fault_codes.join(', ')}.`, message: inv.last_error ?? '' };
    return null;
  });
  const topAlert = $derived(
    unresolvedEvents.length > 0
      ? { id: String(unresolvedEvents[0].id), title: unresolvedEvents[0].title, message: unresolvedEvents[0].message }
      : derivedAlert
  );
  // The stored event behind the strip alert, if any — derived live
  // conditions (low SOC, grid outage, inverter fault) have no event row
  // and therefore nothing to resolve server-side.
  const topAlertEventId = $derived(
    unresolvedEvents.length > 0 ? unresolvedEvents[0].id : null
  );

  // Day-total KPI helpers
  const todayStr = $derived.by(() => {
    const n = new Date(now);
    return `${n.getFullYear()}-${String(n.getMonth() + 1).padStart(2, '0')}-${String(n.getDate()).padStart(2, '0')}`;
  });
  const todayRow = $derived(totals?.days.find((d) => d.date === todayStr) ?? null);
  const yesterdayRow = $derived.by(() => {
    if (!totals) return null;
    const idx = totals.days.findIndex((d) => d.date === todayStr);
    if (idx > 0) return totals.days[idx - 1];
    return totals.days.length > 0 ? totals.days[totals.days.length - 1] : null;
  });
  const solarDeltaPct = $derived.by(() => {
    if (!todayRow || !yesterdayRow || yesterdayRow.pv_kwh <= 0.01) return null;
    return (((todayRow.pv_kwh - yesterdayRow.pv_kwh) / yesterdayRow.pv_kwh) * 100).toFixed(0);
  });
  const peakSolar = $derived.by(() => {
    if (historyPoints.length === 0) return null;
    let best = historyPoints[0];
    for (const p of historyPoints) if (p.pv_w > best.pv_w) best = p;
    if (best.pv_w <= 20) return null;
    return {
      kw: (best.pv_w / 1000).toFixed(2),
      at: new Date(best.ts * 1000).toLocaleTimeString('en-US', { hour: '2-digit', minute: '2-digit', hour12: false })
    };
  });
  const selfSufficiencyToday = $derived.by(() => {
    if (!snap || snap.totals.load_energy_today_kwh <= 0.01) return null;
    return Math.min(
      100,
      Math.max(0, (1 - snap.totals.grid_import_today_kwh / snap.totals.load_energy_today_kwh) * 100)
    );
  });
  const battState = $derived(
    snap
      ? snap.totals.battery_power_w > 20
        ? 'CHARGING'
        : snap.totals.battery_power_w < -20
          ? 'DISCHARGING'
          : 'IDLE'
      : '—'
  );
  const battFoot = $derived.by(() => {
    if (!snap) return '';
    const w = snap.totals.battery_power_w;
    if (w > 20) {
      const toFullKwh = Math.max(0, snap.battery_bank.full_capacity_kwh - snap.battery_bank.remaining_kwh);
      const mins = Math.round((toFullKwh / (w / 1000)) * 60);
      return `Full in ~${fmtDuration(mins)} at current charge rate`;
    }
    return `Est runtime ${fmtDuration(snap.battery_bank.estimated_runtime_min)}`;
  });
  const genState = $derived(offgrid?.ags.state ?? null);
  const fuelPct = $derived(offgrid?.homestead.fuel_tank_pct ?? null);
  // Status strip (mockup layout): one status word + worst alarm only,
  // always visible — the mockup's strip. GEN RUNNING wins over charging.
  const stripState = $derived.by(() => {
    if (!snap) return { word: '—', sub: '' };
    if (genRunning) return { word: 'GEN RUNNING', sub: 'Generator' };
    if (snap.totals.battery_power_w > 20) return { word: 'CHARGING', sub: 'Solar / Battery' };
    if (snap.totals.battery_power_w < -20) return { word: 'DISCHARGING', sub: 'Battery / Home' };
    return { word: 'IDLE', sub: 'Solar / Battery' };
  });
  // TODAY scoreboard (mockup layout): energy (kWh) only — live kW lives
  // on the flow nodes above. Stored is the day's net into the bank.
  const storedTodayKwh = $derived.by(() => {
    if (!snap) return 0;
    return (
      snap.totals.pv_energy_today_kwh +
      snap.totals.generator_energy_today_kwh -
      snap.totals.load_energy_today_kwh
    );
  });
  const ringCircumference = 339.292;
  const ringOffset = $derived(
    snap ? ringCircumference * (1 - snap.totals.battery_soc_pct / 100) : ringCircumference
  );

  function fmtUptime(seconds: number): string {
    const d = Math.floor(seconds / 86400);
    if (d >= 1) return `${d} d`;
    const h = Math.floor(seconds / 3600);
    if (h >= 1) return `${h} h`;
    return `${Math.max(1, Math.floor(seconds / 60))} m`;
  }
  function fmtEventTime(ts: string): string {
    const d = new Date(ts);
    return Number.isNaN(d.getTime())
      ? ts
      : d.toLocaleTimeString('en-US', { hour: '2-digit', minute: '2-digit', hour12: false });
  }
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

  <!-- ============ MAIN COLUMN ============ -->
  <div class="content-col">
    {#if isMockupLayout}
      <!-- Mockup topbar: site picker + LAN chip + theme + alerts bell + clock.
           The mockup has no slots for TOU/Admin/Live chips: Live is the
           Overview LIVE pill, TOU sits in the sidebar foot above, Admin is
           the lock icon-button here. -->
      <header class="topbar mockup-topbar">
        <div class="brand-mini">
          <div class="brand-mark" aria-hidden="true">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="4" /><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" /></svg>
          </div>
          OpenSolarPi
        </div>
        <button class="site-pick" onclick={() => goView('settings', 'remote')} title="Site settings — Remote & Sites">
          <span class="dot live" aria-hidden="true"></span>
          <span>
            <span class="nm">{siteName}</span><br />
            <span class="loc">Off-grid · 48 V · {bankCapacityKwh.toFixed(1)} kWh</span>
          </span>
          <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M6 9l6 6 6-6" /></svg>
        </button>
        <!-- Title-bar voice listener: sits between the site name and the
             LAN/Tailscale chip, on every page. Push-to-talk mic + inline
             answer; the Pi's always-on hey-Jarvis listener state polls
             in the background (see TitleBarVoice). -->
        <TitleBarVoice />
        <button
          class="conn"
          onclick={() => goView('settings', 'remote')}
          title="Click to open Remote settings"
        >
          <span class="dot" class:live={wsConnected}></span>
          <span class="txt">{activeConn.transport === 'tailscale' ? 'Tailscale' : 'LAN connected'}</span>
          <span class="mono" style="color:var(--text-muted); font-weight:500;">{lanHost}</span>
        </button>
        {#if activeConn.transport === 'lan' && edgeAuth}
          <button
            class="icon-btn"
            onclick={() => (edgeAuth?.authenticated ? handleEdgeLogout() : (showAuthPanel = !showAuthPanel))}
            title={edgeAuth.authenticated ? 'Signed in as Edge Admin — click to lock session' : edgeAuth.setup_required ? 'Optional admin password (or scan the QR to pair)' : 'Sign in as Edge Admin'}
            aria-label="Edge Admin session"
          >
            {#if edgeAuth.authenticated}
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="11" width="16" height="10" rx="2" /><path d="M8 11V7a4 4 0 0 1 8 0v4" /></svg>
            {:else}
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="11" width="16" height="10" rx="2" /><path d="M8 11V7a4 4 0 0 1 7.5-2" /></svg>
            {/if}
          </button>
        {/if}
        {#if theme.id === 'lcars'}
          <SoundToggle />
        {/if}
        <button class="icon-btn" onclick={() => goView('alerts')} aria-label="Alerts">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 8a6 6 0 0 1 12 0c0 7 3 8 3 8H3s3-1 3-8" /><path d="M10.3 21a1.9 1.9 0 0 0 3.4 0" /></svg>
          {#if alertCount > 0}<span class="pip"></span>{/if}
        </button>
        <div class="clock">
          <div class="t mono">{clockTime}</div>
          <div class="d">{clockDate}</div>
        </div>
      </header>
    {:else}
      <!-- Default topbar: brand + site/hardware line, all status chips kept. -->
      <header class="topbar">
        <div class="brand">
          <div class="brand-mark" aria-hidden="true">
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none">
              <circle cx="12" cy="10" r="5" fill="var(--solar)" />
              <rect x="4" y="18" width="16" height="3.5" rx="1.75" fill="var(--battery)" />
            </svg>
          </div>
          <div>
            <h1 class="brand-title">{siteName}</h1>
            <div class="brand-sub">{hardwareLine}</div>
          </div>
        </div>

        <!-- Title-bar voice listener (same component as the mockup
             topbar): mic + inline answer, between the site name and
             the LAN/Tailscale chip, on every page. -->
        <TitleBarVoice />

        <div class="topbar-meta">
          <button
            class="status-chip mono"
            style="cursor:pointer;"
            onclick={() => goView('settings', 'remote')}
            title="Click to open Remote settings"
          >
            {activeConn.transport === 'tailscale' ? 'Tailscale' : 'Direct LAN'}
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
                {edgeAuth.setup_required ? 'Pair / Admin' : 'Admin Sign In'}
              </button>
            {/if}
          {/if}
          {#if theme.id === 'lcars'}
            <!-- LCARS only: synthesized sounds, off by default -->
            <SoundToggle />
          {/if}
        </div>
      </header>
    {/if}

    <main class="main" class:alerts-main={activeView === 'alerts'}>
      {#if activeConn.transport === 'lan' && edgeAuth && ((!edgeAuth.authenticated && showAuthPanel) || showSetLocalPassword)}
        <section class="panel" style="margin-bottom:6px; border-color:var(--solar);">
          <div class="panel-header">
            <div>
              <h2 class="panel-title">
                {showSetLocalPassword ? 'Set Your Local Password' : edgeAuth.setup_required ? 'Pair Your Phone — Sign In With Google — or Set an Optional Password' : 'Sign In'}
              </h2>
              <div class="panel-sub">
                {#if showSetLocalPassword}
                  You're signed in with Google{edgeAuth.owner_email ? ` as ${edgeAuth.owner_email}` : ''}.
                  Set a local password for offline sign-in — your Gmail address plus this
                  password works when the Pi has no internet. It is not your Google password;
                  it is stored hashed on this device only.
                {:else if edgeAuth.setup_required}
                  No password needed: scan the QR on the Pi's first-run screen with your phone and it pairs automatically — the phone becomes the owner credential. Setting a password below is only an optional fallback.
                  {#if !edgeAuth.local_setup_available}
                    <span style="color:var(--danger);">Setup from this device isn't available right now — open this page from a device on your home network within 24 hours of first boot.</span>
                  {/if}
                {:else}
                  Sign in with Google when online, or offline with your Gmail address and
                  local password. A paired phone also works — scan the re-pair QR in
                  Settings → Remote on a paired device.
                {/if}
              </div>
            </div>
            <button class="btn sm" onclick={() => { showAuthPanel = false; showFirstBootTotp = false; showSetLocalPassword = false; }}>Close</button>
          </div>
          <div style="display:flex; gap:10px; flex-wrap:wrap; align-items:flex-end;">
            {#if showFirstBootTotp}
              <div style="flex:1; min-width:280px;">
                <p class="kpi-meta" style="margin-bottom:10px;">
                  Admin password created and you're signed in. Want a second factor?
                  This is optional — you can skip it and turn it on later in
                  Settings → Security.
                </p>
                {#if TotpSetup}<TotpSetup
                  setup={setupEdgeTotp}
                  enable={enableEdgeTotp}
                  onEnabled={handleFirstBootTotpDone}
                />{/if}
                <button class="btn" onclick={() => handleFirstBootTotpDone()}>
                  Skip — I'll Set This Up Later
                </button>
              </div>
            {:else}
              {#if !showSetLocalPassword && edgeAuth.google_sign_in_available}
                <a class="btn primary" href="/api/v1/auth/google/start" style="text-decoration:none;">
                  Sign in with Google
                </a>
              {/if}
              {#if !showSetLocalPassword && (edgeAuth.local_login_available || edgeAuth.google_sign_in_available)}
                <div class="field" style="flex:1; min-width:220px;">
                  <label for="edge-admin-email">Gmail Address (offline local sign-in)</label>
                  <input
                    id="edge-admin-email"
                    class="input"
                    type="email"
                    autocomplete="username"
                    placeholder="you@gmail.com"
                    bind:value={authEmail}
                    onkeydown={(e) => e.key === 'Enter' && handleEdgeAuthSubmit()}
                  />
                </div>
              {/if}
              <div class="field" style="flex:1; min-width:220px;">
                <label for="edge-admin-pw">
                  {showSetLocalPassword ? 'Local Password (min 8 chars)' : edgeAuth.setup_required ? 'Optional Admin Password (min 8 chars)' : 'Local / Admin Password'}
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
              {#if edgeAuth.setup_required || showSetLocalPassword}
                <div class="field" style="flex:1; min-width:220px;">
                  <label for="edge-admin-pw2">Confirm Password</label>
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
                  <label for="edge-admin-totp">Authenticator Code — or a recovery code</label>
                  <input
                    id="edge-admin-totp"
                    class="input mono"
                    type="text"
                    placeholder="123456 or XXXX-XXXX-XXXX"
                    inputmode="text"
                    maxlength="14"
                    bind:value={authTotpCode}
                    onkeydown={(e) => e.key === 'Enter' && handleEdgeAuthSubmit()}
                  />
                </div>
              {/if}
              <button class="btn primary" onclick={handleEdgeAuthSubmit} disabled={authBusy}>
                {authBusy ? 'Verifying...' : showSetLocalPassword ? 'Save Local Password' : edgeAuth.setup_required && !authEmail.trim() ? 'Set Optional Password & Sign In' : 'Sign In'}
              </button>
            {/if}
          </div>
          {#if authError}
            <div class="kpi-meta" style="margin-top:8px; color:var(--danger);">{authError}</div>
          {/if}
        </section>
      {/if}

      {#if recoveryNotice}
        <section class="panel" style="margin-bottom:6px; border-color:var(--danger);">
          <div style="display:flex; gap:10px; align-items:center; justify-content:space-between;">
            <div class="kpi-meta" style="margin:0;">{recoveryNotice}</div>
            <button class="btn sm" onclick={() => (recoveryNotice = null)}>Dismiss</button>
          </div>
        </section>
      {/if}

      {#if isMockupLayout && snap}
        <!-- Status strip (mockup layout): one status word + worst alarm
             only, always visible, with freshness so stale data is never
             silent. -->
        <div class="status-strip" role="status" aria-label="System status">
          <span class="ss-state">
            <span class="live-dot" class:off={!wsConnected}></span>
            <strong>{stripState.word}</strong>
            <span class="ss-sub">{stripState.sub}</span>
          </span>
          {#if topAlert}
            <button
              class="ss-alarm"
              onclick={() => goView('alerts')}
              title="{topAlert.title} — {topAlert.message}"
            >
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.3 3.9L1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z" /><path d="M12 9v4M12 17h.01" /></svg>
              {topAlert.title}
            </button>
          {/if}
          <span class="ss-fresh mono">{wsConnected ? `LIVE · updated ${updatedSecs} s ago` : 'OFFLINE'}</span>
          <span class="ss-clock mono">{clockTime}</span>
          {#if topAlertEventId !== null}
            <button class="ss-ack" onclick={() => resolveAlert(topAlertEventId)}>Acknowledge</button>
          {/if}
        </div>
      {/if}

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
      {:else if activeView === 'overview'}
        <!-- ================= OVERVIEW (mockup order) ================= -->
        <div class="pagehead">
          <div>
            <h1>System overview</h1>
            <p>{hardwareLine}</p>
          </div>
          <div style="margin-left:auto; display:flex; gap:8px; align-items:center;">
            <span class="live-pill"><span class="live-dot" class:off={!wsConnected}></span>{wsConnected ? 'LIVE' : 'OFFLINE'}</span>
            <span class="mono" style="font-size:12px; color:var(--text-muted);">updated {updatedSecs} s ago</span>
          </div>
        </div>

        {#if topAlert}
          <div class="alert-strip" role="status">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.3 3.9L1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z" /><path d="M12 9v4M12 17h.01" /></svg>
            <div><b>{topAlert.title}</b> <span>{topAlert.message}</span></div>
            {#if topAlertEventId !== null}
              <button onclick={() => resolveAlert(topAlertEventId)}>Acknowledge</button>
            {/if}
          </div>
        {/if}

        <nav class="phone-pager" aria-label="Overview sections — tap or swipe to switch">
          {#each PHONE_PAGES as p}
            <button
              class:active={phonePage === p}
              aria-current={phonePage === p ? 'page' : undefined}
              onclick={() => setPhonePage(p)}
            >
              {PHONE_LABELS[p]}
            </button>
          {/each}
        </nav>

        <!-- Phone page: Flow — the flow schematic + TODAY scoreboard -->
        <div class="phone-page" data-phone-page="flow" class:active={phonePage === 'flow'}>
        <!-- Power flow -->
        <section class="panel flow-panel">
          <div class="panel-header card-h">
            <div>
              <h2 class="panel-title">{isMockupLayout ? 'Power flow' : 'Live Power Flow'}</h2>
              <div class="panel-sub">
                {isMockupLayout
                  ? 'Right now'
                  : `Updated ${new Date(snap.timestamp).toLocaleTimeString()} · ${config?.read_only_mode === false ? 'Verified Control Active (EEPROM Guard On)' : 'Read-Only Safety Mode Active'}`}
              </div>
            </div>
            {#if !isMockupLayout}
              <div class="status-chip mono">
                Cell Δ: {snap.battery_bank.cell_delta_mv !== null ? `${snap.battery_bank.cell_delta_mv} mV` : 'Closed-Loop'}
              </div>
            {/if}
          </div>
          {#if isMockupLayout}
            {#if MockupFlow}<MockupFlow
              {snap}
              {genState}
              {fuelPct}
              {arrayKwp}
              genHours={offgrid?.ags.stats.total_runtime_hours ?? null}
              agsEnabled={offgrid?.ags.enabled ?? null}
              genBusy={flowGenBusy}
              onGenToggle={handleFlowGenToggle}
              onHistory={() => goView('energy')}
              onBatteryDetail={() => setPhonePage('battery')}
            />{/if}
            {#if flowGenMsg}<p class="panel-sub" style="padding:0 14px 10px; margin:0;">{flowGenMsg}</p>{/if}
          {:else}
            <PowerFlow {snap} themeId={theme.id} {genState} {fuelPct} />
          {/if}
        </section>

        {#if isMockupLayout}
          <!-- Today scoreboard: one line, not a second dashboard. Live kW
               lives on the flow nodes above; this line is energy (kWh) only. -->
          <div class="panel scoreboard" aria-label="Today's energy totals">
            <span class="sb-lab">TODAY</span>
            <span>Solar <b class="mono">{snap.totals.pv_energy_today_kwh.toFixed(1)} kWh</b></span>
            <span>Home <b class="mono">{snap.totals.load_energy_today_kwh.toFixed(1)} kWh</b></span>
            <span>
              Stored
              <b class="mono">{storedTodayKwh >= 0 ? '+' : ''}{storedTodayKwh.toFixed(1)} kWh</b>
            </span>
            <span>Generator <b class="mono">{snap.totals.generator_energy_today_kwh.toFixed(1)} kWh</b></span>
            <span>
              Self-consumed
              <b class="mono">
                {#if selfSufficiencyToday !== null}{selfSufficiencyToday.toFixed(0)}%{:else}—{/if}
              </b>
            </span>
          </div>
        {:else}
        <!-- Day-total KPIs (live kW lives in the flow nodes now) -->
        <section class="kpi-grid">
          <div class="kpi">
            <div class="kpi-label"><span>Solar today</span></div>
            <div class="kpi-value mono c-solar">
              {snap.totals.pv_energy_today_kwh.toFixed(1)} <small>kWh</small>
            </div>
            <div class="kpi-meta">
              {#if solarDeltaPct !== null}
                {Number(solarDeltaPct) >= 0 ? '▲' : '▼'} {Math.abs(Number(solarDeltaPct))}% vs yesterday
              {:else}No yesterday total to compare{/if}
              {#if peakSolar} · peak {peakSolar.kw} kW at {peakSolar.at}{/if}
            </div>
          </div>
          <div class="kpi">
            <div class="kpi-label"><span>Battery</span><span class="mono">{snap.battery_bank.source}</span></div>
            <div class="kpi-value mono c-battery">
              {snap.totals.battery_soc_pct.toFixed(0)}<small>% · {snap.battery_bank.remaining_kwh.toFixed(1)} kWh left</small>
            </div>
            <div class="kpi-meta">{battFoot}</div>
          </div>
          <div class="kpi">
            <div class="kpi-label"><span>Consumption today</span></div>
            <div class="kpi-value mono">
              {snap.totals.load_energy_today_kwh.toFixed(1)} <small>kWh</small>
            </div>
            <div class="kpi-meta">
              {#if selfSufficiencyToday !== null}
                {selfSufficiencyToday.toFixed(0)}% self-sufficient today · largest load not yet tracked
              {:else}Largest load: not yet tracked{/if}
            </div>
          </div>
          <div class="kpi">
            <div class="kpi-label"><span>Grid</span></div>
            <div class="kpi-value mono c-grid">
              {snap.totals.grid_import_today_kwh.toFixed(1)} <small>kWh imported</small>
            </div>
            <div class="kpi-meta">
              Exported {snap.totals.grid_export_today_kwh.toFixed(1)} kWh
              {#if snap.totals.grid_import_today_kwh < 0.05} · 100% self-sufficient today{/if}
            </div>
          </div>
        </section>
        {/if}
        </div><!-- /phone-page flow -->

        <!-- Phone page: Battery — chart + battery detail (battery leads on phones) -->
        <div class="phone-page" data-phone-page="battery" class:active={phonePage === 'battery'}>
        <!-- Chart + battery ring -->
        <section class="grid-2">
          <div class="panel">
            <div class="panel-header card-h">
              <div><h2 class="panel-title">Power</h2></div>
              <div class="right">
                {#if isMockupLayout}
                  <div class="seg" role="group" aria-label="Chart range">
                    <button class:active={overviewRange === '24h'} onclick={() => loadOverviewRange('24h')}>24 h</button>
                    <button class:active={overviewRange === '7d'} onclick={() => loadOverviewRange('7d')}>7 days</button>
                  </div>
                {:else}
                  <div class="btn-group">
                    {#each [1, 6, 12, 24] as h}
                      <button class="btn sm" class:primary={historyHours === h} onclick={() => loadHistory(h)}>{h}H</button>
                    {/each}
                  </div>
                {/if}
              </div>
            </div>
            {#if UplotChart}<UplotChart points={historyPoints} mode="power" {theme} />{/if}
            <div class="chart-legend">
              <span><span class="lg" style="background:var(--solar);"></span>Solar (kW)</span>
              <span><span class="lg" style="background:var(--text-faint);"></span>Load (kW)</span>
              <span><span class="lg" style="background:var(--battery);"></span>Battery SoC (%)</span>
              {#if peakSolar}<span style="margin-left:auto;" class="mono">Peak solar {peakSolar.kw} kW</span>{/if}
            </div>
          </div>

          <div class="panel" id="batteryCard">
            <div class="panel-header card-h">
              <div><h2 class="panel-title">Battery bank</h2></div>
              <div class="right"><span class="chip ok">Healthy</span></div>
            </div>
            <div class="batt-body">
              <div class="ring" aria-label="Battery state of charge {snap.totals.battery_soc_pct.toFixed(0)} percent">
                <svg width="128" height="128" viewBox="0 0 128 128">
                  <circle cx="64" cy="64" r="54" fill="none" stroke="var(--surface-elevated)" stroke-width="11" />
                  <circle
                    cx="64" cy="64" r="54" fill="none" stroke="var(--battery)" stroke-width="11"
                    stroke-linecap="round" stroke-dasharray={ringCircumference} stroke-dashoffset={ringOffset}
                    style="transform: rotate(-90deg); transform-origin: center;"
                  />
                </svg>
                <div class="center">
                  <div class="pct mono">{snap.totals.battery_soc_pct.toFixed(0)}%</div>
                  <div class="cap">{battState}</div>
                </div>
              </div>
              <div class="batt-stats">
                <div class="stat"><div class="l">Voltage</div><div class="v mono">{snap.totals.battery_voltage_v.toFixed(1)} <small>V</small></div></div>
                <div class="stat"><div class="l">Current</div><div class="v mono">{snap.totals.battery_current_a >= 0 ? '+' : ''}{snap.totals.battery_current_a.toFixed(1)} <small>A</small></div></div>
                <div class="stat"><div class="l">Cell spread</div><div class="v mono">{snap.battery_bank.cell_delta_mv !== null ? `${snap.battery_bank.cell_delta_mv} mV` : '—'}</div></div>
                <div class="stat"><div class="l">Temp</div><div class="v mono">{snap.battery_bank.max_temp_c.toFixed(1)} <small>°C</small></div></div>
                <div class="stat"><div class="l">Cycles</div><div class="v mono">{snap.battery_bank.packs.length ? Math.max(...snap.battery_bank.packs.map((p) => p.cycles)) : '—'}</div></div>
                <div class="stat"><div class="l">Health (SoH)</div><div class="v mono">{snap.battery_bank.soh_pct.toFixed(0)}<small>%</small></div></div>
              </div>
            </div>
            <div class="batt-bar"><i style="width:{snap.totals.battery_soc_pct}%;"></i></div>
            <div class="batt-foot">
              <span>{packCount} packs · CAN BMS{offgrid?.parallel_stack.shunt.online ? ' · shunt-verified' : ''}</span>
              <span class="mono">{bankCapacityKwh.toFixed(1)} kWh nominal</span>
            </div>
          </div>
        </section>
        </div><!-- /phone-page battery -->

        <!-- Phone page: System — inverter / generator / load-shed cards -->
        <div class="phone-page" data-phone-page="system" class:active={phonePage === 'system'}>
        <!-- Inverter / generator / load-shed summary cards -->
        <section class="grid-3">
          <article class="panel mini">
            <div class="top">
              <div class="mini-ic" aria-hidden="true">
                <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2L4.5 13.5H11L9.5 22 19 10h-6.5L13 2z" /></svg>
              </div>
              <div style="flex:1;">
                <h3>Inverter</h3>
                <div class="sub">{primaryInv?.model ?? 'RX-12K'} · {primaryInv?.transport_mode ?? '—'}</div>
              </div>
              <span class="chip {primaryInv?.online ? 'ok' : 'bad'}">{primaryInv?.online ? 'Running' : 'Offline'}</span>
            </div>
            {#if primaryInv}
              <div class="big mono">
                {fmtWatts(primaryInv.load_power_w)} <small>AC out · {primaryInv.grid_voltage_l1_l2_v.toFixed(1)} V · {primaryInv.grid_frequency_hz.toFixed(1)} Hz</small>
              </div>
              <div class="rows">
                <div class="r"><span>PV1 / PV2</span><b class="mono">{primaryInv.mppts[0] ? `${primaryInv.mppts[0].voltage_v.toFixed(0)} V` : '—'} · {primaryInv.mppts[1] ? `${primaryInv.mppts[1].voltage_v.toFixed(0)} V` : '—'}</b></div>
                <div class="r"><span>Internal temp</span><b class="mono">{primaryInv.inverter_temp_c.toFixed(1)} °C</b></div>
                <div class="r"><span>Mode</span><b>{primaryInv.device_mode}</b></div>
              </div>
            {/if}
          </article>

          <article class="panel mini">
            <div class="top">
              <div class="mini-ic" aria-hidden="true">
                <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 22h18M5 22V10l7-6 7 6v12" /><path d="M12 8v4l2.5 2.5" /></svg>
              </div>
              <div style="flex:1;">
                <h3>Generator · AGS</h3>
                <div class="sub">{config?.offgrid.ags.rated_kw ?? '—'} kW · dry-contact start</div>
              </div>
              {#if fuelPct !== null && fuelPct < 25}
                <span class="chip warn">Fuel {fuelPct.toFixed(0)}%</span>
              {:else}
                <span class="chip off">{offgrid?.ags.state ?? '—'}</span>
              {/if}
            </div>
            <div class="big mono">
              {offgrid ? (offgrid.ags.state === 'running' ? 'Running' : 'Standby') : '—'}
              <small> · auto-start {offgrid?.ags.enabled ? 'armed' : 'off'}</small>
            </div>
            <div class="rows">
              <div class="r">
                <span>Start at</span>
                <b class="mono">
                  {#if config}{config.offgrid.ags.start_soc_pct}% SoC or &lt; {config.offgrid.ags.start_voltage_v} V{:else}—{/if}
                </b>
              </div>
              <div class="r"><span>Last exercise</span><b>{offgrid?.ags.stats.last_exercise_utc ? new Date(offgrid.ags.stats.last_exercise_utc).toLocaleDateString() : '—'}</b></div>
              <div class="r"><span>Total hours</span><b class="mono">{offgrid ? `${offgrid.ags.stats.total_runtime_hours.toFixed(0)} h` : '—'}</b></div>
            </div>
          </article>

          <article class="panel mini">
            <div class="top">
              <div class="mini-ic" aria-hidden="true">
                <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 8h10M18 8h2M4 16h2M10 16h10" /><circle cx="16" cy="8" r="2.2" /><circle cx="8" cy="16" r="2.2" /></svg>
              </div>
              <div style="flex:1;">
                <h3>Load shedding</h3>
                <div class="sub">Sheds in order when SoC falls</div>
              </div>
            </div>
            {#if offgrid}
              {#each offgrid.loads.tiers as tier}
                <div class="toggle-row">
                  <span class="tx">
                    <b>{tier.name}</b>
                    <span>Shed below {tier.shed_below_soc_pct}% · {tier.shed ? 'currently shed' : 'currently on'}</span>
                  </span>
                  <button
                    class="btn sm"
                    onclick={() => handleLoadOverride('shed', tier.id, tier.shed ? 'restore' : 'shed')}
                  >
                    {tier.shed ? 'Restore' : 'Shed'}
                  </button>
                </div>
              {/each}
              {#each offgrid.loads.dump_loads as dump}
                <div class="toggle-row">
                  <span class="tx">
                    <b>{dump.name}</b>
                    <span>Solar-surplus only · {dump.active ? 'active' : 'paused'}</span>
                  </span>
                  <button
                    class="btn sm"
                    onclick={() => handleLoadOverride('dump', dump.id, dump.active ? 'force_off' : 'force_on')}
                  >
                    {dump.active ? 'Pause' : 'Force on'}
                  </button>
                </div>
              {/each}
              {#if loadOverrideError}<p class="panel-sub" style="color:var(--danger); margin:8px 0 0;">{loadOverrideError}</p>{/if}
            {:else}
              <p class="panel-sub" style="margin:12px 0 0;">Sign in to see load shedding — it needs the off-grid status endpoint.</p>
            {/if}
          </article>
        </section>
        </div><!-- /phone-page system -->

        <!-- Phone page: Log — devices + recent events -->
        <div class="phone-page" data-phone-page="log" class:active={phonePage === 'log'}>
        <!-- Devices + recent events -->
        <section class="grid-2b">
          <div class="panel">
            <div class="panel-header card-h">
              <div><h2 class="panel-title">Devices</h2></div>
              <div class="right"><button class="btn sm" onclick={() => goView('devices')}>View all</button></div>
            </div>
            <div class="list">
              {#each snap.inverters as inv}
                <button class="item" onclick={() => goView('devices')}>
                  <span class="ic">
                    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2L4.5 13.5H11L9.5 22 19 10h-6.5L13 2z" /></svg>
                  </span>
                  <span class="tx"><b>{inv.name}</b><span>{inv.transport_mode}</span></span>
                  <span class="end">
                    <b class="mono" style="color:{inv.online ? 'var(--battery)' : 'var(--danger)'};">{inv.online ? 'Online' : 'Offline'}</b>
                    <span>{inv.poll_latency_ms} ms</span>
                  </span>
                </button>
              {/each}
              <button class="item" onclick={() => goView('devices')}>
                <span class="ic">
                  <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="8" width="16" height="9" rx="2" /><path d="M22 11v3M6 11.5v2M9.5 11.5v2" /></svg>
                </span>
                <span class="tx"><b>Battery BMS × {packCount}</b><span>CAN bus · {bankCapacityKwh.toFixed(1)} kWh</span></span>
                <span class="end"><b class="mono" style="color:var(--battery);">Online</b><span>{snap.battery_bank.soc_pct.toFixed(0)}% SoC</span></span>
              </button>
              <button class="item" onclick={() => goView('devices')}>
                <span class="ic">
                  <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9" /><path d="M12 7v5l3 3" /></svg>
                </span>
                <span class="tx"><b>SmartShunt 500 A</b><span>VE.Direct · USB serial</span></span>
                <span class="end">
                  <b class="mono" style="color:{offgrid?.parallel_stack.shunt.online ? 'var(--battery)' : 'var(--text-muted)'};">
                    {offgrid?.parallel_stack.shunt.online ? 'Online' : 'Offline'}
                  </b>
                  <span>{offgrid?.parallel_stack.shunt.port ?? '—'}</span>
                </span>
              </button>
              <button class="item" onclick={() => goView('devices')}>
                <span class="ic">
                  <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 17h14M6.5 17a4.5 4.5 0 1 1 9 0M12 3v3" /></svg>
                </span>
                <span class="tx"><b>Generator controller</b><span>AGS relay · {config?.offgrid.ags.relay_target ?? '—'}</span></span>
                <span class="end">
                  <b class="mono" style="color:var(--solar);">{offgrid?.ags.state ?? '—'}</b>
                  <span>{offgrid?.ags.enabled ? 'armed' : 'off'}</span>
                </span>
              </button>
            </div>
          </div>

          <div class="panel">
            <div class="panel-header card-h">
              <div><h2 class="panel-title">Recent events</h2></div>
              <div class="right"><span class="sub">Local log · kept on the Pi</span></div>
            </div>
            <div class="events">
              {#if (alertEvents ?? []).length === 0}
                <p class="panel-sub" style="padding:8px 18px 14px; margin:0;">
                  No alert events recorded yet — the daemon logs alert events here (GET /api/v1/alerts/events).
                </p>
              {:else}
                {#each (alertEvents ?? []).slice(0, 5) as ev}
                  <div class="event">
                    <span class="dot {ev.severity === 'critical' ? 'red' : ev.severity === 'warning' ? 'amber' : ''}"></span>
                    <p>{ev.title} — <span>{ev.message}</span></p>
                    <span class="when mono">{fmtEventTime(ev.timestamp)}</span>
                  </div>
                {/each}
              {/if}
            </div>
          </div>
        </section>
        </div><!-- /phone-page log -->
        <div class="phone-pagenav">
          <button
            class="btn"
            disabled={phonePage === 'flow'}
            onclick={() => setPhonePage(stepPhonePage(phonePage, -1))}
          >
            ← Prev
          </button>
          <span class="pg-lab mono">
            {PHONE_PAGES.indexOf(phonePage) + 1} of 4 · {PHONE_LABELS[phonePage]}
          </span>
          <button
            class="btn"
            disabled={phonePage === 'log'}
            onclick={() => setPhonePage(stepPhonePage(phonePage, 1))}
          >
            Next →
          </button>
        </div>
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
    </main>
  </div>

  <!-- ============ BOTTOM NAV (mobile only, ≤900px) ============
       Four most-used destinations + Menu. The hamburger drawer holds
       the full desktop menu; Alerts/Settings live there, with the
       unresolved-alert badge on Menu so nothing is hidden. -->
  <nav class="bottomnav" aria-label="Primary mobile">
    <div class="row">
      <button class:active={activeView === 'overview'} onclick={() => goView('overview')}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="7" height="9" rx="1.5" /><rect x="14" y="3" width="7" height="5" rx="1.5" /><rect x="14" y="12" width="7" height="9" rx="1.5" /><rect x="3" y="16" width="7" height="5" rx="1.5" /></svg>
        Overview
      </button>
      <button class:active={activeView === 'energy'} onclick={() => goView('energy')}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 3v16a2 2 0 0 0 2 2h16" /><path d="M7 15l4-5 3 3 5-7" /></svg>
        Energy
      </button>
      <button class:active={activeView === 'devices'} onclick={() => goView('devices')}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="2" /><path d="M9 9h6v6H9z" /></svg>
        Devices
      </button>
      <button class:active={activeView === 'controls'} onclick={() => goView('controls')}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 8h10M18 8h2M4 16h2M10 16h10" /><circle cx="16" cy="8" r="2.2" /><circle cx="8" cy="16" r="2.2" /></svg>
        Controls
      </button>
      <button
        class:active={menuOpen || activeView === 'alerts' || activeView === 'settings'}
        aria-expanded={menuOpen}
        aria-haspopup="true"
        onclick={() => (menuOpen = !menuOpen)}
      >
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 6h16M4 12h16M4 18h16" /></svg>
        Menu
        {#if alertCount > 0}<span class="badge">{alertCount}</span>{/if}
      </button>
    </div>
  </nav>

  <!-- Hamburger drawer (mobile only): full desktop menu, plus the
       lock / notifications / admin / connection rows that leave the
       one-row title bar. No chat/voice entry — voice is Pi-only. -->
  {#if menuOpen}
    <button class="menu-backdrop" aria-label="Close menu" onclick={() => (menuOpen = false)}></button>
    <div class="mobile-menu" role="menu" aria-label="All sections">
      {#each MENU_GROUPS as group}
        <div class="navlabel">{group.label}</div>
        {#each group.views as v}
          <button
            class="menu-row"
            class:active={activeView === v}
            role="menuitem"
            aria-current={activeView === v ? 'page' : undefined}
            onclick={() => goView(v)}
          >
            <span>{VIEW_LABELS[v]}</span>
            {#if v === 'alerts' && alertCount > 0}<span class="badge">{alertCount}</span>{/if}
          </button>
        {/each}
      {/each}
      <div class="navlabel">This device</div>
      <button class="menu-row" role="menuitem" onclick={() => goView('settings', 'remote')}>
        <span>
          <span class="dot" class:live={wsConnected}></span>
          {activeConn.transport === 'tailscale' ? 'Tailscale' : 'LAN connected'}
          <span class="mono menu-sub">{lanHost}</span>
        </span>
      </button>
      {#if snap?.active_tou_tier}
        <div class="menu-row menu-info mono">
          TOU: {snap.active_tou_tier} (${snap.active_tou_rate_usd?.toFixed(2)}/kWh)
        </div>
      {/if}
      {#if activeConn.transport === 'lan' && edgeAuth}
        <button
          class="menu-row"
          role="menuitem"
          onclick={() => {
            menuOpen = false;
            if (edgeAuth?.authenticated) handleEdgeLogout();
            else {
              showAuthPanel = true;
              window.scrollTo({ top: 0 });
            }
          }}
        >
          <span>
            {edgeAuth.authenticated
              ? 'Admin unlocked — Lock session'
              : edgeAuth.setup_required
                ? 'Pair / Admin sign-in'
                : 'Admin sign in'}
          </span>
        </button>
      {/if}
      {#if theme.id === 'lcars'}
        <div class="menu-row menu-info"><SoundToggle /></div>
      {/if}
      <div class="menu-foot mono">
        {siteName} · OpenSolarPi v{snap?.system.version ?? '0.1.4'}
      </div>
    </div>
  {/if}
  {/if}
</div>

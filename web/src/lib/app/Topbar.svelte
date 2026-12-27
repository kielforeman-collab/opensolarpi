<script lang="ts">
  import type { PhonePage, View ,
    SettingsSection
  } from '../mobileNav';
  // App shell Topbar — split from App.svelte (Phase 2.2). State lives in App; bindable props preserve it.
  import {
    type ActiveConnectionInfo,
    type EdgeAuthStatus,
    type SiteSnapshot
  } from '../types';
  import SoundToggle from '../components/SoundToggle.svelte';
  import TitleBarVoice from '../components/TitleBarVoice.svelte';
  import type { ThemePlugin } from '../themes';
  let {
    activeConn = $bindable(),
    alertCount,
    bankCapacityKwh,
    clockDate,
    clockTime,
    edgeAuth = $bindable(),
    goView,
    handleEdgeLogout,
    hardwareLine,
    isMockupLayout,
    lanHost,
    showAuthPanel = $bindable(),
    siteName,
    snap = $bindable(),
    theme = $bindable(),
    wsConnected = $bindable(),
  }: {
    activeConn: ActiveConnectionInfo;
    alertCount: number;
    bankCapacityKwh: number;
    clockDate: string;
    clockTime: string;
    edgeAuth: EdgeAuthStatus | null;
    goView: (view: View, section?: SettingsSection) => void;
    handleEdgeLogout: () => Promise<void>;
    hardwareLine: string;
    isMockupLayout: boolean;
    lanHost: string;
    showAuthPanel: boolean;
    siteName: string;
    snap: SiteSnapshot | null;
    theme: ThemePlugin;
    wsConnected: boolean;
  } = $props();
</script>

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

<script lang="ts">
  // App shell MobileNav — split from App.svelte (Phase 2.2). State lives in App; bindable props preserve it.
  import {
    type ActiveConnectionInfo,
    type EdgeAuthStatus,
    type SiteSnapshot
  } from '../types';
  import {
    MENU_GROUPS,
    VIEW_LABELS,
    type View
  ,
    type SettingsSection
  } from '../mobileNav';
  import SoundToggle from '../components/SoundToggle.svelte';
  import type { ThemePlugin } from '../themes';
  let {
    activeConn = $bindable(),
    activeView = $bindable(),
    alertCount,
    edgeAuth = $bindable(),
    goView,
    handleEdgeLogout,
    lanHost,
    menuOpen = $bindable(),
    showAuthPanel = $bindable(),
    siteName,
    snap = $bindable(),
    theme = $bindable(),
    wsConnected = $bindable(),
  }: {
    activeConn: ActiveConnectionInfo;
    activeView: View;
    alertCount: number;
    edgeAuth: EdgeAuthStatus | null;
    goView: (view: View, section?: SettingsSection) => void;
    handleEdgeLogout: () => Promise<void>;
    lanHost: string;
    menuOpen: boolean;
    showAuthPanel: boolean;
    siteName: string;
    snap: SiteSnapshot | null;
    theme: ThemePlugin;
    wsConnected: boolean;
  } = $props();
</script>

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

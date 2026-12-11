<script lang="ts">
  /**
   * First-boot shell (Dec 11 2026 redesign): clean-room light base —
   * slim 54px app bar, working hamburger drawer on every setup
   * screen, square corners, pill chips, normal 48px buttons — with
   * LCARS (Picard) as a toggleable skin over the same layout.
   * Replaces the old giant-button / half-screen-header setup chrome.
   */
  import type { Snippet } from 'svelte';
  import { picardTheme } from '../themes/picard';

  let { title, children }: { title: string; children: Snippet } = $props();

  const SKIN_KEY = 'opensolarpi_firstboot_skin';
  let skin = $state<'clean' | 'lcars'>(
    typeof localStorage !== 'undefined' && localStorage.getItem(SKIN_KEY) === 'lcars'
      ? 'lcars'
      : 'clean'
  );
  let drawerOpen = $state(false);

  function toggleSkin() {
    skin = skin === 'clean' ? 'lcars' : 'clean';
    try {
      localStorage.setItem(SKIN_KEY, skin);
    } catch {
      // storage unavailable — skin just won't persist
    }
  }

  const skinStyle = $derived(
    skin === 'lcars'
      ? Object.entries(picardTheme.vars)
          .map(([k, v]) => `${k}:${v}`)
          .join(';')
      : ''
  );
</script>

<div class="fb-shell" class:lcars={skin === 'lcars'} style={skinStyle}>
  <header class="fb-bar">
    <button
      class="fb-burger"
      aria-label={drawerOpen ? 'Close menu' : 'Open menu'}
      aria-expanded={drawerOpen}
      onclick={() => (drawerOpen = !drawerOpen)}
    >
      <span></span><span></span><span></span>
    </button>
    <div class="fb-brand">OpenSolarPi</div>
    <div class="fb-title">{title}</div>
    <button class="fb-chip" onclick={toggleSkin} aria-pressed={skin === 'lcars'}>
      {skin === 'lcars' ? 'LCARS · Picard' : 'Clean room'}
    </button>
  </header>

  {#if drawerOpen}
    <button class="fb-backdrop" aria-label="Close menu" onclick={() => (drawerOpen = false)}></button>
    <nav class="fb-drawer" aria-label="Setup menu">
      <a href="/setup">Pair your phone</a>
      <a href="/?wizard=1">Guided setup</a>
      <a href="/?tailnet=1">Remote access</a>
      <a href="/">Dashboard</a>
      <p class="fb-drawer-note">
        Setup needs no password — your phone holds the owner credential
        from the QR claim. An optional admin password lives in
        Settings → Security.
      </p>
    </nav>
  {/if}

  <main class="fb-main">
    {@render children()}
  </main>
</div>

<style>
  .fb-shell {
    min-height: 100dvh;
    background: var(--bg, #f4f5f2);
    color: var(--text, #14171a);
  }
  .fb-shell.lcars {
    background: #000;
  }
  .fb-bar {
    height: 54px;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0 14px;
    background: var(--surface, #fff);
    border-bottom: 1px solid var(--border, rgba(17, 19, 21, 0.09));
    position: sticky;
    top: 0;
    z-index: 30;
  }
  .fb-shell.lcars .fb-bar {
    border-bottom: 4px solid var(--solar, #ff6753);
    background: #000;
  }
  .fb-burger {
    width: 48px;
    height: 48px;
    display: grid;
    place-content: center;
    gap: 5px;
    background: none;
    border: 1px solid var(--border-strong, rgba(17, 19, 21, 0.18));
    border-radius: 0;
    cursor: pointer;
  }
  .fb-burger span {
    display: block;
    width: 20px;
    height: 2px;
    background: var(--text, #14171a);
  }
  .fb-brand {
    font-weight: 700;
    letter-spacing: 0.04em;
  }
  .fb-title {
    color: var(--text-muted, #525b65);
    font-size: 14px;
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .fb-chip {
    min-height: 48px;
    padding: 6px 14px;
    border-radius: 999px;
    border: 1px solid var(--border-strong, rgba(17, 19, 21, 0.18));
    background: var(--surface-elevated, #eceee9);
    color: var(--text, #14171a);
    font-size: 13px;
    cursor: pointer;
    white-space: nowrap;
  }
  .fb-backdrop {
    position: fixed;
    inset: 54px 0 0 0;
    background: rgba(0, 0, 0, 0.35);
    border: none;
    z-index: 20;
    cursor: pointer;
  }
  .fb-drawer {
    position: fixed;
    top: 54px;
    left: 0;
    bottom: 0;
    width: min(300px, 82vw);
    background: var(--surface, #fff);
    border-right: 1px solid var(--border, rgba(17, 19, 21, 0.09));
    z-index: 25;
    display: flex;
    flex-direction: column;
    padding: 10px;
    gap: 4px;
  }
  .fb-drawer a {
    display: flex;
    align-items: center;
    min-height: 48px;
    padding: 0 12px;
    color: var(--text, #14171a);
    text-decoration: none;
    font-size: 15px;
    border-radius: 0;
  }
  .fb-drawer a:hover {
    background: var(--surface-elevated, #eceee9);
  }
  .fb-drawer-note {
    color: var(--text-muted, #525b65);
    font-size: 12.5px;
    padding: 10px 12px;
    margin: 0;
  }
  .fb-main :global(.btn) {
    min-height: 48px;
    border-radius: 0;
  }
  .fb-main :global(.panel) {
    border-radius: 0;
  }
  .fb-main :global(.input),
  .fb-main :global(.select) {
    min-height: 48px;
    border-radius: 0;
  }
</style>

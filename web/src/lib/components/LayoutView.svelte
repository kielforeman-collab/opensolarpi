<!--
  LayoutView — the layout-mode screen: picks the layout document for
  the active view (or the open settings subpage) and renders it with
  live data. The six screens + 14 settings subpages are the embedded
  LCARdS Studio v2 layouts (web/src/lib/layouts/).

  Control wiring (Phase 4 #25): this component owns the config
  documents, the staged edits, and the safety gates. Toggles/sliders
  stage edits locally; SAVE flushes them per config document
  (fetch-modify-save on the already-loaded docs). GEN START/STOP/
  EXERCISE and OTA rollback are two-tap: the first tap arms, the
  second fires — never a bare tap. The daemon also evaluates its
  AGS interlocks on the command.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import LayoutRenderer from './LayoutRenderer.svelte';
  import { applyPendingEdits } from '../layoutConfig';
  import {
    loadAllLayouts,
    stemForView,
    type ViewKey
  } from '../layout';
  import {
    fetchConfig,
    rollbackOtaVersion,
    saveConfig,
    saveOffGridConfig,
    savePluginsConfig,
    sendAgsCommand
  } from '../api';
  import type {
    AlertEventRecord,
    AppConfig,
    HistoryPoint,
    OffGridConfig,
    PluginsConfig,
    SiteSnapshot
  } from '../types';

  let {
    view,
    snap = null,
    snapshotAt = null,
    history = [],
    alertEvents = null,
    onViewChange,
    onOpenChat
  }: {
    view: ViewKey;
    snap: SiteSnapshot | null;
    snapshotAt: number | null;
    history?: HistoryPoint[];
    alertEvents?: AlertEventRecord[] | null;
    onViewChange: (view: ViewKey) => void;
    onOpenChat: () => void;
  } = $props();

  const layouts = loadAllLayouts();

  let settingsSubpage = $state<string | null>(null);
  // Leaving Settings closes any open subpage.
  $effect(() => {
    if (view !== 'settings') settingsSubpage = null;
  });

  const stem = $derived(
    view === 'settings' && settingsSubpage ? settingsSubpage : stemForView(view)
  );
  const doc = $derived(layouts.get(stem) ?? layouts.get(stemForView(view)));

  // --- Control wiring state (Phase 4 #25) ---
  let appConfig = $state<AppConfig | null>(null);
  let pending = $state<Record<string, unknown>>({});
  let armedAction = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let noticeTimer: ReturnType<typeof setTimeout> | null = null;

  function showNotice(msg: string): void {
    notice = msg;
    if (noticeTimer) clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => {
      notice = null;
    }, 5000);
  }

  async function loadConfigs(): Promise<void> {
    try {
      appConfig = await fetchConfig();
    } catch (e) {
      // Wired controls fall back to their authored values until the
      // config loads; the error is shown, not swallowed silently.
      showNotice(`Could not load config: ${(e as Error)?.message ?? e}`);
    }
  }

  onMount(() => {
    loadConfigs();
  });

  function handleStage(path: string, value: unknown): void {
    pending = { ...pending, [path]: value };
  }

  async function handleSave(): Promise<void> {
    if (Object.keys(pending).length === 0) {
      showNotice('Nothing to save.');
      return;
    }
    if (!appConfig) {
      showNotice('Config not loaded yet — try again in a moment.');
      return;
    }
    const docs = {
      app: appConfig as unknown as Record<string, unknown>,
      offgrid: appConfig.offgrid as unknown as Record<string, unknown>,
      plugins: appConfig.plugins as unknown as Record<string, unknown>
    };
    const updated = applyPendingEdits(pending, docs);
    const errors: string[] = [];
    let saved = 0;
    try {
      if (updated.app) {
        await saveConfig({ ...(updated.app as unknown as AppConfig) });
        saved += 1;
      }
      if (updated.offgrid) {
        await saveOffGridConfig(updated.offgrid as unknown as OffGridConfig);
        saved += 1;
      }
      if (updated.plugins) {
        await savePluginsConfig(updated.plugins as unknown as PluginsConfig);
        saved += 1;
      }
    } catch (e) {
      errors.push((e as Error)?.message ?? String(e));
    }
    if (errors.length === 0) {
      // Clear only the edits that saved (all of them, here).
      pending = {};
      await loadConfigs();
      showNotice(`Saved ${saved} section${saved === 1 ? '' : 's'}.`);
    } else {
      // Keep the edits staged so the user can retry.
      showNotice(`Save failed: ${errors.join('; ')}`);
    }
  }

  async function handleAgsCommand(command: string): Promise<void> {
    const action = `ags:${command}`;
    if (armedAction !== action) {
      armedAction = action;
      showNotice(
        `${command} is armed — press again to confirm. Generator commands always ask twice.`
      );
      return;
    }
    armedAction = null;
    try {
      const res = await sendAgsCommand(command as 'start' | 'stop' | 'exercise');
      showNotice(res.message);
    } catch (e) {
      showNotice(`AGS ${command} failed: ${(e as Error)?.message ?? e}`);
    }
  }

  async function handleOtaRollback(): Promise<void> {
    if (armedAction !== 'ota:rollback') {
      armedAction = 'ota:rollback';
      showNotice(
        'Rollback is armed — press again to confirm. The Pi will reboot to the previous image.'
      );
      return;
    }
    armedAction = null;
    try {
      await rollbackOtaVersion();
      showNotice('Rolling back to the previous image.');
    } catch (e) {
      showNotice(`OTA rollback failed: ${(e as Error)?.message ?? e}`);
    }
  }

  // Alert mode for the alert band: fault → red, generator/grid down → yellow.
  const alertMode = $derived.by<'green' | 'yellow' | 'red'>(() => {
    if (!snap) return 'green';
    const inv =
      snap.inverters.find((i) => i.model.includes('RX-12K')) ?? snap.inverters[0];
    if (inv && inv.fault_codes.length > 0) return 'red';
    if (inv && !inv.grid_present) return 'yellow';
    return 'green';
  });
</script>

{#if doc}
  <!-- Chat is not one of the Studio layout screens — it lives in the
       hand-coded shell — and the layout nav's CHAT item opens it. -->
  <LayoutRenderer
    {doc}
    {snap}
    {snapshotAt}
    {history}
    {alertMode}
    {alertEvents}
    activeView={view}
    appConfig={appConfig as unknown as Record<string, unknown> | null}
    offgridConfig={appConfig?.offgrid as unknown as Record<string, unknown> | null}
    pluginsConfig={appConfig?.plugins as unknown as Record<string, unknown> | null}
    {pending}
    {armedAction}
    {notice}
    onNavigate={(v) => {
      settingsSubpage = null;
      onViewChange(v);
    }}
    onSettingsSubpage={(s) => {
      settingsSubpage = s;
    }}
    onSettingsMenu={() => {
      settingsSubpage = null;
    }}
    onStage={handleStage}
    onSave={handleSave}
    onAgsCommand={handleAgsCommand}
    onOtaRollback={handleOtaRollback}
    {onOpenChat}
  />
{:else}
  <div class="layout-missing">
    Layout “{stem}” failed to load — check the console for the validation error.
  </div>
{/if}

<style>
  .layout-missing {
    padding: 24px;
    color: #e7442a;
    font-size: 14px;
  }
</style>

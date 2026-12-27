<script lang="ts">
  import type { StripAlert } from '../appDerived';
  import type { PhonePage, View ,
    SettingsSection
  } from '../mobileNav';
  // App shell StatusStrip — split from App.svelte (Phase 2.2). State lives in App; bindable props preserve it.
  import { type SiteSnapshot } from '../types';
  let {
    clockTime,
    goView,
    isMockupLayout,
    resolveAlert,
    snap = $bindable(),
    stripState,
    topAlert,
    topAlertEventId,
    updatedSecs,
    wsConnected = $bindable(),
  }: {
    clockTime: string;
    goView: (view: View, section?: SettingsSection) => void;
    isMockupLayout: boolean;
    resolveAlert: (id: number) => Promise<void>;
    snap: SiteSnapshot | null;
    stripState: { word: string; sub: string };
    topAlert: StripAlert | null;
    topAlertEventId: number | null;
    updatedSecs: number;
    wsConnected: boolean;
  } = $props();
</script>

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

<script lang="ts">
  // Setup wizard LiveStep — split from SetupWizard.svelte (Phase 2.2). State lives in the wizard shell; bindable props preserve it across steps.
  import { type TailscaleLoginStatus } from '../../types';
  let {
    claimedSite = $bindable(),
    tsLogin = $bindable(),
  }: {
    claimedSite: string | null;
    tsLogin: TailscaleLoginStatus | null;
  } = $props();
</script>

    <section class="panel">
      <h2>Live data</h2>
      <p>
        Setup is done{claimedSite ? ` for ${claimedSite}` : ''}. Your dashboard
        now shows live solar, battery and load data — updated every 2 seconds
        over the local connection.
      </p>
      <div class="actions">
        <a class="btn primary" href="/">Open the live dashboard →</a>
        {#if tsLogin?.state !== 'connected'}
          <a class="btn" href="/?tailnet=1">Set up remote access</a>
        {/if}
      </div>
      <p class="fine">
        If the dashboard shows “Connecting…”, the Pi may still be joining
        your Wi-Fi — give it a minute, then refresh.
      </p>
    </section>

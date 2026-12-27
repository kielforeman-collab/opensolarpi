<script lang="ts">
  // Setup wizard InstallStep — split from SetupWizard.svelte (Phase 2.2). State lives in the wizard shell; bindable props preserve it across steps.
  let {
    back,
    installDone = $bindable(),
    installPromptEvent = $bindable(),
    isIos,
    isStandalone,
    next,
  }: {
    back: () => void;
    installDone: boolean;
    installPromptEvent: any;
    isIos: boolean;
    isStandalone: boolean;
    next: () => void;
  } = $props();

  async function promptInstall() {
    if (!installPromptEvent) return;
    try {
      installPromptEvent.prompt();
      const choice = await installPromptEvent.userChoice;
      if (choice?.outcome === 'accepted') installDone = true;
      installPromptEvent = null;
    } catch {
      // prompt dismissed; A2HS guidance below still applies
    }
  }
</script>

    <section class="panel">
      <h2>Install the app</h2>
      {#if isStandalone || installDone}
        <p>✓ Installed — you are running the app.</p>
      {:else if installPromptEvent}
        <p>
          Install OpenSolarPi on this phone so setup (and live data) is
          one tap away. This comes before remote access — the phone gets
          the app first.
        </p>
        <div class="actions">
          <button class="btn primary" onclick={promptInstall}>Install app</button>
        </div>
      {:else if isIos}
        <p>
          On iPhone: tap <strong>Share</strong> in Safari, then
          <strong>Add to Home Screen</strong>. That installs the app —
          no App Store, no account.
        </p>
      {:else}
        <p>
          Use your browser’s menu → <strong>Install app</strong> /
          <strong>Add to Home screen</strong>. That installs the app —
          no app store, no account.
        </p>
      {/if}
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        <button class="btn primary" onclick={next}>Continue →</button>
      </div>
    </section>

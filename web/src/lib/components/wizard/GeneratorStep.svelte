<script lang="ts">
  // Setup wizard GeneratorStep — split from SetupWizard.svelte (Phase 2.2). State lives in the wizard shell; bindable props preserve it across steps.
  let {
    back,
    hasGenerator = $bindable(),
    next,
  }: {
    back: () => void;
    hasGenerator: boolean | null;
    next: () => void;
  } = $props();
</script>

    <section class="panel">
      <h2>Generator?</h2>
      <p>Do you have a generator connected to this system?</p>
      <div class="actions gen-actions">
        <button class="btn" class:primary={hasGenerator === true} onclick={() => (hasGenerator = true)}>Yes</button>
        <button class="btn" class:primary={hasGenerator === false} onclick={() => (hasGenerator = false)}>No generator</button>
      </div>
      <p class="fine">
        That is all setup asks. Auto-start (AGS) and dry-contact detail
        live in Settings → Power → Generator, and generator control
        stays locked/read-only until the wiring is verified on real
        hardware.
      </p>
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        <button class="btn primary" onclick={next} disabled={hasGenerator === null}>Continue →</button>
      </div>
    </section>

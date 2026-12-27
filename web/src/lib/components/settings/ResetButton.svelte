<script lang="ts">
  // Two-step reset-to-defaults primitive (Phase 2.2): first tap arms
  // (shell owns dangerArmed), second tap applies to the draft only.
  let {
    label,
    armed,
    busy,
    onclick
  }: {
    label: string;
    armed: boolean;
    busy: boolean;
    onclick: () => void;
  } = $props();
</script>

<div class="danger-zone">
  <button class="btn sm" style="color:var(--danger);" {onclick} disabled={busy}>
    {armed ? 'Confirm reset — draft only, Save applies' : `Reset ${label} to defaults…`}
  </button>
</div>

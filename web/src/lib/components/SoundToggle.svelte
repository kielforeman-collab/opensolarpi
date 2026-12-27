<script lang="ts">
  import { soundEnabled, setSoundEnabled } from '../sounds';

  /**
   * LCARS sound toggle — the only place sounds can be turned on.
   * Rendered by the app shell ONLY when the LCARS theme is active, so
   * sounds stay an LCARS-only feature. Off by default (see sounds.ts);
   * enabling it here is a user gesture, so the AudioContext can start
   * and a confirmation chirp plays immediately.
   */
  let on = $state(false);
  // Return the unsubscribe as the effect cleanup — the old bare
  // subscribe leaked one subscription per mount (theme switches).
  $effect(() => soundEnabled.subscribe((v) => (on = v)));
</script>

<button
  class="status-chip mono"
  style="cursor:pointer; border-color:var(--solar);"
  aria-pressed={on}
  title={on
    ? 'LCARS sounds on — click to mute (synthesized beeps, no recordings)'
    : 'LCARS sounds off — click to enable synthesized beeps'}
  onclick={() => setSoundEnabled(!on)}
>
  {on ? 'SOUND ON' : 'SOUND OFF'}
</button>

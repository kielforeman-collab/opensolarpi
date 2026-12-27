<script lang="ts">
  // Settings display group — split from Settings.svelte (Phase 2.2). State lives in the shell; bindable props preserve it across group switches.
  import ThemePicker from '../ThemePicker.svelte';

  import {
    type ThemePlugin
  } from '../../themes';
  import SettingsPanel from './SettingsPanel.svelte';

  let {
    onThemeSelect,
    theme,
  }: {
    onThemeSelect: (id: string) => void;
    theme: ThemePlugin;
  } = $props();
</script>

    <SettingsPanel title="Appearance">
  {#snippet sub()}
            Display theme for the 10-inch touchscreen. The choice is saved on this device and
            applied before first paint, so the app never flashes back to the wrong theme.
          {/snippet}
      <div style="display:flex; gap:12px; align-items:center; flex-wrap:wrap;">
        <ThemePicker {theme} onSelect={onThemeSelect} />
        <span class="kpi-meta">Current theme: <strong>{theme.name}</strong> — {theme.description}</span>
      </div>
      <p class="kpi-meta" style="margin-top:12px;">
        Tap targets are 44px minimum (48px on coarse pointers) and nothing depends on hover, so
        every control works with a fingertip.
      </p>
    </SettingsPanel>
    <div class="pagehead" style="margin-bottom:14px;">
      <div>
        <h1 style="font-size:18px; margin:0;">Voice</h1>
        <p style="margin:3px 0 0;">
          Offline only — no cloud provider, no API key. Voice lives in the
          title bar on every page: the mic button talks to the Pi
          (push-to-talk), and the bar shows whether the Pi's always-on
          "hey Jarvis" listener is running. The browser itself never
          wake-word listens; that is the Pi-side
          <span class="mono">opensolarpi-voice listen</span> process.
        </p>
      </div>
    </div>
    <p class="kpi-meta" style="margin-bottom:12px;">
      Voice itself (wake word, microphone, speaker, Piper voice) is
      configured on the Pi in <span class="mono">voice.toml</span>.
      Typed questions in the title bar need a daemon text route — the
      turn endpoint only accepts audio today.
    </p>

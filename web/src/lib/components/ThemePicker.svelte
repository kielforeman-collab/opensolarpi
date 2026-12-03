<script lang="ts">
  import { THEMES, type ThemePlugin } from '../themes';

  let { theme, onSelect }: { theme: ThemePlugin; onSelect: (id: string) => void } = $props();

  let open = $state(false);

  function pick(id: string) {
    onSelect(id);
    open = false;
  }
</script>

<div class="theme-picker">
  <button
    class="btn theme-picker-btn"
    type="button"
    aria-haspopup="listbox"
    aria-expanded={open}
    onclick={() => (open = !open)}
    title="Change display theme"
  >
    <span class="theme-swatch" aria-hidden="true">
      <span style="background:{theme.vars['--solar']}"></span>
      <span style="background:{theme.vars['--battery']}"></span>
      <span style="background:{theme.vars['--grid']}"></span>
    </span>
    <span class="theme-picker-name">{theme.name}</span>
  </button>

  {#if open}
    <div class="theme-menu" role="listbox" aria-label="Display themes">
      {#each THEMES as t}
        <button
          type="button"
          class="theme-option"
          class:active={t.id === theme.id}
          role="option"
          aria-selected={t.id === theme.id}
          onclick={() => pick(t.id)}
        >
          <span class="theme-swatch" aria-hidden="true">
            <span style="background:{t.vars['--solar']}"></span>
            <span style="background:{t.vars['--battery']}"></span>
            <span style="background:{t.vars['--grid']}"></span>
          </span>
          <span class="theme-option-text">
            <span class="theme-option-name">{t.name}</span>
            <span class="theme-option-desc">{t.description}</span>
          </span>
          {#if t.id === theme.id}
            <span class="theme-option-check" aria-hidden="true">✓</span>
          {/if}
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .theme-picker {
    position: relative;
  }
  .theme-picker-btn {
    min-height: 48px;
    padding: 6px 14px;
  }
  .theme-swatch {
    display: inline-flex;
    gap: 3px;
    align-items: center;
  }
  .theme-swatch span {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 1px solid var(--border-strong);
  }
  .theme-picker-name {
    font-weight: 600;
  }
  .theme-menu {
    position: absolute;
    right: 0;
    top: calc(100% + 8px);
    z-index: 60;
    min-width: 320px;
    max-width: min(92vw, 380px);
    background: var(--surface);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.45);
  }
  .theme-option {
    appearance: none;
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    min-height: 56px;
    padding: 10px 12px;
    background: transparent;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    color: var(--text);
    font-family: inherit;
    text-align: left;
    cursor: pointer;
  }
  .theme-option.active {
    border-color: var(--solar);
    background: var(--surface-elevated);
  }
  .theme-option-text {
    display: flex;
    flex-direction: column;
    gap: 1px;
    flex: 1;
    min-width: 0;
  }
  .theme-option-name {
    font-size: 14px;
    font-weight: 600;
  }
  .theme-option-desc {
    font-size: 12px;
    color: var(--text-muted);
    white-space: normal;
  }
  .theme-option-check {
    color: var(--solar);
    font-weight: 700;
    font-size: 16px;
  }
</style>

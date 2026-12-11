<script lang="ts">
  import { onMount } from 'svelte';
  import { fetchTariffPresets, saveTariff } from '../api';
  import type { AppConfig, TariffConfig } from '../types';

  /**
   * Grid-tied tariff editor (Settings → Power → Grid-Tied).
   *
   * Time-of-use is a grid/utility concern (e.g. BC Hydro), so it lives
   * in its own submenu out of the off-grid flow. US 1:1 net metering
   * was dropped (Dec 8 direction): the backend field stays for stored
   * configs, but it is no longer selectable here — saving a legacy
   * 1:1 config switches it to net billing, with a warning shown.
   * Canada first: CAD is the first currency choice.
   */
  let {
    config,
    onConfigUpdated
  }: {
    config: AppConfig;
    onConfigUpdated: () => void;
  } = $props();

  let presets = $state<TariffConfig[]>([]);
  let tariffMsg = $state<string | null>(null);
  let saving = $state(false);

  const legacyNetMetering = $derived(config.tariff.nem_mode === 'net_metering1_to1');

  onMount(() => {
    fetchTariffPresets()
      .then((pr) => {
        // US 1:1 net-metering preset is gone with the mode itself.
        presets = pr.filter((p) => p.nem_mode !== 'net_metering1_to1');
      })
      .catch(() => (presets = []));
  });

  function applyPreset(p: TariffConfig) {
    config.tariff = JSON.parse(JSON.stringify(p));
  }

  async function handleSaveTariff() {
    if (legacyNetMetering) config.tariff.nem_mode = 'net_billing';
    saving = true;
    try {
      config.tariff = await saveTariff(config.tariff);
      onConfigUpdated();
      tariffMsg = `Saved "${config.tariff.plan_name}". Resample totals from Energy to recalculate historical cost rows.`;
    } catch (e: any) {
      tariffMsg = `Save failed: ${e?.message}`;
    } finally {
      saving = false;
    }
  }

  function addTouPeriod() {
    config.tariff.periods = [
      ...config.tariff.periods,
      {
        name: 'Mid-Peak',
        start_hour: 14,
        end_hour: 16,
        weekdays_only: true,
        months: [],
        import_rate_usd: 0.32,
        export_rate_usd: 0.08
      }
    ];
  }
</script>

<div style="display:flex; gap:6px; flex-wrap:wrap; margin-bottom:12px; align-items:center;">
  <span class="panel-sub">Utility presets:</span>
  {#each presets as p}
    <button class="btn sm" onclick={() => applyPreset(p)}>{p.plan_name.split('(')[0].trim()}</button>
  {/each}
</div>

{#if legacyNetMetering}
  <p class="kpi-meta" style="margin-bottom:12px;">
    This plan used US 1:1 net metering, which OpenSolarPi no longer offers. Saving switches it
    to net billing (separate export rate) — check the export credit below first.
  </p>
{/if}

<div class="field-grid" style="margin-bottom:12px;">
  <div class="field">
    <label for="t-name">Utility Plan Name</label>
    <input id="t-name" class="input" bind:value={config.tariff.plan_name} />
  </div>
  <div class="field">
    <label for="t-currency">Currency</label>
    <select id="t-currency" class="select" bind:value={config.tariff.currency}>
      <option value="CAD">CAD — Canadian dollar</option>
      <option value="USD">USD — US dollar</option>
    </select>
  </div>
  <div class="field">
    <label for="t-nem">Export Mode</label>
    <select id="t-nem" class="select" bind:value={config.tariff.nem_mode}>
      <option value="net_billing">Net Billing (Separate Export Rate)</option>
      <option value="zero_export">Zero Export ($0.00 Credit)</option>
    </select>
  </div>
  <div class="field">
    <label for="t-imp">Base Off-Peak Import ($/kWh)</label>
    <input id="t-imp" class="input mono" type="number" step="0.01" bind:value={config.tariff.default_import_rate_usd} />
  </div>
  <div class="field">
    <label for="t-exp">Base Export Credit ($/kWh)</label>
    <input id="t-exp" class="input mono" type="number" step="0.01" bind:value={config.tariff.default_export_rate_usd} />
  </div>
  <div class="field">
    <label for="t-fix">Fixed Daily Meter Charge ($/day)</label>
    <input id="t-fix" class="input mono" type="number" step="0.05" bind:value={config.tariff.fixed_daily_charge_usd} />
  </div>
</div>

<div class="table-wrap" style="margin-bottom:10px;">
  <table>
    <thead>
      <tr>
        <th>Tier Name</th>
        <th>Start Hr</th>
        <th>End Hr</th>
        <th>Weekdays Only</th>
        <th>Import $/kWh</th>
        <th>Export $/kWh</th>
        <th></th>
      </tr>
    </thead>
    <tbody>
      {#each config.tariff.periods as p, idx}
        <tr>
          <td><input class="input" style="width:130px;" bind:value={p.name} /></td>
          <td><input class="input mono" style="width:65px;" type="number" min="0" max="23" bind:value={p.start_hour} /></td>
          <td><input class="input mono" style="width:65px;" type="number" min="0" max="23" bind:value={p.end_hour} /></td>
          <td><input type="checkbox" bind:checked={p.weekdays_only} /></td>
          <td><input class="input mono" style="width:80px;" type="number" step="0.01" bind:value={p.import_rate_usd} /></td>
          <td><input class="input mono" style="width:80px;" type="number" step="0.01" bind:value={p.export_rate_usd} /></td>
          <td>
            <button
              class="btn sm"
              style="color:var(--danger);"
              onclick={() => (config.tariff.periods = config.tariff.periods.filter((_, i) => i !== idx))}
            >
              ×
            </button>
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
</div>

<div style="display:flex; gap:8px; align-items:center; flex-wrap:wrap;">
  <button class="btn sm" onclick={addTouPeriod}>+ Add Time-of-Use Window</button>
  <button class="btn sm primary" onclick={handleSaveTariff} disabled={saving}>Save Grid-Tied Tariff</button>
  {#if tariffMsg}
    <span class="kpi-meta mono" style="color:var(--battery);">{tariffMsg}</span>
  {/if}
</div>

<script lang="ts">
  import { onMount } from 'svelte';
  import {
    deleteAutomation,
    evaluateAutomations,
    fetchAutomations,
    fetchAutomationsAudit,
    fetchSettings,
    saveAutomation,
    updateAutomation
  } from '../api';
  import type {
    AutomationAuditRecord,
    AutomationRule,
    CompareOp,
    DeviceSettingState,
    RuleAction,
    RuleCondition,
    RuleEvalPreview,
    RuleRuntimeState
  } from '../types';

  let rules = $state<AutomationRule[]>([]);
  let states = $state<Record<string, RuleRuntimeState>>({});
  let audits = $state<AutomationAuditRecord[]>([]);
  let previews = $state<RuleEvalPreview[] | null>(null);
  let availableSettings = $state<DeviceSettingState[]>([]);
  let showEditor = $state(false);
  let statusMsg = $state<string | null>(null);

  // Rule editor form state
  let editId = $state('');
  let editName = $state('');
  let editDesc = $state('');
  let editPriority = $state(10);
  let editLogic = $state<'and' | 'or'>('and');
  let editDwell = $state(15);
  let editCooldown = $state(180);
  let editDryRun = $state(true);
  let editEnabled = $state(true);

  // Single-click structured condition & action builder
  let condKind = $state<string>('battery_soc');
  let condOp = $state<CompareOp>('lt');
  let condVal = $state<number>(25);
  let condHyst = $state<number>(3);
  let condStartHr = $state<number>(16);
  let condEndHr = $state<number>(21);
  let condWeekdays = $state<boolean>(true);
  let condTouName = $state<string>('Peak');
  let condGridExpected = $state<boolean>(false);
  let editConditions = $state<RuleCondition[]>([]);

  let actKind = $state<string>('set_inverter_setting');
  let actDevice = $state<string>('inverter_1');
  let actSettingKey = $state<string>('grid_charge_enable');
  let actSettingVal = $state<number>(1);
  let actAlertSev = $state<string>('warning');
  let actAlertTitle = $state<string>('OpenSolarPi Rule Alert');
  let actAlertMsg = $state<string>('Automation rule triggered.');
  let actAlertClear = $state<boolean>(true);
  let actWebhookUrl = $state<string>('https://example.local/hook');
  let actMqttTopic = $state<string>('automation/event');
  let actMqttPayload = $state<string>('triggered');
  let editActions = $state<RuleAction[]>([]);

  async function refreshAll() {
    const [auto, au, sr] = await Promise.all([
      fetchAutomations(),
      fetchAutomationsAudit(),
      fetchSettings().catch(() => null)
    ]);
    rules = auto.rules;
    const map: Record<string, RuleRuntimeState> = {};
    for (const s of auto.states) {
      map[s.rule_id] = s;
    }
    states = map;
    audits = au;
    if (sr) {
      availableSettings = sr.settings;
    }
  }

  function startEditRule(rule: AutomationRule) {
    editId = rule.id;
    editName = rule.name;
    editDesc = rule.description;
    editPriority = rule.priority;
    editLogic = rule.logic;
    editDwell = rule.min_dwell_s;
    editCooldown = rule.cooldown_s;
    editDryRun = rule.dry_run;
    editEnabled = rule.enabled;
    editConditions = JSON.parse(JSON.stringify(rule.conditions));
    editActions = JSON.parse(JSON.stringify(rule.actions));
    showEditor = true;
  }

  function startNewRule() {
    editId = '';
    editName = 'Evening Peak Reserve Guard';
    editDesc = 'Keep battery above reserve during Peak TOU';
    editPriority = 10;
    editLogic = 'and';
    editDwell = 15;
    editCooldown = 300;
    editDryRun = true;
    editEnabled = true;
    editConditions = [{ type: 'battery_soc', op: 'lt', value: 30, hysteresis: 4 }];
    editActions = [
      { type: 'set_inverter_setting', device_id: 'inverter_1', setting_key: 'grid_charge_enable', value: 1 }
    ];
    showEditor = true;
  }

  function addCondition() {
    let c: RuleCondition;
    if (condKind === 'time_window') {
      c = {
        type: 'time_window',
        start_hour: Number(condStartHr),
        end_hour: Number(condEndHr),
        weekdays_only: condWeekdays
      };
    } else if (condKind === 'tou_period') {
      c = { type: 'tou_period', period_name: condTouName, negate: false };
    } else if (condKind === 'grid_present') {
      c = { type: 'grid_present', expected: condGridExpected };
    } else {
      c = {
        type: condKind as any,
        op: condOp,
        value: Number(condVal),
        hysteresis: Number(condHyst)
      };
    }
    editConditions = [...editConditions, c];
  }

  function addAction() {
    let a: RuleAction;
    if (actKind === 'set_inverter_setting') {
      a = {
        type: 'set_inverter_setting',
        device_id: actDevice,
        setting_key: actSettingKey,
        value: Number(actSettingVal)
      };
    } else if (actKind === 'send_alert') {
      a = {
        type: 'send_alert',
        severity: actAlertSev,
        title: actAlertTitle,
        message: actAlertMsg,
        notify_on_clear: actAlertClear
      };
    } else if (actKind === 'webhook') {
      a = { type: 'webhook', url: actWebhookUrl };
    } else {
      a = { type: 'mqtt_publish', topic: actMqttTopic, payload: actMqttPayload };
    }
    editActions = [...editActions, a];
  }

  async function handleSaveRule() {
    if (!editName.trim() || editConditions.length === 0 || editActions.length === 0) {
      statusMsg = 'Rule needs a name, at least 1 condition, and at least 1 action.';
      return;
    }
    const rule: AutomationRule = {
      id: editId,
      name: editName.trim(),
      description: editDesc.trim(),
      enabled: editEnabled,
      priority: Number(editPriority),
      logic: editLogic,
      conditions: editConditions,
      actions: editActions,
      min_dwell_s: Number(editDwell),
      cooldown_s: Number(editCooldown),
      dry_run: editDryRun
    };
    // Editing an existing rule uses PUT /api/v1/automations/:id; a blank
    // id means a new rule (POST assigns one server-side).
    if (editId) {
      await updateAutomation(editId, rule);
    } else {
      await saveAutomation(rule);
    }
    showEditor = false;
    statusMsg = `Saved rule "${rule.name}".`;
    setTimeout(() => (statusMsg = null), 3000);
    await refreshAll();
  }

  async function toggleRuleField(rule: AutomationRule, field: 'enabled' | 'dry_run') {
    const updated: AutomationRule = { ...rule, [field]: !rule[field] };
    await updateAutomation(rule.id, updated);
    await refreshAll();
  }

  async function handleDelete(id: string) {
    await deleteAutomation(id);
    await refreshAll();
  }

  async function handlePreviewAll() {
    const res = await evaluateAutomations();
    previews = res.previews;
  }

  function fmtCondition(c: RuleCondition): string {
    switch (c.type) {
      case 'time_window':
        return `Time ${String(c.start_hour).padStart(2, '0')}:00–${String(c.end_hour).padStart(2, '0')}:00${c.weekdays_only ? ' (wkday)' : ''}`;
      case 'tou_period':
        return `TOU ${c.negate ? '≠' : '='} ${c.period_name}`;
      case 'grid_present':
        return c.expected ? 'Grid Present' : 'Grid Outage';
      default:
        return `${c.type} ${c.op} ${c.value}${c.hysteresis ? ` (±${c.hysteresis})` : ''}`;
    }
  }

  function fmtAction(a: RuleAction): string {
    switch (a.type) {
      case 'set_inverter_setting':
        return `Set ${a.device_id}.${a.setting_key} = ${a.value}`;
      case 'send_alert':
        return `Alert [${a.severity}] ${a.title}`;
      case 'webhook':
        return `Webhook ${a.url}`;
      case 'mqtt_publish':
        return `MQTT ${a.topic} = ${a.payload}`;
    }
  }

  const settingsForSelectedDevice = $derived(
    availableSettings.filter((s) => s.device_id === actDevice)
  );

  onMount(() => {
    refreshAll();
  });
</script>

<section class="panel">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">Local On-Device Automation Rule Engine</h2>
      <div class="panel-sub">
        Evaluated locally every 5 seconds with zero internet dependency · Hysteresis, dwell timers, priority order & dry-run simulation
      </div>
    </div>
    <div style="display:flex; gap:8px; flex-wrap:wrap;">
      <button class="btn sm" onclick={handlePreviewAll}>Dry-Run Preview All</button>
      <button class="btn sm" onclick={refreshAll}>Refresh</button>
      <button class="btn sm primary" onclick={startNewRule}>+ New Rule</button>
    </div>
  </div>

  {#if statusMsg}
    <div class="kpi-meta mono" style="margin-bottom:12px; color:var(--battery);">{statusMsg}</div>
  {/if}

  {#if rules.length === 0}
    <p class="panel-sub">No automation rules configured yet. Click <strong>+ New Rule</strong> to build one.</p>
  {:else}
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>Pri</th>
            <th>Rule & Live Status</th>
            <th>Conditions</th>
            <th>Actions</th>
            <th>Guardrails</th>
            <th>Controls</th>
          </tr>
        </thead>
        <tbody>
          {#each rules as rule (rule.id)}
            {@const st = states[rule.id]}
            <tr>
              <td class="mono" style="font-weight:600;">P{rule.priority}</td>
              <td>
                <div style="display:flex; align-items:center; gap:8px; flex-wrap:wrap;">
                  <strong>{rule.name}</strong>
                  {#if !rule.enabled}
                    <span class="badge muted">DISABLED</span>
                  {:else if st?.active}
                    <span class="badge active">ACTIVE</span>
                  {:else if st?.condition_met}
                    <span class="badge dwell">DWELL {st.dwell_elapsed_s}/{rule.min_dwell_s}s</span>
                  {:else}
                    <span class="badge muted">IDLE</span>
                  {/if}
                  {#if rule.dry_run}
                    <span class="badge dry">DRY-RUN</span>
                  {/if}
                </div>
                {#if rule.description}
                  <div class="panel-sub" style="margin-top:3px;">{rule.description}</div>
                {/if}
                {#if st?.last_outcome}
                  <div class="panel-sub mono" style="margin-top:3px; color:var(--grid);">
                    Triggers: {st.trigger_count} · {st.last_outcome}
                  </div>
                {/if}
              </td>
              <td class="mono" style="font-size:12px;">
                <div style="color:var(--text-faint); margin-bottom:2px;">{rule.logic.toUpperCase()}</div>
                {#each rule.conditions as c}
                  <div>• {fmtCondition(c)}</div>
                {/each}
              </td>
              <td class="mono" style="font-size:12px;">
                {#each rule.actions as a}
                  <div>→ {fmtAction(a)}</div>
                {/each}
              </td>
              <td class="mono" style="font-size:12px;">
                <div>Dwell: {rule.min_dwell_s}s</div>
                <div class="panel-sub">Cooldown: {rule.cooldown_s}s</div>
              </td>
              <td>
                <div style="display:flex; gap:6px; flex-wrap:wrap;">
                  <button class="btn sm primary" onclick={() => startEditRule(rule)}>Edit</button>
                  <button class="btn sm" onclick={() => toggleRuleField(rule, 'enabled')}>
                    {rule.enabled ? 'Disable' : 'Enable'}
                  </button>
                  <button class="btn sm" onclick={() => toggleRuleField(rule, 'dry_run')}>
                    {rule.dry_run ? 'Go Live' : 'Dry-Run'}
                  </button>
                  <button class="btn sm" style="color:var(--danger);" onclick={() => handleDelete(rule.id)}>
                    Delete
                  </button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

{#if previews}
  <section class="panel" style="border-color: var(--grid);">
    <div class="panel-header">
      <div>
        <h3 class="panel-title">Live Dry-Run Simulation Preview</h3>
        <div class="panel-sub">Evaluated against current telemetry, active US TOU period, and PV forecast (zero hardware writes)</div>
      </div>
      <button class="btn sm" onclick={() => (previews = null)}>Dismiss</button>
    </div>
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>Rule</th>
            <th>Match</th>
            <th>Condition Evaluation</th>
            <th>Planned Actions</th>
            <th>Verdict</th>
          </tr>
        </thead>
        <tbody class="mono" style="font-size:12px;">
          {#each previews as p}
            <tr>
              <td><strong>{p.rule_name}</strong> (P{p.priority})</td>
              <td style="color:{p.matched ? 'var(--battery)' : 'var(--text-muted)'}; font-weight:600;">
                {p.matched ? 'TRUE' : 'FALSE'}
              </td>
              <td>
                {#each p.condition_details as d}
                  <div>{d}</div>
                {/each}
              </td>
              <td>
                {#each p.planned_actions as a}
                  <div>{a}</div>
                {/each}
              </td>
              <td>{p.reason}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  </section>
{/if}

{#if showEditor}
  <section class="panel" style="border-color: var(--solar);">
    <div class="panel-header">
      <div>
        <h3 class="panel-title">Create Local Automation Rule</h3>
        <div class="panel-sub">Combine Time, US TOU, SOC, Power, Grid Outage, and PV Forecast conditions</div>
      </div>
      <button class="btn sm" onclick={() => (showEditor = false)}>Cancel</button>
    </div>

    <div class="field-grid" style="margin-bottom:14px;">
      <div class="field">
        <label for="rule-name">Rule Name</label>
        <input id="rule-name" class="input" bind:value={editName} />
      </div>
      <div class="field">
        <label for="rule-desc">Description</label>
        <input id="rule-desc" class="input" bind:value={editDesc} />
      </div>
      <div class="field">
        <label for="rule-pri">Priority (1 = highest)</label>
        <input id="rule-pri" class="input mono" type="number" bind:value={editPriority} />
      </div>
      <div class="field">
        <label for="rule-logic">Condition Logic</label>
        <select id="rule-logic" class="select" bind:value={editLogic}>
          <option value="and">ALL conditions match (AND)</option>
          <option value="or">ANY condition matches (OR)</option>
        </select>
      </div>
      <div class="field">
        <label for="rule-dwell">Min Dwell (seconds)</label>
        <input id="rule-dwell" class="input mono" type="number" min="0" bind:value={editDwell} />
      </div>
      <div class="field">
        <label for="rule-cool">Retrigger Cooldown (s)</label>
        <input id="rule-cool" class="input mono" type="number" min="0" bind:value={editCooldown} />
      </div>
    </div>

    <div style="display:flex; gap:16px; margin-bottom:16px; font-size:13px;">
      <label><input type="checkbox" bind:checked={editEnabled} /> Enabled</label>
      <label><input type="checkbox" bind:checked={editDryRun} /> Dry-Run Simulation Mode (recommended first)</label>
    </div>

    <!-- Conditions Builder -->
    <div class="subbox">
      <div class="panel-title" style="margin-bottom:8px;">Conditions ({editConditions.length})</div>
      <div class="field-grid" style="margin-bottom:10px;">
        <div class="field">
          <label for="c-kind">Condition Type</label>
          <select id="c-kind" class="select" bind:value={condKind}>
            <option value="battery_soc">Battery SOC (%)</option>
            <option value="battery_voltage">Battery Voltage (V)</option>
            <option value="pv_power">PV Power (W)</option>
            <option value="load_power">Total Load (W)</option>
            <option value="forecast_remaining_today_kwh">PV Forecast Remaining Today (kWh)</option>
            <option value="forecast_tomorrow_kwh">PV Forecast Tomorrow (kWh)</option>
            <option value="tou_period">US TOU Rate Period</option>
            <option value="time_window">Time of Day Window</option>
            <option value="grid_present">Utility Grid Present / Outage</option>
          </select>
        </div>

        {#if condKind === 'time_window'}
          <div class="field">
            <label for="c-sh">Start Hour (0-23)</label>
            <input id="c-sh" class="input mono" type="number" min="0" max="23" bind:value={condStartHr} />
          </div>
          <div class="field">
            <label for="c-eh">End Hour (0-23)</label>
            <input id="c-eh" class="input mono" type="number" min="0" max="23" bind:value={condEndHr} />
          </div>
          <div class="field">
            <label for="c-wk">Days</label>
            <select id="c-wk" class="select" value={String(condWeekdays)} onchange={(e) => (condWeekdays = (e.currentTarget as HTMLSelectElement).value === 'true')}>
              <option value="true">Weekdays Only</option>
              <option value="false">Every Day</option>
            </select>
          </div>
        {:else if condKind === 'tou_period'}
          <div class="field">
            <label for="c-tou">Period Name</label>
            <input id="c-tou" class="input" bind:value={condTouName} placeholder="Peak / Off-Peak / Super Off-Peak" />
          </div>
        {:else if condKind === 'grid_present'}
          <div class="field">
            <label for="c-grid">Expected State</label>
            <select id="c-grid" class="select" value={String(condGridExpected)} onchange={(e) => (condGridExpected = (e.currentTarget as HTMLSelectElement).value === 'true')}>
              <option value="false">Grid Outage (Disconnected)</option>
              <option value="true">Grid Connected</option>
            </select>
          </div>
        {:else}
          <div class="field">
            <label for="c-op">Operator</label>
            <select id="c-op" class="select" bind:value={condOp}>
              <option value="lt">&lt;</option>
              <option value="lte">&lt;=</option>
              <option value="gt">&gt;</option>
              <option value="gte">&gt;=</option>
            </select>
          </div>
          <div class="field">
            <label for="c-val">Threshold</label>
            <input id="c-val" class="input mono" type="number" step="0.5" bind:value={condVal} />
          </div>
          <div class="field">
            <label for="c-hyst">Hysteresis Band</label>
            <input id="c-hyst" class="input mono" type="number" step="0.5" min="0" bind:value={condHyst} />
          </div>
        {/if}
      </div>
      <button class="btn sm" onclick={addCondition}>+ Add Condition</button>

      {#if editConditions.length > 0}
        <div style="margin-top:10px; display:flex; gap:6px; flex-wrap:wrap;">
          {#each editConditions as c, idx}
            <span class="status-chip mono">
              {fmtCondition(c)}
              <button
                style="background:none; border:none; color:var(--danger); cursor:pointer; padding:0 2px;"
                onclick={() => (editConditions = editConditions.filter((_, i) => i !== idx))}
              >
                ×
              </button>
            </span>
          {/each}
        </div>
      {/if}
    </div>

    <!-- Actions Builder -->
    <div class="subbox" style="margin-top:12px;">
      <div class="panel-title" style="margin-bottom:8px;">Actions ({editActions.length})</div>
      <div class="field-grid" style="margin-bottom:10px;">
        <div class="field">
          <label for="a-kind">Action Type</label>
          <select id="a-kind" class="select" bind:value={actKind}>
            <option value="set_inverter_setting">Set Inverter Setting (Verified Write)</option>
            <option value="send_alert">Send Deduplicated Alert</option>
            <option value="webhook">Trigger Webhook</option>
            <option value="mqtt_publish">Publish MQTT Message</option>
          </select>
        </div>

        {#if actKind === 'set_inverter_setting'}
          <div class="field">
            <label for="a-dev">Inverter</label>
            <select id="a-dev" class="select mono" bind:value={actDevice}>
              <option value="inverter_1">inverter_1 (RUiXU RX-12K)</option>
              <option value="inverter_2">inverter_2 (EG4 12000XP)</option>
            </select>
          </div>
          <div class="field">
            <label for="a-key">Setting Key</label>
            <select id="a-key" class="select mono" bind:value={actSettingKey}>
              {#if settingsForSelectedDevice.length > 0}
                {#each settingsForSelectedDevice as s}
                  <option value={s.key}>{s.label} ({s.key})</option>
                {/each}
              {:else}
                <option value="work_mode">work_mode</option>
                <option value="grid_charge_enable">grid_charge_enable</option>
              {/if}
            </select>
          </div>
          <div class="field">
            <label for="a-val">Target Value</label>
            <input id="a-val" class="input mono" type="number" bind:value={actSettingVal} />
          </div>
        {:else if actKind === 'send_alert'}
          <div class="field">
            <label for="a-sev">Severity</label>
            <select id="a-sev" class="select" bind:value={actAlertSev}>
              <option value="info">info</option>
              <option value="warning">warning</option>
              <option value="critical">critical</option>
            </select>
          </div>
          <div class="field">
            <label for="a-title">Alert Title</label>
            <input id="a-title" class="input" bind:value={actAlertTitle} />
          </div>
          <div class="field">
            <label for="a-msg">Alert Message</label>
            <input id="a-msg" class="input" bind:value={actAlertMsg} />
          </div>
        {:else if actKind === 'webhook'}
          <div class="field">
            <label for="a-url">Webhook URL</label>
            <input id="a-url" class="input mono" bind:value={actWebhookUrl} />
          </div>
        {:else}
          <div class="field">
            <label for="a-mtop">MQTT Topic</label>
            <input id="a-mtop" class="input mono" bind:value={actMqttTopic} />
          </div>
          <div class="field">
            <label for="a-mpay">Payload</label>
            <input id="a-mpay" class="input mono" bind:value={actMqttPayload} />
          </div>
        {/if}
      </div>
      <button class="btn sm" onclick={addAction}>+ Add Action</button>

      {#if editActions.length > 0}
        <div style="margin-top:10px; display:flex; gap:6px; flex-wrap:wrap;">
          {#each editActions as a, idx}
            <span class="status-chip mono">
              {fmtAction(a)}
              <button
                style="background:none; border:none; color:var(--danger); cursor:pointer; padding:0 2px;"
                onclick={() => (editActions = editActions.filter((_, i) => i !== idx))}
              >
                ×
              </button>
            </span>
          {/each}
        </div>
      {/if}
    </div>

    <div style="margin-top:16px; display:flex; gap:8px;">
      <button class="btn primary" onclick={handleSaveRule}>Save Automation Rule</button>
      <button class="btn" onclick={() => (showEditor = false)}>Cancel</button>
    </div>
  </section>
{/if}

<!-- Automation Execution Audit Log -->
<section class="panel">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">Automation Execution Audit Log</h2>
      <div class="panel-sub">History of triggered rules, dry-run matches, and cleared conditions</div>
    </div>
  </div>
  {#if audits.length === 0}
    <p class="panel-sub">No automation executions logged yet.</p>
  {:else}
    <div class="table-wrap" style="max-height:280px; overflow-y:auto;">
      <table>
        <thead>
          <tr>
            <th>Time</th>
            <th>Event</th>
            <th>Rule</th>
            <th>Summary</th>
          </tr>
        </thead>
        <tbody class="mono" style="font-size:12px;">
          {#each audits as a}
            <tr>
              <td>{new Date(a.timestamp).toLocaleTimeString()}</td>
              <td style="color:{a.event_kind === 'triggered' ? 'var(--battery)' : a.event_kind === 'dry_run' ? 'var(--grid)' : 'var(--text-muted)'}; font-weight:600;">
                {a.event_kind.toUpperCase()}
              </td>
              <td>{a.rule_name}</td>
              <td style="font-family:var(--font-sans); color:var(--text-muted);">{a.summary}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<style>
  .badge {
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 600;
    padding: 2px 7px;
    border-radius: 999px;
    letter-spacing: 0.03em;
  }
  .badge.active {
    background: var(--battery-soft);
    color: var(--battery);
  }
  .badge.dwell {
    background: var(--solar-soft);
    color: var(--solar);
  }
  .badge.dry {
    background: var(--grid-soft);
    color: var(--grid);
  }
  .badge.muted {
    background: var(--surface-elevated);
    color: var(--text-muted);
  }
  .subbox {
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 12px 14px;
  }
</style>

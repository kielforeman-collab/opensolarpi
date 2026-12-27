// Domain API split from api.ts (Phase 2.2); re-exported by ../api.
import {
  apiFetch,
} from '../connection';
import type {
  AutomationAuditRecord,
  AutomationRule,
  ForecastReport,
  HistoryPoint,
  RuleEvalPreview,
  RuleRuntimeState,
  SettingsResponse,
  TariffConfig,
  TotalsResponse,
  WriteResult,
} from '../types';

export async function fetchHistory(hours: number): Promise<HistoryPoint[]> {
  const now = Math.floor(Date.now() / 1000);
  const from = now - hours * 3600;
  const step = hours <= 1 ? 10 : hours <= 6 ? 60 : hours <= 12 ? 120 : 300;
  const res = await apiFetch(`/api/v1/history?from=${from}&to=${now}&step=${step}`);
  if (!res.ok) throw new Error(`History HTTP ${res.status}`);
  const data = await res.json();
  return data.points ?? [];
}

export async function fetchTotals(): Promise<TotalsResponse> {
  const res = await apiFetch('/api/v1/totals');
  if (!res.ok) throw new Error(`Totals HTTP ${res.status}`);
  return res.json();
}

export async function resampleTotals(): Promise<{
  ok: boolean;
  samples_processed: number;
  days_updated: number;
}> {
  const res = await apiFetch('/api/v1/totals/resample', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({})
  });
  if (!res.ok) throw new Error(`Resample HTTP ${res.status}`);
  return res.json();
}

export async function fetchTariffPresets(): Promise<TariffConfig[]> {
  const res = await apiFetch('/api/v1/tariffs/presets');
  if (!res.ok) throw new Error(`Presets HTTP ${res.status}`);
  return res.json();
}

export async function saveTariff(tariff: TariffConfig): Promise<TariffConfig> {
  const res = await apiFetch('/api/v1/tariffs', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(tariff)
  });
  if (!res.ok) throw new Error(`Save tariff HTTP ${res.status}`);
  return res.json();
}

export async function fetchForecast(): Promise<ForecastReport> {
  const res = await apiFetch('/api/v1/forecast');
  if (!res.ok) throw new Error(`Forecast HTTP ${res.status}`);
  return res.json();
}

export async function refreshForecast(): Promise<ForecastReport> {
  const res = await apiFetch('/api/v1/forecast/refresh', { method: 'POST' });
  if (!res.ok) throw new Error(`Refresh forecast HTTP ${res.status}`);
  return res.json();
}

export async function fetchSettings(): Promise<SettingsResponse> {
  const res = await apiFetch('/api/v1/settings');
  if (!res.ok) throw new Error(`Settings HTTP ${res.status}`);
  return res.json();
}

export async function writeSetting(params: {
  device_id: string;
  setting_key: string;
  value: number;
  dry_run?: boolean;
  reason?: string;
}): Promise<WriteResult> {
  const res = await apiFetch('/api/v1/settings/write', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      device_id: params.device_id,
      setting_key: params.setting_key,
      value: params.value,
      source: 'ui',
      dry_run: params.dry_run ?? false,
      reason: params.reason ?? 'Power Management UI'
    })
  });
  return res.json();
}

export async function fetchSettingsAudit(): Promise<WriteResult[]> {
  const res = await apiFetch('/api/v1/settings/audit');
  if (!res.ok) throw new Error(`Settings audit HTTP ${res.status}`);
  return res.json();
}

export async function fetchAutomations(): Promise<{
  rules: AutomationRule[];
  states: RuleRuntimeState[];
}> {
  const res = await apiFetch('/api/v1/automations');
  if (!res.ok) throw new Error(`Automations HTTP ${res.status}`);
  return res.json();
}

export async function saveAutomation(rule: AutomationRule): Promise<AutomationRule> {
  const res = await apiFetch('/api/v1/automations', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(rule)
  });
  if (!res.ok) throw new Error(`Save automation HTTP ${res.status}`);
  return res.json();
}

export async function updateAutomation(id: string, rule: AutomationRule): Promise<AutomationRule> {
  const res = await apiFetch(`/api/v1/automations/${encodeURIComponent(id)}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ ...rule, id })
  });
  if (!res.ok) throw new Error(`Update automation HTTP ${res.status}`);
  return res.json();
}

export async function deleteAutomation(id: string): Promise<void> {
  const res = await apiFetch(`/api/v1/automations/${encodeURIComponent(id)}`, {
    method: 'DELETE'
  });
  if (!res.ok) throw new Error(`Delete automation HTTP ${res.status}`);
}

export async function evaluateAutomations(): Promise<{
  evaluated_at: string;
  previews: RuleEvalPreview[];
}> {
  const res = await apiFetch('/api/v1/automations/evaluate', { method: 'POST' });
  if (!res.ok) throw new Error(`Evaluate HTTP ${res.status}`);
  return res.json();
}

export async function fetchAutomationsAudit(): Promise<AutomationAuditRecord[]> {
  const res = await apiFetch('/api/v1/automations/audit');
  if (!res.ok) throw new Error(`Automations audit HTTP ${res.status}`);
  return res.json();
}


import type {
  AppConfig,
  AutomationAuditRecord,
  AutomationRule,
  DeviceProfileSummary,
  ForecastReport,
  HistoryPoint,
  ModbusScanResult,
  RuleEvalPreview,
  RuleRuntimeState,
  SettingsResponse,
  SiteSnapshot,
  TariffConfig,
  TotalsResponse,
  WriteResult
} from './types';

export function getApiBase(): string {
  return '';
}

export async function fetchHistory(hours: number): Promise<HistoryPoint[]> {
  const now = Math.floor(Date.now() / 1000);
  const from = now - hours * 3600;
  const step = hours <= 1 ? 10 : hours <= 6 ? 60 : hours <= 12 ? 120 : 300;
  const res = await fetch(`${getApiBase()}/api/v1/history?from=${from}&to=${now}&step=${step}`);
  if (!res.ok) throw new Error(`History HTTP ${res.status}`);
  const data = await res.json();
  return data.points ?? [];
}

export async function fetchTotals(): Promise<TotalsResponse> {
  const res = await fetch(`${getApiBase()}/api/v1/totals`);
  if (!res.ok) throw new Error(`Totals HTTP ${res.status}`);
  return res.json();
}

export async function resampleTotals(): Promise<{
  ok: boolean;
  samples_processed: number;
  days_updated: number;
}> {
  const res = await fetch(`${getApiBase()}/api/v1/totals/resample`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({})
  });
  if (!res.ok) throw new Error(`Resample HTTP ${res.status}`);
  return res.json();
}

export async function fetchTariffPresets(): Promise<TariffConfig[]> {
  const res = await fetch(`${getApiBase()}/api/v1/tariffs/presets`);
  if (!res.ok) throw new Error(`Presets HTTP ${res.status}`);
  return res.json();
}

export async function saveTariff(tariff: TariffConfig): Promise<TariffConfig> {
  const res = await fetch(`${getApiBase()}/api/v1/tariffs`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(tariff)
  });
  if (!res.ok) throw new Error(`Save tariff HTTP ${res.status}`);
  return res.json();
}

export async function fetchForecast(): Promise<ForecastReport> {
  const res = await fetch(`${getApiBase()}/api/v1/forecast`);
  if (!res.ok) throw new Error(`Forecast HTTP ${res.status}`);
  return res.json();
}

export async function refreshForecast(): Promise<ForecastReport> {
  const res = await fetch(`${getApiBase()}/api/v1/forecast/refresh`, { method: 'POST' });
  if (!res.ok) throw new Error(`Refresh forecast HTTP ${res.status}`);
  return res.json();
}

export async function fetchSettings(): Promise<SettingsResponse> {
  const res = await fetch(`${getApiBase()}/api/v1/settings`);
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
  const res = await fetch(`${getApiBase()}/api/v1/settings/write`, {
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
  const res = await fetch(`${getApiBase()}/api/v1/settings/audit`);
  if (!res.ok) throw new Error(`Settings audit HTTP ${res.status}`);
  return res.json();
}

export async function fetchAutomations(): Promise<{
  rules: AutomationRule[];
  states: RuleRuntimeState[];
}> {
  const res = await fetch(`${getApiBase()}/api/v1/automations`);
  if (!res.ok) throw new Error(`Automations HTTP ${res.status}`);
  return res.json();
}

export async function saveAutomation(rule: AutomationRule): Promise<AutomationRule> {
  const res = await fetch(`${getApiBase()}/api/v1/automations`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(rule)
  });
  if (!res.ok) throw new Error(`Save automation HTTP ${res.status}`);
  return res.json();
}

export async function deleteAutomation(id: string): Promise<void> {
  const res = await fetch(`${getApiBase()}/api/v1/automations/${encodeURIComponent(id)}`, {
    method: 'DELETE'
  });
  if (!res.ok) throw new Error(`Delete automation HTTP ${res.status}`);
}

export async function evaluateAutomations(): Promise<{
  evaluated_at: string;
  previews: RuleEvalPreview[];
}> {
  const res = await fetch(`${getApiBase()}/api/v1/automations/evaluate`, { method: 'POST' });
  if (!res.ok) throw new Error(`Evaluate HTTP ${res.status}`);
  return res.json();
}

export async function fetchAutomationsAudit(): Promise<AutomationAuditRecord[]> {
  const res = await fetch(`${getApiBase()}/api/v1/automations/audit`);
  if (!res.ok) throw new Error(`Automations audit HTTP ${res.status}`);
  return res.json();
}

export async function fetchConfig(): Promise<AppConfig> {
  const res = await fetch(`${getApiBase()}/api/v1/config`);
  if (!res.ok) throw new Error(`Config HTTP ${res.status}`);
  return res.json();
}

export async function saveConfig(cfg: AppConfig): Promise<AppConfig> {
  const res = await fetch(`${getApiBase()}/api/v1/config`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(cfg)
  });
  if (!res.ok) throw new Error(`Save config HTTP ${res.status}`);
  return res.json();
}

export async function fetchProfiles(): Promise<DeviceProfileSummary[]> {
  const res = await fetch(`${getApiBase()}/api/v1/profiles`);
  if (!res.ok) throw new Error(`Profiles HTTP ${res.status}`);
  return res.json();
}

export async function fetchMqttBridge(): Promise<string> {
  const res = await fetch(`${getApiBase()}/api/v1/integrations/mqtt-bridge`);
  if (!res.ok) throw new Error(`Bridge HTTP ${res.status}`);
  const data = await res.json();
  return data.mosquitto_bridge_conf;
}

export async function fetchSerialPorts(): Promise<
  Array<{ path: string; persistent_by_id: string | null; description: string }>
> {
  const res = await fetch(`${getApiBase()}/api/v1/discovery/serial`);
  if (!res.ok) return [];
  return res.json();
}

export async function runModbusScan(params: {
  host: string;
  port: number;
  unit_id: number;
  space: 'holding' | 'input';
  start: number;
  count: number;
}): Promise<ModbusScanResult> {
  const res = await fetch(`${getApiBase()}/api/v1/diagnostics/modbus-scan`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      transport: {
        type: 'modbus_tcp',
        host: params.host,
        port: params.port,
        unit_id: params.unit_id
      },
      space: params.space,
      start: params.start,
      count: params.count
    })
  });
  if (!res.ok) {
    const err = await res.json().catch(() => ({ error: `HTTP ${res.status}` }));
    throw new Error(err.error || `Scan HTTP ${res.status}`);
  }
  return res.json();
}

export async function testAlertChannel(channel: {
  id: string;
  name: string;
  kind: string;
  endpoint: string;
  token_or_secret: string | null;
  enabled: boolean;
}): Promise<{ ok: boolean; error?: string }> {
  const res = await fetch(`${getApiBase()}/api/v1/alerts/test`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ channel })
  });
  return res.json();
}

/** Connect to the live 1-2s WebSocket telemetry stream with automatic reconnect. */
export function connectLiveStream(
  onSnapshot: (snap: SiteSnapshot) => void,
  onStatus: (connected: boolean) => void
): () => void {
  let closed = false;
  let ws: WebSocket | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;

  const connect = () => {
    if (closed) return;
    const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
    const url = `${proto}//${window.location.host}/api/v1/ws/stream`;
    ws = new WebSocket(url);

    ws.onopen = () => onStatus(true);
    ws.onmessage = (ev) => {
      try {
        const msg = JSON.parse(ev.data);
        if (msg.kind === 'snapshot' && msg.snapshot) {
          onSnapshot(msg.snapshot);
        }
      } catch {
        // ignore malformed frame
      }
    };
    ws.onclose = () => {
      onStatus(false);
      if (!closed) {
        retryTimer = setTimeout(connect, 2000);
      }
    };
    ws.onerror = () => ws?.close();
  };

  connect();

  return () => {
    closed = true;
    if (retryTimer) clearTimeout(retryTimer);
    ws?.close();
  };
}

export function fmtWatts(w: number): string {
  const abs = Math.abs(w);
  const sign = w < -0.5 ? '−' : '';
  if (abs >= 1000) {
    return `${sign}${(abs / 1000).toFixed(2)} kW`;
  }
  return `${sign}${Math.round(abs)} W`;
}

export function fmtDuration(mins: number | null): string {
  if (mins === null || !Number.isFinite(mins)) return '—';
  const h = Math.floor(mins / 60);
  const m = mins % 60;
  return h > 0 ? `${h}h ${m}m` : `${m}m`;
}

import {
  apiFetch,
  buildStreamWsProtocols,
  buildStreamWsUrl,
  type RelaySession
} from './connection';
import type {
  AlertEventRecord,
  AppConfig,
  AutomationAuditRecord,
  AutomationRule,
  ClaimRequest,
  ClaimResponse,
  DetectionKind,
  DetectionResult,
  DeviceProfileSummary,
  ForecastReport,
  HistoryPoint,
  ModbusScanResult,
  RelayAlert,
  RelayMember,
  RelaySiteItem,
  RemoteStatusResponse,
  RuleEvalPreview,
  RuleRuntimeState,
  SettingsResponse,
  SetupStateResponse,
  SiteRole,
  SiteSnapshot,
  TailscaleLoginStatus,
  TariffConfig,
  TotalsResponse,
  WriteResult
} from './types';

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

export async function fetchConfig(): Promise<AppConfig> {
  const res = await apiFetch('/api/v1/config');
  if (!res.ok) throw new Error(`Config HTTP ${res.status}`);
  return res.json();
}

export async function saveConfig(cfg: AppConfig): Promise<AppConfig> {
  const res = await apiFetch('/api/v1/config', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(cfg)
  });
  if (!res.ok) throw new Error(`Save config HTTP ${res.status}`);
  return res.json();
}

export async function fetchProfiles(): Promise<DeviceProfileSummary[]> {
  const res = await apiFetch('/api/v1/profiles');
  if (!res.ok) throw new Error(`Profiles HTTP ${res.status}`);
  return res.json();
}

export async function fetchMqttBridge(): Promise<string> {
  const res = await apiFetch('/api/v1/integrations/mqtt-bridge');
  if (!res.ok) throw new Error(`Bridge HTTP ${res.status}`);
  const data = await res.json();
  return data.mosquitto_bridge_conf;
}

export async function fetchSerialPorts(): Promise<
  Array<{ path: string; persistent_by_id: string | null; description: string }>
> {
  const res = await apiFetch('/api/v1/discovery/serial');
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
  const res = await apiFetch('/api/v1/diagnostics/modbus-scan', {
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

/**
 * Persisted alert log (GET /api/v1/alerts/events, newest first, max 50).
 * Auth-gated on the Edge API — callers must tolerate a 401 when logged
 * out and treat that as "no events available", not an error.
 * NOTE: there is no backend acknowledge/resolve endpoint — the
 * alert_events table has a `resolved` column nothing ever sets. The UI
 * acknowledge is therefore a local dismiss (localStorage); resolving
 * server-side is a small backend addition (one route + storage method).
 */
export async function fetchAlertEvents(): Promise<AlertEventRecord[]> {
  const res = await apiFetch('/api/v1/alerts/events');
  if (!res.ok) throw new Error(`Alert events HTTP ${res.status}`);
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
  const res = await apiFetch('/api/v1/alerts/test', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ channel })
  });
  return res.json();
}

// --- Phase 3 Pi Remote Access APIs ---

export async function fetchRemoteStatus(): Promise<RemoteStatusResponse> {
  const res = await apiFetch('/api/v1/remote/status');
  if (!res.ok) throw new Error(`Remote status HTTP ${res.status}`);
  return res.json();
}

export async function rotateClaimCode(): Promise<{
  claim_code: string;
  pairing_qr_svg: string;
}> {
  const res = await apiFetch('/api/v1/remote/pairing/rotate', { method: 'POST' });
  if (!res.ok) throw new Error(`Rotate claim code HTTP ${res.status}`);
  return res.json();
}

export async function connectTailscale(params: {
  auth_key: string;
  login_server?: string;
}): Promise<{ ok: boolean; message: string; command_hint?: string }> {
  const res = await apiFetch('/api/v1/remote/tailscale/connect', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(params)
  });
  return res.json();
}

// --- Phase 1 first-boot QR pairing + Phase 1b interactive Tailscale login ---
//
// These endpoints are the daemon agent's contract (see types.ts). Until the
// daemon lands them, callers must tolerate 404/501 — fetchSetupState falls
// back to GET /api/v1/remote/status so the first-run screen still renders.

export async function fetchSetupState(): Promise<SetupStateResponse> {
  const res = await apiFetch('/api/v1/setup/state');
  if (res.ok) return res.json();
  // Daemon predates the endpoint: derive the same shape from remote status.
  // `claimed` is unknown there, so treat "remote status answers" as the
  // fallback signal and let the caller decide (setup screen shows the QR +
  // claim code and polls; a claimed Pi redirects away once the real
  // endpoint answers claimed:true).
  const remote = await fetchRemoteStatus();
  return {
    claimed: false,
    site_id: remote.tunnel.assigned_site_id ?? '',
    site_name: '',
    claim_code: remote.claim_code || null,
    claim_expires_at_unix: null,
    pairing_qr_svg: remote.pairing_qr_svg || null,
    host: remote.lan_hint ?? null,
    lan_ip: null,
    softap_active: false,
    onboarding_payload: null
  };
}

/** Raw pairing-QR SVG from the daemon (EcLevel H + emblem variant — the
 *  daemon renders it; the web never re-implements QR rendering). */
export async function fetchPairingQrSvg(): Promise<string> {
  const res = await apiFetch('/api/v1/remote/pairing-qr.svg');
  if (!res.ok) throw new Error(`Pairing QR HTTP ${res.status}`);
  return res.text();
}

/** Claim this Pi as its owner with the 8-char code from the QR / typed in. */
export async function claimOnboard(req: ClaimRequest): Promise<ClaimResponse> {
  const res = await apiFetch('/api/v1/setup/claim', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      claim_code: req.claim_code,
      device_public_key: req.device_public_key ?? null,
      device_name: req.device_name ?? null
    })
  });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) {
    return {
      ok: false,
      claimed: false,
      site_id: '',
      error: body.error || `Claim HTTP ${res.status}`
    };
  }
  return body as ClaimResponse;
}

/** Start the interactive Tailscale login: daemon runs `tailscale up`
 *  (no auth key) in the background and returns the login URL to render
 *  as a QR. The process must stay alive until approval — poll the status. */
export async function startTailscaleLogin(): Promise<{
  ok: boolean;
  login_url: string | null;
  expires_at_unix: number | null;
  error?: string;
}> {
  const res = await apiFetch('/api/v1/remote/tailscale/login/start', { method: 'POST' });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) {
    return {
      ok: false,
      login_url: null,
      expires_at_unix: null,
      error: body.error || `Tailscale login start HTTP ${res.status}`
    };
  }
  return body;
}

/** Pollable interactive-login status (states + tailnet IP/MagicDNS +
 *  key-expiry info). */
export async function fetchTailscaleLoginStatus(): Promise<TailscaleLoginStatus> {
  const res = await apiFetch('/api/v1/remote/tailscale/login/status');
  if (!res.ok) throw new Error(`Tailscale login status HTTP ${res.status}`);
  return res.json();
}

/**
 * Phase 2 device-detection client stub (TODO(phase2-detection)).
 * The wizard calls this exact shape; until the detection engine exists the
 * daemon answers `status: 'not_implemented'` (or 404, which we map to the
 * same) and the wizard shows the manual "add it by hand / coming soon"
 * path instead of pretending a scan happened. Do NOT present stub results
 * as detected hardware.
 */
export async function runSetupDetection(
  kind: DetectionKind
): Promise<DetectionResult> {
  try {
    const res = await apiFetch('/api/v1/setup/detect', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ kind })
    });
    if (!res.ok) {
      return {
        status: 'not_implemented',
        kind,
        devices: [],
        message:
          res.status === 404
            ? 'Detection engine not available yet (Phase 2).'
            : `Detection HTTP ${res.status}`
      };
    }
    return res.json();
  } catch (e: any) {
    return {
      status: 'error',
      kind,
      devices: [],
      message: e?.message ?? 'Detection request failed'
    };
  }
}

export async function connectCloudflare(
  tunnel_token: string
): Promise<{ ok: boolean; message: string; command_hint?: string }> {
  const res = await apiFetch('/api/v1/remote/cloudflare/connect', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ tunnel_token })
  });
  return res.json();
}

// --- Phase 3 Self-Hosted Relay Portal & Multi-Site RBAC APIs ---

function relayBase(url: string): string {
  return url.trim().replace(/\/+$/, '');
}

export async function relayAuthenticate(params: {
  relayUrl: string;
  email: string;
  password: string;
  totpCode?: string;
  register?: boolean;
}): Promise<RelaySession> {
  const path = params.register ? '/api/v1/auth/register' : '/api/v1/auth/login';
  const res = await fetch(`${relayBase(params.relayUrl)}${path}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      email: params.email,
      password: params.password,
      totp_code: params.totpCode || null
    })
  });
  const body = await res.json();
  if (!res.ok) {
    throw new Error(body.error || `Relay auth HTTP ${res.status}`);
  }
  return {
    relayUrl: relayBase(params.relayUrl),
    token: body.token,
    email: body.user?.email ?? params.email
  };
}

export async function relayFetchSites(session: RelaySession): Promise<RelaySiteItem[]> {
  const res = await fetch(`${relayBase(session.relayUrl)}/api/v1/sites`, {
    headers: { Authorization: `Bearer ${session.token}` }
  });
  if (!res.ok) throw new Error(`Relay sites HTTP ${res.status}`);
  const data = await res.json();
  return data.sites ?? [];
}

export async function relayClaimSite(
  session: RelaySession,
  claimCode: string,
  siteName?: string
): Promise<{ ok: boolean; site: any }> {
  const res = await fetch(`${relayBase(session.relayUrl)}/api/v1/sites/claim`, {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      Authorization: `Bearer ${session.token}`
    },
    body: JSON.stringify({
      claim_code: claimCode,
      site_name: siteName || null
    })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Claim HTTP ${res.status}`);
  return body;
}

export async function relayFetchMembers(
  session: RelaySession,
  siteId: string
): Promise<{ caller_role: SiteRole; members: RelayMember[] }> {
  const res = await fetch(
    `${relayBase(session.relayUrl)}/api/v1/sites/${encodeURIComponent(siteId)}/members`,
    { headers: { Authorization: `Bearer ${session.token}` } }
  );
  if (!res.ok) throw new Error(`Members HTTP ${res.status}`);
  return res.json();
}

export async function relayUpsertMember(
  session: RelaySession,
  siteId: string,
  email: string,
  role: SiteRole,
  ssh_enabled: boolean
): Promise<RelayMember[]> {
  const res = await fetch(
    `${relayBase(session.relayUrl)}/api/v1/sites/${encodeURIComponent(siteId)}/members`,
    {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${session.token}`
      },
      body: JSON.stringify({ email, role, ssh_enabled })
    }
  );
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Upsert member HTTP ${res.status}`);
  return body.members ?? [];
}

export async function relayRemoveMember(
  session: RelaySession,
  siteId: string,
  email: string
): Promise<void> {
  const res = await fetch(
    `${relayBase(session.relayUrl)}/api/v1/sites/${encodeURIComponent(siteId)}/members/${encodeURIComponent(email)}`,
    {
      method: 'DELETE',
      headers: { Authorization: `Bearer ${session.token}` }
    }
  );
  if (!res.ok) throw new Error(`Remove member HTTP ${res.status}`);
}

export async function relaySetupTotp(
  session: RelaySession
): Promise<{ secret: string; otpauth_uri: string; qr_svg?: string }> {
  const res = await fetch(`${relayBase(session.relayUrl)}/api/v1/auth/totp/setup`, {
    method: 'POST',
    headers: { Authorization: `Bearer ${session.token}` }
  });
  if (!res.ok) throw new Error(`TOTP setup HTTP ${res.status}`);
  return res.json();
}

export async function relayEnableTotp(session: RelaySession, code: string): Promise<void> {
  const res = await fetch(`${relayBase(session.relayUrl)}/api/v1/auth/totp/enable`, {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      Authorization: `Bearer ${session.token}`
    },
    body: JSON.stringify({ code })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Enable TOTP HTTP ${res.status}`);
}

export async function relayFetchAlerts(session: RelaySession): Promise<RelayAlert[]> {
  const res = await fetch(`${relayBase(session.relayUrl)}/api/v1/alerts`, {
    headers: { Authorization: `Bearer ${session.token}` }
  });
  if (!res.ok) return [];
  return res.json();
}

/** Connect to the live 1-2s WebSocket telemetry stream (automatically uses LAN or Relay proxy). */
export function connectLiveStream(
  onSnapshot: (snap: SiteSnapshot) => void,
  onStatus: (connected: boolean) => void
): () => void {
  let closed = false;
  let ws: WebSocket | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;

  const connect = () => {
    if (closed) return;
    const url = buildStreamWsUrl('/api/v1/ws/stream');
    const protocols = buildStreamWsProtocols();
    ws = protocols.length > 0 ? new WebSocket(url, protocols) : new WebSocket(url);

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

// --- Phase 4 Appliance System & Ecosystem Plugins APIs ---

export async function fetchSysStatus(): Promise<import('./types').ApplianceSystemStatus> {
  const res = await apiFetch('/api/v1/sys/status');
  if (!res.ok) throw new Error(`System status HTTP ${res.status}`);
  return res.json();
}

export async function switchHdmiMode(
  mode: import('./types').HdmiMode
): Promise<{ mode: string; applied_live: boolean; message: string }> {
  const res = await apiFetch('/api/v1/sys/hdmi', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ mode })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `HDMI HTTP ${res.status}`);
  return body;
}

export async function provisionWifi(params: {
  ssid: string;
  password: string;
  country?: string;
}): Promise<{ applied_live: boolean; ssid: string; message: string }> {
  const res = await apiFetch('/api/v1/sys/wifi/provision', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(params)
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Wi-Fi HTTP ${res.status}`);
  return body;
}

export async function rollbackOtaVersion(): Promise<{
  ok: boolean;
  active_version: string;
  previous_version: string | null;
  message: string;
}> {
  const res = await apiFetch('/api/v1/sys/ota/rollback', { method: 'POST' });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `OTA rollback HTTP ${res.status}`);
  return body;
}

export async function savePluginsConfig(
  plugins: import('./types').PluginsConfig
): Promise<import('./types').PluginsConfig> {
  const res = await apiFetch('/api/v1/plugins/config', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(plugins)
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Plugins config HTTP ${res.status}`);
  return body;
}

export async function fetchSpotTariffs(): Promise<import('./types').SpotTariffSchedule> {
  const res = await apiFetch('/api/v1/plugins/spot-tariffs');
  if (!res.ok) throw new Error(`Spot tariffs HTTP ${res.status}`);
  return res.json();
}

export async function refreshSpotTariffs(): Promise<import('./types').SpotTariffSchedule> {
  const res = await apiFetch('/api/v1/plugins/spot-tariffs/refresh', { method: 'POST' });
  if (!res.ok) throw new Error(`Spot refresh HTTP ${res.status}`);
  return res.json();
}

export async function fetchSmartMeter(): Promise<import('./types').SmartMeterReading> {
  const res = await apiFetch('/api/v1/plugins/smart-meter');
  if (!res.ok) throw new Error(`Smart meter HTTP ${res.status}`);
  return res.json();
}

export async function fetchEvCharger(): Promise<import('./types').EvChargerStatus> {
  const res = await apiFetch('/api/v1/plugins/ev-charger');
  if (!res.ok) throw new Error(`EV charger HTTP ${res.status}`);
  return res.json();
}

export async function sendEvControl(params: {
  mode: 'auto_solar' | 'charge' | 'pause';
  amps?: number;
}): Promise<{ ok: boolean; dispatched_live: boolean; applied_amps: number; message: string }> {
  const res = await apiFetch('/api/v1/plugins/ev-charger/control', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(params)
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `EV control HTTP ${res.status}`);
  return body;
}

// --- Phase 5 Off-Grid Autonomy APIs ---

export async function fetchOffGridStatus(): Promise<import('./types').OffGridDashboardResponse> {
  const res = await apiFetch('/api/v1/offgrid/status');
  if (!res.ok) throw new Error(`Off-grid status HTTP ${res.status}`);
  return res.json();
}

export async function saveOffGridConfig(
  cfg: import('./types').OffGridConfig
): Promise<import('./types').OffGridConfig> {
  const res = await apiFetch('/api/v1/offgrid/config', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(cfg)
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Save off-grid config HTTP ${res.status}`);
  return body;
}

export async function sendAgsCommand(
  command: 'start' | 'stop' | 'exercise' | 'auto' | 'log_oil_change' | 'log_fuel',
  fuelUnits?: number
): Promise<{ ok: boolean; message: string }> {
  const res = await apiFetch('/api/v1/offgrid/ags/command', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ command, fuel_units: fuelUnits ?? null })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `AGS command HTTP ${res.status}`);
  return body;
}

export async function sendLoadOverride(params: {
  kind: 'shed' | 'dump';
  id: string;
  mode: 'shed' | 'restore' | 'force_on' | 'force_off' | 'auto';
}): Promise<{ ok: boolean; message: string }> {
  const res = await apiFetch('/api/v1/offgrid/loads/override', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(params)
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Load override HTTP ${res.status}`);
  return body;
}

export async function runEncryptedBackup(passphrase: string): Promise<{
  ok: boolean;
  path: string;
  size_bytes: number;
  sha256_hex: string;
  files_included: string[];
  message: string;
}> {
  const res = await apiFetch('/api/v1/offgrid/backup/run', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ passphrase })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Backup HTTP ${res.status}`);
  return body;
}

export async function verifyEncryptedBackupFile(
  filename: string,
  passphrase: string
): Promise<{ ok: boolean; message: string; files_included: string[] }> {
  const res = await apiFetch('/api/v1/offgrid/backup/verify', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ filename, passphrase })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Verify backup HTTP ${res.status}`);
  return body;
}

// --- Phase 6 Homestead, Zero-Internet Alerts, Backup Restore & Profile Studio APIs ---

export async function restoreEncryptedBackupFile(
  filename: string,
  passphrase: string,
  dryRun = true
): Promise<{ ok: boolean; message: string; files_included: string[] }> {
  const res = await apiFetch('/api/v1/offgrid/backup/restore', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ filename, passphrase, dry_run: dryRun })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Restore backup HTTP ${res.status}`);
  return body;
}

export async function dispatchLocalAlert(params: {
  channel: 'meshtastic_lora' | 'usb_gsm_sms' | 'cabin_beacon';
  severity: 'info' | 'warning' | 'critical';
  message: string;
}): Promise<{ ok: boolean; entry: { detail: string } }> {
  const res = await apiFetch('/api/v1/offgrid/alerts/dispatch', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(params)
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Local alert HTTP ${res.status}`);
  return body;
}

export async function silenceCabinBeacon(): Promise<{ ok: boolean; message: string }> {
  const res = await apiFetch('/api/v1/offgrid/alerts/silence', { method: 'POST' });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Silence beacon HTTP ${res.status}`);
  return body;
}

export async function validateProfileYaml(yaml: string): Promise<{ ok: boolean; message: string }> {
  const res = await apiFetch('/api/v1/profiles/validate-yaml', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ yaml })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Validate YAML HTTP ${res.status}`);
  return body;
}

export async function saveCustomProfileYaml(
  yaml: string
): Promise<{ ok: boolean; id: string; path: string; message: string }> {
  const res = await apiFetch('/api/v1/profiles/custom', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ yaml })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Save profile HTTP ${res.status}`);
  return body;
}

export async function fetchCustomProfiles(): Promise<
  import('./types').CustomProfileEntry[]
> {
  const res = await apiFetch('/api/v1/profiles/custom');
  if (!res.ok) throw new Error(`Custom profiles HTTP ${res.status}`);
  const data = await res.json();
  return data.profiles ?? [];
}

export async function deleteCustomProfile(id: string): Promise<{ ok: boolean; message: string }> {
  const res = await apiFetch(`/api/v1/profiles/custom/${encodeURIComponent(id)}`, {
    method: 'DELETE'
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Delete profile HTTP ${res.status}`);
  return body;
}

export async function rotateOtaKey(
  publicKeyHex: string,
  password: string,
  totpCode?: string
): Promise<{ ok: boolean; fingerprint: string; message: string }> {
  const res = await apiFetch('/api/v1/sys/ota/key', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      public_key_hex: publicKeyHex,
      password,
      totp_code: totpCode?.trim() || null
    })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `OTA key rotation HTTP ${res.status}`);
  return body;
}

export async function fetchEdgeAuthStatus(): Promise<import('./types').EdgeAuthStatus> {
  const res = await apiFetch('/api/v1/auth/status');
  if (!res.ok) throw new Error(`Auth status HTTP ${res.status}`);
  return res.json();
}

export async function setupEdgeAdmin(
  password: string,
  bootstrapToken?: string
): Promise<{ ok: boolean; authenticated: boolean; token: string; expires_at: string }> {
  const res = await apiFetch('/api/v1/auth/setup', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      password,
      bootstrap_token: bootstrapToken?.trim() || undefined
    })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Auth setup HTTP ${res.status}`);
  return body;
}

export async function loginEdgeAdmin(
  passwordOrToken: string,
  totpCode?: string
): Promise<{ ok: boolean; authenticated: boolean; token: string; expires_at: string }> {
  const res = await apiFetch('/api/v1/auth/login', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ password: passwordOrToken, totp_code: totpCode || null })
  });
  const body = await res.json();
  if (!res.ok) {
    // The server says TOTP is on and no (valid) code was supplied; the login
    // panel turns this into a code field instead of a dead-end error.
    const err = new Error(body.error || `Login HTTP ${res.status}`) as Error & {
      totpRequired?: boolean;
    };
    err.totpRequired = body.totp_required === true;
    throw err;
  }
  return body;
}

/** TOTP enrolment, step 1: fresh secret + otpauth URI + QR SVG. Nothing is
 *  activated until `enableEdgeTotp` verifies a code from the app. */
export async function setupEdgeTotp(): Promise<{
  secret: string;
  otpauth_uri: string;
  qr_svg: string;
}> {
  const res = await apiFetch('/api/v1/auth/totp/setup', { method: 'POST' });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `TOTP setup HTTP ${res.status}`);
  return body;
}

/** TOTP enrolment, step 2: verify a code from the authenticator app. On
 *  success the server rotates sessions and returns a fresh token — save it. */
export async function enableEdgeTotp(code: string): Promise<{
  ok: boolean;
  totp_enabled: boolean;
  token?: string;
  expires_at?: string;
}> {
  const res = await apiFetch('/api/v1/auth/totp/enable', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ code })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Enable TOTP HTTP ${res.status}`);
  return body;
}

/** Disable TOTP. Requires the current admin password; returns a fresh
 *  session token because sessions are rotated. */
export async function disableEdgeTotp(password: string): Promise<{
  ok: boolean;
  totp_enabled: boolean;
  token?: string;
  expires_at?: string;
}> {
  const res = await apiFetch('/api/v1/auth/totp/disable', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ password })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Disable TOTP HTTP ${res.status}`);
  return body;
}

export async function refreshEdgeAdmin(): Promise<{
  ok: boolean;
  authenticated: boolean;
  token: string;
  expires_at: string;
}> {
  const res = await apiFetch('/api/v1/auth/refresh', {
    method: 'POST'
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Refresh HTTP ${res.status}`);
  return body;
}

export async function logoutEdgeAdmin(): Promise<void> {
  await apiFetch('/api/v1/auth/logout', { method: 'POST' });
}

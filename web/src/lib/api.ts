import {
  apiFetch,
  buildStreamWsProtocols,
  buildStreamWsUrl
} from './connection';
import type {
  AlertEventRecord,
  AppConfig,
  AutomationAuditRecord,
  AutomationRule,
  ClaimRequest,
  ClaimResponse,
  DetectionScanStatus,
  DeviceProfileSummary,
  ForecastReport,
  HistoryPoint,
  ModbusScanResult,
  RemoteStatusResponse,
  RuleEvalPreview,
  RuleRuntimeState,
  SettingsResponse,
  SetupStateResponse,
  SiteSnapshot,
  TailscaleLoginStatus,
  TariffConfig,
  PairedDeviceInfo,
  TotpRecoveryCodeInfo,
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

/** Factory defaults from the daemon config schema (Settings reset). */
export async function fetchConfigDefaults(): Promise<AppConfig> {
  const res = await apiFetch('/api/v1/config/defaults');
  if (!res.ok) throw new Error(`Config defaults HTTP ${res.status}`);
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
 * Phase 3 #21 added the resolve endpoint below; Acknowledge in the UI
 * resolves server-side (one-way, idempotent) instead of dismissing
 * locally.
 */
export async function fetchAlertEvents(): Promise<AlertEventRecord[]> {
  const res = await apiFetch('/api/v1/alerts/events');
  if (!res.ok) throw new Error(`Alert events HTTP ${res.status}`);
  return res.json();
}

/** Resolve one alert event server-side (POST /api/v1/alerts/events/:id/resolve). */
export async function resolveAlertEvent(
  id: number
): Promise<{ ok: boolean; id: number; resolved: boolean; newly_resolved: boolean }> {
  const res = await apiFetch(`/api/v1/alerts/events/${id}/resolve`, { method: 'POST' });
  if (!res.ok) {
    const err = await res.json().catch(() => ({ error: `HTTP ${res.status}` }));
    throw new Error(err.error || `Resolve alert HTTP ${res.status}`);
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
  if (res.ok) {
    const state: SetupStateResponse = await res.json();
    // The setup-state endpoint carries the claim code + onboarding URI
    // but no QR SVG; the first-run screen renders `pairing_qr_svg`, so
    // fetch the daemon-rendered onboarding QR (public while unclaimed)
    // and attach it. A failure here leaves the placeholder, not a crash.
    if (!state.claimed) {
      try {
        const qr = await apiFetch('/api/v1/setup/onboarding-qr.svg');
        if (qr.ok) state.pairing_qr_svg = await qr.text();
      } catch {
        // leave pairing_qr_svg as-is (null)
      }
    }
    return state;
  }
  // Daemon predates the endpoint: derive the same shape from remote status.
  // `claimed` is unknown there, so treat "remote status answers" as the
  // fallback signal and let the caller decide (setup screen shows the QR +
  // claim code and polls; a claimed Pi redirects away once the real
  // endpoint answers claimed:true).
  const remote = await fetchRemoteStatus();
  return {
    claimed: false,
    site_id: '',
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

/** Paired devices for Settings → Security (authenticated). */
export async function fetchPairedDevices(): Promise<PairedDeviceInfo[]> {
  const res = await apiFetch('/api/v1/setup/devices');
  if (!res.ok) throw new Error(`Paired devices HTTP ${res.status}`);
  return res.json();
}

export async function revokePairedDevice(id: string): Promise<void> {
  const res = await apiFetch(`/api/v1/setup/devices/${encodeURIComponent(id)}`, {
    method: 'DELETE'
  });
  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    throw new Error(body.error || `Revoke device HTTP ${res.status}`);
  }
}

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
 * Phase 2 device-detection client — the real engine contract:
 * POST /api/v1/detection/scan {} → { scan_id }
 * GET  /api/v1/detection/scan/{id} → { status, candidates }
 * POST /api/v1/detection/confirm { scan_id, candidate_index } → 201
 *   { device, map_verified, ags_prefill } (Phase 3 #19/#18: the scan
 *   match IS the per-device map verification; ags_prefill is present
 *   only when the profile declares a generator dry-contact register)
 * GET  /api/v1/detection/verifications → { verifications } (Phase 3 #19)
 *
 * The engine is built by a parallel stream: until it lands, the daemon
 * answers 404 and the client throws DetectionNotAvailableError so the
 * wizard can show the honest "engine not on this daemon yet" state plus
 * the manual add path — never fake candidates.
 */
export class DetectionNotAvailableError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'DetectionNotAvailableError';
  }
}

function detectionHttpError(status: number, body: any, what: string): Error {
  if (status === 404 || status === 501) {
    return new DetectionNotAvailableError(
      `Detection engine not available on this daemon (HTTP ${status}) — the Phase 2 engine is not installed yet.`
    );
  }
  return new Error(body?.error || body?.message || `${what} HTTP ${status}`);
}

export async function startDetectionScan(): Promise<{ scan_id: string }> {
  const res = await apiFetch('/api/v1/detection/scan', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({})
  });
  if (!res.ok) {
    const body = await res.json().catch(() => null);
    throw detectionHttpError(res.status, body, 'Detection scan');
  }
  const body = await res.json();
  if (!body?.scan_id) throw new Error('Detection scan answered without a scan_id.');
  return { scan_id: body.scan_id };
}

export async function fetchDetectionScan(scanId: string): Promise<DetectionScanStatus> {
  const res = await apiFetch(`/api/v1/detection/scan/${encodeURIComponent(scanId)}`);
  if (!res.ok) {
    const body = await res.json().catch(() => null);
    throw detectionHttpError(res.status, body, 'Detection scan status');
  }
  const body = await res.json();
  return {
    status: body.status,
    candidates: Array.isArray(body.candidates) ? body.candidates : [],
    error: body.error ?? null,
    message: body.message ?? null
  };
}

/** Poll GET /api/v1/detection/scan/{id} until the scan is done/failed.
 *  Calls onUpdate with every polled status so the UI can show progress.
 *  Throws on timeout (default 120 s) or on a fetch error. */
export async function pollDetectionScan(
  scanId: string,
  opts: {
    intervalMs?: number;
    timeoutMs?: number;
    onUpdate?: (status: DetectionScanStatus) => void;
  } = {}
): Promise<DetectionScanStatus> {
  const intervalMs = opts.intervalMs ?? 1000;
  const timeoutMs = opts.timeoutMs ?? 120_000;
  const started = Date.now();
  for (;;) {
    const status = await fetchDetectionScan(scanId);
    opts.onUpdate?.(status);
    if (status.status === 'done' || status.status === 'failed') return status;
    if (Date.now() - started > timeoutMs) {
      throw new Error(
        `Detection scan timed out after ${Math.round(timeoutMs / 1000)} s — the scan may still be running on the daemon.`
      );
    }
    await new Promise((r) => setTimeout(r, intervalMs));
  }
}

/** Confirm one ranked candidate: POST /api/v1/detection/confirm.
 *  Returns the created device plus its live-scan verification row and
 *  the AGS dry-contact pre-fill (Phase 3 #19/#18). */
export async function confirmDetectionCandidate(
  scanId: string,
  candidateIndex: number
): Promise<import('./types').DetectionConfirmResponse> {
  const res = await apiFetch('/api/v1/detection/confirm', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ scan_id: scanId, candidate_index: candidateIndex })
  });
  if (!res.ok) {
    const body = await res.json().catch(() => null);
    throw detectionHttpError(res.status, body, 'Detection confirm');
  }
  return res.json();
}

/** Live-scan map verifications (GET /api/v1/detection/verifications,
 *  Phase 3 #19): one row per scan-verified device. */
export async function fetchProfileVerifications(): Promise<
  import('./types').ProfileVerificationRecord[]
> {
  const res = await apiFetch('/api/v1/detection/verifications');
  if (!res.ok) throw new Error(`Profile verifications HTTP ${res.status}`);
  const body = await res.json();
  return Array.isArray(body.verifications) ? body.verifications : [];
}

/** Connect to the live 1-2s WebSocket telemetry stream (uses the active LAN or tailnet connection). */
export function connectLiveStream(
  onSnapshot: (snap: SiteSnapshot) => void,
  onStatus: (connected: boolean) => void
): () => void {
  let closed = false;
  let ws: WebSocket | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;
  // Exponential backoff (2 s → 30 s cap): a logged-out kiosk whose
  // stream is refused must not reconnect-storm the daemon forever.
  let retryDelayMs = 2000;

  const connect = () => {
    if (closed) return;
    const url = buildStreamWsUrl('/api/v1/ws/stream');
    const protocols = buildStreamWsProtocols();
    ws = protocols.length > 0 ? new WebSocket(url, protocols) : new WebSocket(url);

    ws.onopen = () => {
      retryDelayMs = 2000;
      onStatus(true);
    };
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
        retryTimer = setTimeout(connect, retryDelayMs);
        retryDelayMs = Math.min(retryDelayMs * 2, 30_000);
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

/**
 * Phase 2 #15 — change the well-known default passwords from the UI.
 * Both endpoints re-authenticate with the current Edge admin password
 * (+ TOTP code when 2FA is on), like OTA key rotation — or with the
 * paired phone's device token (the passwordless owner credential),
 * which is how the first-boot Secure step works with no admin
 * password ever set. `currentPassword` may be omitted then. The OS password
 * change answers 503 with `unavailable: true` on installs without the
 * image's root helper — the UI must say so plainly, never pretend it
 * worked.
 */
export async function changeOsPassword(params: {
  currentPassword?: string;
  newPassword: string;
  totpCode?: string;
}): Promise<{ ok: boolean; message: string }> {
  const res = await apiFetch('/api/v1/sys/os-password', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      current_password: params.currentPassword ?? '',
      new_password: params.newPassword,
      totp_code: params.totpCode?.trim() || null
    })
  });
  const body = await res.json();
  if (!res.ok) {
    const err = new Error(body.error || `OS password change HTTP ${res.status}`) as Error & {
      unavailable?: boolean;
    };
    err.unavailable = body.unavailable === true;
    throw err;
  }
  return body;
}

export async function changeHotspotPassword(params: {
  currentPassword?: string;
  newPassword: string;
  totpCode?: string;
}): Promise<{ ok: boolean; applied_live: boolean; message: string }> {
  const res = await apiFetch('/api/v1/sys/hotspot-password', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      current_password: params.currentPassword ?? '',
      new_password: params.newPassword,
      totp_code: params.totpCode?.trim() || null
    })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Hotspot password change HTTP ${res.status}`);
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

/** Signed release manifest, as the daemon returns it from the OTA check. */
export interface OtaManifest {
  version: string;
  channel: string;
  artifact_url: string;
  sha256_hex: string;
  released_at: string;
  release_notes: string;
  signature_b64: string;
}

export interface OtaCheckResult {
  current_version: string;
  latest_version: string;
  update_available: boolean;
  channel: string;
  released_at: string;
  release_notes: string;
  signature_verified: boolean;
  key_configured: boolean;
  manifest: OtaManifest;
}

/**
 * Real "Check for updates": the daemon fetches the signed manifest from
 * the configured OTA manifest URL and compares versions. Read-only —
 * nothing is downloaded or installed by a check.
 */
export async function checkOtaUpdates(): Promise<OtaCheckResult> {
  const res = await apiFetch('/api/v1/sys/ota/check');
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `OTA check HTTP ${res.status}`);
  return body;
}

/**
 * Applies a checked update: POSTs the manifest from `checkOtaUpdates()`
 * to the existing signed-OTA apply endpoint. The daemon verifies the
 * ML-DSA-87 signature against the configured key, downloads and
 * SHA-256-verifies the artifact, and installs it into a new slot.
 */
export async function applyOtaUpdate(manifest: OtaManifest): Promise<{
  ok: boolean;
  active_version: string;
  previous_version: string | null;
  message: string;
}> {
  const res = await apiFetch('/api/v1/sys/ota/apply', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ manifest })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `OTA apply HTTP ${res.status}`);
  return body;
}

/**
 * Downloads a fresh encrypted `.ospbak` straight to the browser — no
 * passphrase prompt. The daemon creates the backup with the
 * device-derived download key, so the file restores later with a blank
 * passphrase (verify/restore treat blank as the device key). Returns
 * the suggested filename and the SHA-256 the daemon reported.
 */
export async function downloadBackup(): Promise<{ filename: string; sha256: string | null }> {
  const res = await apiFetch('/api/v1/offgrid/backup/download');
  if (!res.ok) {
    let msg = `Backup download HTTP ${res.status}`;
    try {
      const body = await res.json();
      if (body?.error) msg = body.error;
    } catch {
      // keep the HTTP status message
    }
    throw new Error(msg);
  }
  const blob = await res.blob();
  const cd = res.headers.get('content-disposition') ?? '';
  const match = /filename="([^"]+)"/.exec(cd);
  const filename = match?.[1] ?? `opensolarpi-backup-${new Date().toISOString().slice(0, 10)}.ospbak`;
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  document.body.removeChild(a);
  setTimeout(() => URL.revokeObjectURL(url), 4000);
  return { filename, sha256: res.headers.get('x-backup-sha256') };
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

/** Offline local sign-in: Gmail address + local fallback password. */
export async function loginLocal(
  email: string,
  password: string,
  totpCode?: string
): Promise<{ ok: boolean; authenticated: boolean; token: string; expires_at: string }> {
  const res = await apiFetch('/api/v1/auth/login', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email, password, totp_code: totpCode || null })
  });
  const body = await res.json();
  if (!res.ok) {
    const err = new Error(body.error || `Login HTTP ${res.status}`) as Error & {
      totpRequired?: boolean;
    };
    err.totpRequired = body.totp_required === true;
    throw err;
  }
  return body;
}

/** Set the offline local fallback password (authenticated session). */
export async function setLocalPassword(
  password: string
): Promise<{ ok: boolean; authenticated: boolean; token: string; expires_at: string }> {
  const res = await apiFetch('/api/v1/auth/local-password', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ password })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Local password HTTP ${res.status}`);
  return body;
}

export async function loginEdgeAdmin(
  passwordOrToken: string,
  totpCode?: string
): Promise<{
  ok: boolean;
  authenticated: boolean;
  token: string;
  expires_at: string;
  /** True when the sign-in consumed a single-use recovery code. */
  used_recovery_code?: boolean;
  /** Remaining unused recovery codes (present when one was just used). */
  recovery_codes_remaining?: number;
}> {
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
 *  success the server rotates sessions and returns a fresh token — save it —
 *  plus the single-use recovery codes, shown exactly once. The UI must make
 *  the admin save them before moving on; there is no way to see them again. */
export async function enableEdgeTotp(code: string): Promise<{
  ok: boolean;
  totp_enabled: boolean;
  token?: string;
  expires_at?: string;
  recovery_codes?: string[];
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

/** List the recovery codes: how many exist, how many are unused, and which
 *  have been used (by suffix only). Raw codes are never returned here. */
export async function fetchTotpRecoveryCodes(): Promise<{
  totp_enabled: boolean;
  total: number;
  remaining: number;
  codes: TotpRecoveryCodeInfo[];
}> {
  const res = await apiFetch('/api/v1/auth/totp/recovery-codes');
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Recovery codes HTTP ${res.status}`);
  return body;
}

/** Regenerate the recovery codes. Requires the current admin password and
 *  invalidates the whole previous set. Returns the fresh raw codes once —
 *  the caller must show them and make the admin save them. */
export async function regenerateTotpRecoveryCodes(password: string): Promise<{
  ok: boolean;
  codes: string[];
  remaining: number;
}> {
  const res = await apiFetch('/api/v1/auth/totp/recovery-codes/regenerate', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ password })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Regenerate recovery codes HTTP ${res.status}`);
  return body;
}

/** Revoke recovery codes. Requires the current admin password. Pass a code
 *  id to revoke one code, or omit it to revoke the whole set. */
export async function revokeTotpRecoveryCodes(
  password: string,
  codeId?: string
): Promise<{ ok: boolean; remaining: number }> {
  const res = await apiFetch('/api/v1/auth/totp/recovery-codes/revoke', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ password, code_id: codeId ?? null })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Revoke recovery codes HTTP ${res.status}`);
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

/** Google sign-in config for Settings → Security. Admin-gated; the
 *  client secret is never returned, only whether one is set. */
export async function fetchGoogleConfig(): Promise<import('./types').GoogleConfigInfo> {
  const res = await apiFetch('/api/v1/auth/google/config');
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Google config HTTP ${res.status}`);
  return body;
}

/** Save the Google client config. A blank secret keeps the saved one.
 *  Takes effect immediately; the sign-in button appears once configured. */
export async function saveGoogleConfig(params: {
  clientId: string;
  clientSecret?: string;
  redirectUris: string[];
  allowedEmail?: string;
}): Promise<import('./types').GoogleConfigInfo> {
  const res = await apiFetch('/api/v1/auth/google/config', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      client_id: params.clientId.trim(),
      client_secret: params.clientSecret?.trim() || null,
      redirect_uris: params.redirectUris,
      allowed_email: params.allowedEmail?.trim() || null
    })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Save Google config HTTP ${res.status}`);
  return body.config;
}

/** Remove the saved Google config (env fallback, if any, takes over). */
export async function deleteGoogleConfig(): Promise<import('./types').GoogleConfigInfo> {
  const res = await apiFetch('/api/v1/auth/google/config', { method: 'DELETE' });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Remove Google config HTTP ${res.status}`);
  return body.config;
}

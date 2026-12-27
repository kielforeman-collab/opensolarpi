// Domain API split from api.ts (Phase 2.2); re-exported by ../api.
import {
  apiFetch,
} from '../connection';
import type {
  ApplianceSystemStatus,
  EvChargerStatus,
  HdmiMode,
  PluginsConfig,
  SmartMeterReading,
  SpotTariffSchedule,
} from '../types';

export async function fetchSysStatus(): Promise<import('../types').ApplianceSystemStatus> {
  const res = await apiFetch('/api/v1/sys/status');
  if (!res.ok) throw new Error(`System status HTTP ${res.status}`);
  return res.json();
}

export async function switchHdmiMode(
  mode: import('../types').HdmiMode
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
  plugins: import('../types').PluginsConfig
): Promise<import('../types').PluginsConfig> {
  const res = await apiFetch('/api/v1/plugins/config', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(plugins)
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Plugins config HTTP ${res.status}`);
  return body;
}

export async function fetchSpotTariffs(): Promise<import('../types').SpotTariffSchedule> {
  const res = await apiFetch('/api/v1/plugins/spot-tariffs');
  if (!res.ok) throw new Error(`Spot tariffs HTTP ${res.status}`);
  return res.json();
}

export async function refreshSpotTariffs(): Promise<import('../types').SpotTariffSchedule> {
  const res = await apiFetch('/api/v1/plugins/spot-tariffs/refresh', { method: 'POST' });
  if (!res.ok) throw new Error(`Spot refresh HTTP ${res.status}`);
  return res.json();
}

export async function fetchSmartMeter(): Promise<import('../types').SmartMeterReading> {
  const res = await apiFetch('/api/v1/plugins/smart-meter');
  if (!res.ok) throw new Error(`Smart meter HTTP ${res.status}`);
  return res.json();
}

export async function fetchEvCharger(): Promise<import('../types').EvChargerStatus> {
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


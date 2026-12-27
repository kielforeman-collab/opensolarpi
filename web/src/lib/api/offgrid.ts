// Domain API split from api.ts (Phase 2.2); re-exported by ../api.
import {
  apiFetch,
} from '../connection';
import type {
  CustomProfileEntry,
  OffGridConfig,
  OffGridDashboardResponse,
} from '../types';

export async function fetchOffGridStatus(): Promise<import('../types').OffGridDashboardResponse> {
  const res = await apiFetch('/api/v1/offgrid/status');
  if (!res.ok) throw new Error(`Off-grid status HTTP ${res.status}`);
  return res.json();
}

export async function saveOffGridConfig(
  cfg: import('../types').OffGridConfig
): Promise<import('../types').OffGridConfig> {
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
  import('../types').CustomProfileEntry[]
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


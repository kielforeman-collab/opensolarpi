// Domain API split from api.ts (Phase 2.2); re-exported by ../api.
import {
  apiFetch,
} from '../connection';
import type {
  AlertEventRecord,
  AppConfig,
  DeviceProfileSummary,
  ModbusScanResult,
} from '../types';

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


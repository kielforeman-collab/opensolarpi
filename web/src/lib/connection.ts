import type { ActiveConnectionInfo } from './types';
import type { TailnetInfo } from './onboarding';

const TAILNET_KEY = 'opensolarpi_tailnet_v1';

/** Last-known Pi tailnet identity, cached from GET /api/v1/remote/status
 *  (detect_tailscale_status) so the PWA can reach the Pi over the tailnet
 *  even before any fresh status fetch. Written by the setup / Remote
 *  Portal flows after they read remote status. */
export function loadTailnetInfo(): TailnetInfo | null {
  try {
    const raw = localStorage.getItem(TAILNET_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw);
    if (!parsed || (parsed.dnsName == null && !(parsed.ipAddresses ?? []).length)) return null;
    return {
      dnsName: parsed.dnsName ?? null,
      ipAddresses: Array.isArray(parsed.ipAddresses) ? parsed.ipAddresses : [],
      tailnet: parsed.tailnet ?? null
    };
  } catch {
    return null;
  }
}

export function saveTailnetInfo(info: TailnetInfo | null) {
  try {
    if (!info) {
      localStorage.removeItem(TAILNET_KEY);
    } else {
      localStorage.setItem(TAILNET_KEY, JSON.stringify(info));
    }
  } catch {
    // ignore storage quota errors
  }
}

let activeConn: ActiveConnectionInfo = {
  transport: 'lan',
  baseUrl: '',
  siteId: null,
  siteName: 'Local Raspberry Pi',
  role: 'owner',
  probeRttMs: null,
  bearerToken: null
};

const listeners = new Set<(info: ActiveConnectionInfo) => void>();

export function getActiveConnection(): ActiveConnectionInfo {
  return activeConn;
}

export function setActiveConnection(next: ActiveConnectionInfo) {
  activeConn = next;
  for (const fn of listeners) {
    fn(next);
  }
}

export function onConnectionChange(fn: (info: ActiveConnectionInfo) => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function resetToLocalLan() {
  setActiveConnection({
    transport: 'lan',
    baseUrl: '',
    siteId: null,
    siteName: 'Local Raspberry Pi',
    role: 'owner',
    probeRttMs: null,
    bearerToken: null
  });
}

const EDGE_TOKEN_KEY = 'opensolarpi_edge_token_v1';

export function loadEdgeToken(): string | null {
  try {
    const v = sessionStorage.getItem(EDGE_TOKEN_KEY); localStorage.removeItem(EDGE_TOKEN_KEY); return v;
  } catch {
    return null;
  }
}

export function isDeviceToken(token: string | null | undefined): boolean {
  return !!token && token.startsWith('osp_dev_');
}

export function saveEdgeToken(token: string | null) {
  try {
    if (!token) {
      sessionStorage.removeItem(EDGE_TOKEN_KEY); localStorage.removeItem(EDGE_TOKEN_KEY);
    } else if (isDeviceToken(loadEdgeToken()) && !isDeviceToken(token)) {
      // A paired-device token is the durable owner credential; never let
      // a 1h session token (login/refresh/TOTP rotation) overwrite it.
      // Explicit sign-out (null) and a fresh claim still replace it.
      return;
    } else {
      sessionStorage.setItem(EDGE_TOKEN_KEY, token); localStorage.removeItem(EDGE_TOKEN_KEY);
    }
  } catch {
    // ignore storage quota errors
  }
}

/** Unified fetch wrapper for the active connection (Direct LAN or
 *  Tailscale tailnet — both use the same Edge token auth). */
export async function apiFetch(path: string, init: RequestInit = {}): Promise<Response> {
  const conn = getActiveConnection();
  const headers = new Headers(init.headers ?? {});
  const edgeTok = loadEdgeToken();
  if (edgeTok && !headers.has('Authorization')) {
    headers.set('Authorization', `Bearer ${edgeTok}`);
  }
  return fetch(`${conn.baseUrl}${path}`, {
    ...init,
    credentials: init.credentials ?? 'include',
    headers
  });
}

/** Build a WebSocket stream URL for the active connection (Direct LAN or Tailscale). */
export function buildStreamWsUrl(path: string = '/api/v1/ws/stream'): string {
  const conn = getActiveConnection();
  if (conn.baseUrl) {
    const wsBase = conn.baseUrl
      .replace(/^https:\/\//, 'wss://')
      .replace(/^http:\/\//, 'ws://');
    return `${wsBase}${path}`;
  }
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${proto}//${window.location.host}${path}`;
}

/**
 * Build WebSocket subprotocols carrying the Edge Bearer token in the
 * `Sec-WebSocket-Protocol` request header (`opensolar.v1`, `opensolar-auth.<token>`)
 * so browser WebSocket clients work over plain HTTP LANs and over the
 * tailnet without putting tokens in URLs.
 */
export function buildStreamWsProtocols(): string[] {
  const edgeTok = loadEdgeToken();
  if (edgeTok) {
    return ['opensolar.v1', `opensolar-auth.${edgeTok}`];
  }
  return [];
}

/** Download an authenticated file (e.g. CSV export) via Authorization Bearer header (never ?token=). */
export async function downloadAuthenticatedFile(path: string, filename: string): Promise<void> {
  const resp = await apiFetch(path);
  if (!resp.ok) {
    throw new Error(`Download failed (HTTP ${resp.status})`);
  }
  const blob = await resp.blob();
  const objUrl = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = objUrl;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(objUrl), 5000);
}

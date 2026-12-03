import type { ActiveConnectionInfo, RelaySiteItem } from './types';

const STORAGE_KEY = 'opensolarpi_relay_session_v1';

export interface RelaySession {
  relayUrl: string;
  token: string;
  email: string;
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

export function loadRelaySession(): RelaySession | null {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw);
    if (parsed?.relayUrl && parsed?.token) return parsed;
    return null;
  } catch {
    return null;
  }
}

export function saveRelaySession(session: RelaySession | null) {
  try {
    if (!session) {
      localStorage.removeItem(STORAGE_KEY);
    } else {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(session));
    }
  } catch {
    // ignore storage quota errors
  }
}

/**
 * Automatic LAN ↔ Relay failover probe (Section 2.3):
 * Races a fast 400ms local probe against the site's LAN endpoint; if reachable and matching
 * site_id, routes directly over LAN for zero-latency offline resilience; otherwise seamlessly
 * fails over to the authenticated zero-storage OpenSolarPi Relay tunnel.
 */
export async function connectToSiteWithFailover(
  site: RelaySiteItem,
  session: RelaySession
): Promise<ActiveConnectionInfo> {
  const lanCandidates: string[] = [];
  if (site.lan_hint) {
    lanCandidates.push(site.lan_hint.replace(/\/+$/, ''));
  }
  // If browser is currently served directly from a local Pi, probe current origin too
  if (typeof window !== 'undefined' && window.location.origin.startsWith('http')) {
    const origin = window.location.origin.replace(/\/+$/, '');
    if (!lanCandidates.includes(origin)) {
      lanCandidates.push(origin);
    }
  }

  for (const candidate of lanCandidates) {
    const t0 = performance.now();
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), 400);
    try {
      const resp = await fetch(`${candidate}/api/v1/health`, {
        signal: ctrl.signal,
        mode: 'cors'
      });
      clearTimeout(timer);
      if (resp.ok) {
        const health = await resp.json();
        if (health?.site_id === site.site_id) {
          const info: ActiveConnectionInfo = {
            transport: 'lan',
            baseUrl: candidate === window.location.origin ? '' : candidate,
            siteId: site.site_id,
            siteName: site.site_name,
            role: site.role,
            probeRttMs: Math.max(1, Math.round(performance.now() - t0)),
            bearerToken: null
          };
          setActiveConnection(info);
          return info;
        }
      }
    } catch {
      clearTimeout(timer);
    }
  }

  // LAN unreachable within 400ms -> automatic failover to Relay Tunnel
  const relayBase = session.relayUrl.replace(/\/+$/, '');
  const info: ActiveConnectionInfo = {
    transport: 'relay',
    baseUrl: `${relayBase}/proxy/${encodeURIComponent(site.site_id)}`,
    siteId: site.site_id,
    siteName: site.site_name,
    role: site.role,
    probeRttMs: null,
    bearerToken: session.token
  };
  setActiveConnection(info);
  return info;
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
    return localStorage.getItem(EDGE_TOKEN_KEY);
  } catch {
    return null;
  }
}

export function saveEdgeToken(token: string | null) {
  try {
    if (!token) {
      localStorage.removeItem(EDGE_TOKEN_KEY);
    } else {
      localStorage.setItem(EDGE_TOKEN_KEY, token);
    }
  } catch {
    // ignore storage quota errors
  }
}

/** Unified fetch wrapper routing seamlessly to either Local LAN Pi or Relay Proxy with Bearer auth. */
export async function apiFetch(path: string, init: RequestInit = {}): Promise<Response> {
  const conn = getActiveConnection();
  const headers = new Headers(init.headers ?? {});
  if (conn.transport === 'relay' && conn.bearerToken) {
    headers.set('Authorization', `Bearer ${conn.bearerToken}`);
  } else if (conn.transport === 'lan') {
    const edgeTok = loadEdgeToken();
    if (edgeTok && !headers.has('Authorization')) {
      headers.set('Authorization', `Bearer ${edgeTok}`);
    }
  }
  return fetch(`${conn.baseUrl}${path}`, {
    ...init,
    credentials: init.credentials ?? 'include',
    headers
  });
}

/** Build a WebSocket stream URL for the active connection (Direct LAN or Relay Proxy). */
export function buildStreamWsUrl(path: string = '/api/v1/ws/stream'): string {
  const conn = getActiveConnection();
  if (conn.transport === 'relay') {
    const wsBase = conn.baseUrl
      .replace(/^https:\/\//, 'wss://')
      .replace(/^http:\/\//, 'ws://');
    // Auth is sent via Sec-WebSocket-Protocol (buildStreamWsProtocols), never in URL query strings.
    return `${wsBase}${path}`;
  }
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
 * Build WebSocket subprotocols carrying the Edge or Relay Bearer token in the
 * `Sec-WebSocket-Protocol` request header (`opensolar.v1`, `opensolar-auth.<token>`)
 * so browser WebSocket clients work over plain HTTP LANs and through Relay without putting tokens in URLs.
 */
export function buildStreamWsProtocols(): string[] {
  const conn = getActiveConnection();
  if (conn.transport === 'lan') {
    const edgeTok = loadEdgeToken();
    if (edgeTok) {
      return ['opensolar.v1', `opensolar-auth.${edgeTok}`];
    }
  } else if (conn.transport === 'relay' && conn.bearerToken) {
    return ['opensolar.v1', `opensolar-auth.${conn.bearerToken}`];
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

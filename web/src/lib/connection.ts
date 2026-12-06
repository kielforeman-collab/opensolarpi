import type { ActiveConnectionInfo, RelaySiteItem } from './types';
import {
  orderConnectionCandidates,
  type TailnetInfo
} from './onboarding';

const STORAGE_KEY = 'opensolarpi_relay_session_v1';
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
 * Automatic LAN → Tailscale → Relay failover probe (Phase 1b #5):
 * Races a fast 400ms local probe against the site's LAN endpoint; if reachable and matching
 * site_id, routes directly over LAN for zero-latency offline resilience; otherwise probes
 * the Pi's MagicDNS name / 100.x IP on the tailnet (direct WireGuard, no relay hop);
 * only then fails over to the authenticated zero-storage OpenSolarPi Relay tunnel.
 * LAN-first behaviour is unchanged when no tailnet info is known.
 */
export async function connectToSiteWithFailover(
  site: RelaySiteItem,
  session: RelaySession,
  tailscale?: TailnetInfo | null
): Promise<ActiveConnectionInfo> {
  const tailnet = tailscale ?? loadTailnetInfo();
  const candidates = orderConnectionCandidates({
    lanHints: site.lan_hint ? [site.lan_hint] : [],
    origin:
      typeof window !== 'undefined' && window.location.origin.startsWith('http')
        ? window.location.origin
        : null,
    tailscale: tailnet,
    relayBase: session.relayUrl,
    siteId: site.site_id
  });

  for (const candidate of candidates) {
    if (candidate.kind === 'relay') break; // relay is the fallback below, not a probe
    const t0 = performance.now();
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), 400);
    try {
      const resp = await fetch(`${candidate.baseUrl}/api/v1/health`, {
        signal: ctrl.signal,
        mode: 'cors'
      });
      clearTimeout(timer);
      if (resp.ok) {
        const health = await resp.json();
        if (health?.site_id === site.site_id) {
          const info: ActiveConnectionInfo = {
            transport: candidate.kind,
            baseUrl:
              candidate.kind === 'lan' && candidate.baseUrl === window.location.origin
                ? ''
                : candidate.baseUrl,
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

  // LAN and tailnet unreachable within 400ms -> automatic failover to Relay Tunnel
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
  } else if (conn.transport === 'lan' || conn.transport === 'tailscale') {
    // Tailnet is a direct connection like LAN (same Edge token auth);
    // only the relay proxy uses the relay session token.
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
  } else if (conn.transport === 'tailscale') {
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

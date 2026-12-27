// Domain API split from api.ts (Phase 2.2); re-exported by ../api.
import {
  buildStreamWsProtocols,
  buildStreamWsUrl,
} from '../connection';
import type {
  SiteSnapshot,
} from '../types';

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


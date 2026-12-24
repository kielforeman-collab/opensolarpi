/**
 * Tailscale tailnet view — Phase 1b #4 (phone side).
 *
 * After the Pi joins a tailnet, the phone shows:
 * - the dashboard as a tappable link: http://<pi>.<tailnet>.ts.net:18081
 *   (plain HTTP over the tailnet in V1 — the WireGuard tunnel itself is
 *   the encryption; HTTPS via `tailscale serve` is a follow-up, plan 1b #4)
 * - a deep link to the Tailscale app in the store (iOS App Store /
 *   Google Play), so the phone can join the same tailnet
 * - key-expiry / disable-expiry guidance from the status endpoint
 *
 * Source of truth for Pi-side state: GET /api/v1/remote/status, whose
 * `tailscale` block comes from `detect_tailscale_status` /
 * `parse_tailscale_status_json` (providers.rs, as landed by the daemon
 * agent in this worktree): { installed, running, ip_addresses, dns_name,
 * detail, tailnet, key_expiry, key_expires_in_days, key_expiry_warning,
 * disable_key_expiry_url }.
 * - `key_expiry` is the node-key expiry from `tailscale status --json`
 *   (`Self.KeyExpiry`, RFC 3339), absent when the node has none (e.g.
 *   expiry disabled).
 * - `key_expires_in_days` is whole days until expiry (negative if
 *   expired); `key_expiry_warning` is true within 14 days / expired.
 * - `disable_key_expiry_url` is the Admin Console deep link, present
 *   only while connected.
 */

export interface PiTailscaleStatus {
  installed: boolean;
  running: boolean;
  ip_addresses: string[];
  dns_name?: string | null;
  detail?: string;
  /** Tailnet name (e.g. `user@gmail.com`) this Pi joined, if any. */
  tailnet?: string | null;
  /** Node-key expiry from `tailscale status --json` (RFC 3339), if the node has one. */
  key_expiry?: string | null;
  /** Whole days until the node key expires, when known. Negative when expired. */
  key_expires_in_days?: number | null;
  /** True when the node key expires within 14 days (or has expired). */
  key_expiry_warning?: boolean;
  /** Admin Console deep link to disable key expiry; present only while connected. */
  disable_key_expiry_url?: string | null;
}

export interface TailnetInfo {
  /** MagicDNS name without trailing dot, e.g. `opensolarpi.tail123.ts.net`. */
  dnsName: string;
  /** Tailnet name (e.g. `user@gmail.com`) the Pi joined, when reported. */
  tailnet?: string;
  /** First 100.x tailnet IP, when reported. */
  tailnetIp?: string;
  /** V1 dashboard URL: plain HTTP over the tailnet, daemon port 18081. */
  dashboardUrl: string;
  keyExpiry: TailnetKeyExpiry;
  /** Admin Console deep link to disable key expiry, when the Pi sent one. */
  disableKeyExpiryUrl?: string;
}

export type TailnetKeyExpiry =
  | { state: 'disabled' }
  | { state: 'expires'; expiresAtMs: number; daysLeft: number }
  | { state: 'unknown' };

export const TAILSCALE_ADMIN_MACHINES_URL = 'https://login.tailscale.com/admin/machines';
export const TAILSCALE_IOS_APP_URL = 'https://apps.apple.com/app/id1470499037';
export const TAILSCALE_ANDROID_APP_URL =
  'https://play.google.com/store/apps/details?id=com.tailscale.ipn';
export const DAEMON_PORT = 18081;

export function tailnetDashboardUrl(dnsName: string, port = DAEMON_PORT): string {
  const host = dnsName.replace(/\.$/, '');
  if (!/^[a-z0-9-]+(\.[a-z0-9-]+)+$/i.test(host) || !host.endsWith('.ts.net')) throw new Error('Invalid tailnet DNS name');
  return `https://${host}:${port}`;
}

export function keyExpiryFromStatus(
  status: PiTailscaleStatus,
  nowMs = Date.now()
): TailnetKeyExpiry {
  // The daemon omits key_expiry entirely when the node has no expiry
  // (e.g. expiry disabled) AND when it runs an older build without the
  // field — the two are indistinguishable from the phone, so absence is
  // reported as `unknown`, never guessed as `disabled`.
  if (typeof status.key_expires_in_days === 'number' && Number.isFinite(status.key_expires_in_days)) {
    return {
      state: 'expires',
      expiresAtMs: nowMs + status.key_expires_in_days * 86_400_000,
      daysLeft: Math.max(0, status.key_expires_in_days)
    };
  }
  if (typeof status.key_expiry === 'string') {
    const expiresAtMs = Date.parse(status.key_expiry);
    if (Number.isFinite(expiresAtMs)) {
      return {
        state: 'expires',
        expiresAtMs,
        daysLeft: Math.max(0, Math.floor((expiresAtMs - nowMs) / 86_400_000))
      };
    }
  }
  return { state: 'unknown' };
}

/** Copy for the key-expiry guidance. Honest about what is/isn't known. */
export function keyExpiryCopy(expiry: TailnetKeyExpiry): string {
  switch (expiry.state) {
    case 'disabled':
      return 'Key expiry is disabled for this Pi — it will stay on your tailnet.';
    case 'expires':
      return expiry.daysLeft <= 30
        ? `This Pi's tailnet key expires in ${expiry.daysLeft} day(s) (${new Date(expiry.expiresAtMs).toLocaleDateString()}). ` +
            'To stop it dropping off, open the Admin Console → Machines → this Pi → Disable key expiry, or re-run the QR login when it lapses.'
        : `This Pi's tailnet key expires in ${expiry.daysLeft} days. ` +
            'To stop it dropping off, open the Admin Console → Machines → this Pi → Disable key expiry.';
    case 'unknown':
      return (
        'Tailscale node keys expire after 180 days by default — when this Pi’s key lapses it ' +
        'drops off the tailnet until you re-authenticate it. The Pi did not report an expiry ' +
        'date (either expiry is disabled for this node or this Pi build does not send one), ' +
        'so check the Admin Console → Machines → this Pi to confirm, and use Disable key expiry there to stop it dropping off.'
      );
  }
}

/**
 * Build the tailnet view from a status block. Returns null when the Pi is
 * not on a tailnet (not installed / not running / no MagicDNS name) — the
 * caller then shows the "not joined yet" state instead.
 */
export function tailnetInfoFromStatus(status: PiTailscaleStatus): TailnetInfo | null {
  if (!status.installed || !status.running || !status.dns_name) return null;
  const dnsName = status.dns_name.replace(/\.$/, '');
  return {
    dnsName,
    tailnet: status.tailnet ?? undefined,
    tailnetIp: status.ip_addresses?.[0],
    dashboardUrl: tailnetDashboardUrl(dnsName),
    keyExpiry: keyExpiryFromStatus(status),
    disableKeyExpiryUrl: (()=>{try{const u=new URL(status.disable_key_expiry_url??'');return u.protocol==='https:'&&u.hostname==='login.tailscale.com'?u.toString():undefined}catch{return undefined}})()
  };
}

export interface RemoteStatusResponse {
  tailscale?: PiTailscaleStatus;
}

/** Fetch the Pi's tailnet state from the existing remote-status endpoint. */
export async function fetchTailnetInfo(baseUrl: string): Promise<TailnetInfo | null> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), 8000);
  try {
    const res = await fetch(`${baseUrl.replace(/\/+$/, '')}/api/v1/remote/status`, {
      signal: ctrl.signal
    });
    if (!res.ok) return null;
    const data = (await res.json()) as RemoteStatusResponse;
    return data.tailscale ? tailnetInfoFromStatus(data.tailscale) : null;
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
  }
}

/** Store deep link for the phone's own Tailscale install. */
export function tailscaleStoreUrl(platform: 'ios' | 'android' | 'other'): string {
  if (platform === 'ios') return TAILSCALE_IOS_APP_URL;
  if (platform === 'android') return TAILSCALE_ANDROID_APP_URL;
  return 'https://tailscale.com/download';
}

export function detectPlatform(): 'ios' | 'android' | 'other' {
  const ua = typeof navigator !== 'undefined' ? navigator.userAgent : '';
  if (/iPad|iPhone|iPod/.test(ua)) return 'ios';
  if (/Android/.test(ua)) return 'android';
  return 'other';
}

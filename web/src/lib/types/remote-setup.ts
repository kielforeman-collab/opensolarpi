// Domain types split from types.ts (Phase 2.2); re-exported by ../types.
import type {
  ControlConfig,
  DeviceConfig,
  SiteRole,
} from '../types';

export interface RemoteStatusResponse {
  mode: 'local_only' | 'tailscale';
  device_public_key: string;
  claim_code: string;
  lan_hint: string | null;
  /** Re-pair QR (the versioned onboarding QR for the current claim code). */
  pairing_qr_svg: string;
  tailscale: {
    installed: boolean;
    running: boolean;
    ip_addresses: string[];
    dns_name: string | null;
    detail: string;
    /** Phase 1b #6 — node-key expiry, when the daemon reports it. Unix seconds; null = unknown. */
    key_expires_at_unix?: number | null;
    /** Tailnet the Pi joined, when known (e.g. `user@gmail.com`). */
    tailnet?: string | null;
  };
}

export interface ActiveConnectionInfo {
  transport: 'lan' | 'tailscale';
  baseUrl: string;
  siteId: string | null;
  siteName: string;
  role: SiteRole;
  probeRttMs: number | null;
  bearerToken: string | null;
}

// --- Phase 1 first-boot QR pairing + Phase 1b Tailscale interactive login ---
//
// Contract note: the setup endpoints landed with Phase 1 (PR #40).
// fetchSetupState still falls back to the remote-status endpoint for
// older daemons that predate them.

/** GET /api/v1/setup/state — is this Pi claimed yet, and what should the
 *  first-run screen show? Served unauthenticated on the LAN / SoftAP only. */
export interface SetupStateResponse {
  claimed: boolean;
  site_id: string;
  site_name: string;
  /** Current claim code (OSP-XXXX-XXXX); null once claimed. */
  claim_code: string | null;
  /** Unix expiry of the current claim code / QR; null = no expiry advertised. */
  claim_expires_at_unix: number | null;
  /** Daemon-rendered onboarding QR SVG (EcLevel H + emblem variant). */
  pairing_qr_svg: string | null;
  host: string | null;
  lan_ip: string | null;
  softap_active: boolean;
  /** Canonical plain setup-link payload, when the daemon supplies it. */
  onboarding_payload?: string | null;
}

/** POST /api/v1/setup/claim — phone presents the claim code (+ its own
 *  device public key) and becomes the owner. Single-use code; the daemon
 *  mints the passwordless owner credential (Phase 1 #5) and returns it as
 *  `owner_token`, which the PWA stores as its Edge token. */
export interface ClaimRequest {
  claim_code: string;
  device_public_key?: string | null;
  device_name?: string | null;
}

export interface ClaimResponse {
  ok: boolean;
  claimed: boolean;
  site_id: string;
  site_name?: string | null;
  /** Passwordless owner credential minted on successful claim
   *  (`osp_dev_v1.sha-512.…`); store it — it IS the admin credential. */
  device_token?: string | null;
  /** Legacy field name some daemon builds used for the same token. */
  owner_token?: string | null;
  device?: PairedDeviceInfo | null;
  /** Short-lived session token issued alongside the device token. */
  token?: string | null;
  expires_at?: string | null;
  error?: string | null;
}

/** A phone paired by the QR claim flow (Settings → Security). */
export interface PairedDeviceInfo {
  id: string;
  name: string;
  device_public_key?: string | null;
  credential_version: number;
  hash_alg: string;
  created_at: number;
  last_used_at?: number | null;
}

/** Tailscale interactive login (Phase 1b #2): the daemon runs
 *  `tailscale up --hostname={site_id}` (no auth key), captures the
 *  `login.tailscale.com/a/…` URL and exposes it for polling. */
export type TailscaleLoginState =
  | 'idle'
  | 'waiting'
  | 'waiting_for_approval'
  | 'connected'
  | 'expired'
  | 'error';

export interface TailscaleLoginStatus {
  state: TailscaleLoginState;
  /** Single-use login URL to render as a QR / open in a browser. */
  login_url: string | null;
  /** Unix expiry of the login URL; null = unknown. */
  expires_at_unix: number | null;
  tailnet: string | null;
  dns_name: string | null;
  ip_addresses: string[];
  /** Node-key expiry (unix seconds); null = unknown. */
  key_expires_at_unix: number | null;
  detail: string | null;
}

/** Phase 2 device-detection engine contract — the daemon endpoints the
 *  wizard calls (POST /api/v1/detection/scan, GET
 *  /api/v1/detection/scan/{id}, POST /api/v1/detection/confirm).
 *  Field names are the contract: do not rename them client-side. */
export type DetectionKind = 'inverter' | 'battery' | 'generator';

export interface DetectionCandidate {
  port: string;
  profile_id: string;
  /** Device kind as reported by the engine ('inverter' | 'battery' |
   *  'generator' …). Kept a plain string: the engine may report kinds
   *  the wizard does not have a step for. */
  kind: string;
  baud: number;
  unit_id: number;
  /** 0..1 — how sure the engine is this candidate is the real device. */
  confidence: number;
  /** Human-readable why: what the engine actually read back. */
  evidence: string;
}

export type DetectionScanState = 'running' | 'done' | 'failed';

export interface ProfileVerificationRecord {
  device_id: string;
  profile_id: string;
  transport_fingerprint: string;
  scan_id: string;
  confidence: number;
  evidence: string[];
  verified_at: string;
  method: string;
  /** True only while the device still matches the profile + transport the scan saw. */
  current?: boolean;
}

export interface AgsPrefill {
  relay_mode: string;
  relay_target: string;
  dry_contact_supported: boolean;
  note: string;
}

export interface DetectionConfirmResponse {
  device: DeviceConfig;
  map_verified: ProfileVerificationRecord | null;
  ags_prefill: AgsPrefill | null;
}

export interface DetectionScanStatus {
  status: DetectionScanState;
  candidates: DetectionCandidate[];
  /** Present when status is 'failed'. The contract does not name this
   *  field, so accept `error` or `message` — never invent candidates. */
  error?: string | null;
  message?: string | null;
}

// --- Phase 2 Control & Automation Types ---

export interface DeviceSettingState {
  device_id: string;
  device_name: string;
  profile_id: string;
  key: string;
  label: string;
  category: string;
  unit: string | null;
  description: string | null;
  address: number;
  current_value: number | null;
  current_label: string | null;
  min: number | null;
  max: number | null;
  scale: number;
  enum_values: Record<string, string>;
  eeprom_cooldown_s: number;
  cooldown_remaining_s: number;
  writes_today: number;
  daily_write_limit: number;
  writable: boolean;
}

export interface SettingsResponse {
  read_only_mode: boolean;
  control: ControlConfig;
  mqtt_allow_setting_writes: boolean;
  settings: DeviceSettingState[];
}

export interface WriteResult {
  id: string;
  timestamp: string;
  device_id: string;
  setting_key: string;
  address: number;
  previous_value: number | null;
  requested_value: number;
  verified_value: number | null;
  status:
    | 'APPLIED'
    | 'UNCHANGED'
    | 'DRY_RUN'
    | 'REJECTED'
    | 'COOLDOWN_BLOCKED'
    | 'DAILY_CAP_BLOCKED'
    | 'MISMATCH'
    | 'TRANSPORT_ERROR';
  message: string;
  source: string;
  latency_ms: number;
}


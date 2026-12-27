// Domain types split from types.ts (Phase 2.2); re-exported by ../types.
export interface EdgeAuthStatus {
  auth_enforced: boolean;
  /** True only when no owner exists yet (no paired device, no password). */
  setup_required: boolean;
  owner_exists?: boolean;
  /** Whether the optional admin-password fallback is configured. */
  password_configured?: boolean;
  authenticated: boolean;
  username: string | null;
  token_file: string;
  /** True when token-free GUI first-boot setup works from this device. */
  local_setup_available: boolean;
  /** Only present when authenticated: paired-device count. */
  paired_device_count?: number;
  /** Only present when authenticated: whether the admin has TOTP enabled. */
  totp_enabled?: boolean;
  /** Only present when authenticated and TOTP is enabled: unused recovery codes. */
  recovery_codes_remaining?: number;
  /** Google OIDC configured on the daemon (online sign-in). */
  google_sign_in_available?: boolean;
  /** Owner account + local fallback password exist (offline sign-in). */
  local_login_available?: boolean;
  /** Only present when authenticated: the owner's Gmail address. */
  owner_email?: string;
  /** Only present when authenticated: prompt to set the local password. */
  local_password_required?: boolean;
}

/** Google sign-in client config as shown in Settings → Security.
 *  The client secret is never returned — only whether one is set. */
export interface GoogleConfigInfo {
  configured: boolean;
  /** 'stored' = saved in Settings; 'env' = OPENSOLAR_GOOGLE_* fallback. */
  source: 'stored' | 'env' | null;
  client_id: string | null;
  redirect_uris: string[];
  allowed_email: string | null;
  client_secret_configured: boolean;
  /** Env vars also provide a config (fallback if the saved one is removed). */
  env_configured: boolean;
}

export interface TotpSetupData {
  secret: string;
  otpauth_uri: string;
  qr_svg: string;
}

export interface TotpRecoveryCodeInfo {
  id: string;
  /** Last 4 chars of the code, for telling codes apart — never a full code. */
  suffix: string;
  created_at: number;
  used_at?: number | null;
}


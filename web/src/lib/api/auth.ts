// Domain API split from api.ts (Phase 2.2); re-exported by ../api.
import {
  apiFetch,
} from '../connection';
import type {
  EdgeAuthStatus,
  GoogleConfigInfo,
  TotpRecoveryCodeInfo,
} from '../types';

export async function fetchEdgeAuthStatus(): Promise<import('../types').EdgeAuthStatus> {
  const res = await apiFetch('/api/v1/auth/status');
  if (!res.ok) throw new Error(`Auth status HTTP ${res.status}`);
  return res.json();
}

export async function setupEdgeAdmin(
  password: string,
  bootstrapToken?: string
): Promise<{ ok: boolean; authenticated: boolean; token: string; expires_at: string }> {
  const res = await apiFetch('/api/v1/auth/setup', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      password,
      bootstrap_token: bootstrapToken?.trim() || undefined
    })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Auth setup HTTP ${res.status}`);
  return body;
}

/** Offline local sign-in: Gmail address + local fallback password. */
export async function loginLocal(
  email: string,
  password: string,
  totpCode?: string
): Promise<{ ok: boolean; authenticated: boolean; token: string; expires_at: string }> {
  const res = await apiFetch('/api/v1/auth/login', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email, password, totp_code: totpCode || null })
  });
  const body = await res.json();
  if (!res.ok) {
    const err = new Error(body.error || `Login HTTP ${res.status}`) as Error & {
      totpRequired?: boolean;
    };
    err.totpRequired = body.totp_required === true;
    throw err;
  }
  return body;
}

/** Set the offline local fallback password (authenticated session). */
export async function setLocalPassword(
  password: string
): Promise<{ ok: boolean; authenticated: boolean; token: string; expires_at: string }> {
  const res = await apiFetch('/api/v1/auth/local-password', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ password })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Local password HTTP ${res.status}`);
  return body;
}

export async function loginEdgeAdmin(
  passwordOrToken: string,
  totpCode?: string
): Promise<{
  ok: boolean;
  authenticated: boolean;
  token: string;
  expires_at: string;
  /** True when the sign-in consumed a single-use recovery code. */
  used_recovery_code?: boolean;
  /** Remaining unused recovery codes (present when one was just used). */
  recovery_codes_remaining?: number;
}> {
  const res = await apiFetch('/api/v1/auth/login', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ password: passwordOrToken, totp_code: totpCode || null })
  });
  const body = await res.json();
  if (!res.ok) {
    // The server says TOTP is on and no (valid) code was supplied; the login
    // panel turns this into a code field instead of a dead-end error.
    const err = new Error(body.error || `Login HTTP ${res.status}`) as Error & {
      totpRequired?: boolean;
    };
    err.totpRequired = body.totp_required === true;
    throw err;
  }
  return body;
}

/** TOTP enrolment, step 1: fresh secret + otpauth URI + QR SVG. Nothing is
 *  activated until `enableEdgeTotp` verifies a code from the app. */
export async function setupEdgeTotp(): Promise<{
  secret: string;
  otpauth_uri: string;
  qr_svg: string;
}> {
  const res = await apiFetch('/api/v1/auth/totp/setup', { method: 'POST' });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `TOTP setup HTTP ${res.status}`);
  return body;
}

/** TOTP enrolment, step 2: verify a code from the authenticator app. On
 *  success the server rotates sessions and returns a fresh token — save it —
 *  plus the single-use recovery codes, shown exactly once. The UI must make
 *  the admin save them before moving on; there is no way to see them again. */
export async function enableEdgeTotp(code: string): Promise<{
  ok: boolean;
  totp_enabled: boolean;
  token?: string;
  expires_at?: string;
  recovery_codes?: string[];
}> {
  const res = await apiFetch('/api/v1/auth/totp/enable', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ code })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Enable TOTP HTTP ${res.status}`);
  return body;
}

/** Disable TOTP. Requires the current admin password; returns a fresh
 *  session token because sessions are rotated. */
export async function disableEdgeTotp(password: string): Promise<{
  ok: boolean;
  totp_enabled: boolean;
  token?: string;
  expires_at?: string;
}> {
  const res = await apiFetch('/api/v1/auth/totp/disable', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ password })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Disable TOTP HTTP ${res.status}`);
  return body;
}

/** List the recovery codes: how many exist, how many are unused, and which
 *  have been used (by suffix only). Raw codes are never returned here. */
export async function fetchTotpRecoveryCodes(): Promise<{
  totp_enabled: boolean;
  total: number;
  remaining: number;
  codes: TotpRecoveryCodeInfo[];
}> {
  const res = await apiFetch('/api/v1/auth/totp/recovery-codes');
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Recovery codes HTTP ${res.status}`);
  return body;
}

/** Regenerate the recovery codes. Requires the current admin password and
 *  invalidates the whole previous set. Returns the fresh raw codes once —
 *  the caller must show them and make the admin save them. */
export async function regenerateTotpRecoveryCodes(password: string): Promise<{
  ok: boolean;
  codes: string[];
  remaining: number;
}> {
  const res = await apiFetch('/api/v1/auth/totp/recovery-codes/regenerate', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ password })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Regenerate recovery codes HTTP ${res.status}`);
  return body;
}

/** Revoke recovery codes. Requires the current admin password. Pass a code
 *  id to revoke one code, or omit it to revoke the whole set. */
export async function revokeTotpRecoveryCodes(
  password: string,
  codeId?: string
): Promise<{ ok: boolean; remaining: number }> {
  const res = await apiFetch('/api/v1/auth/totp/recovery-codes/revoke', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ password, code_id: codeId ?? null })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Revoke recovery codes HTTP ${res.status}`);
  return body;
}

export async function refreshEdgeAdmin(): Promise<{
  ok: boolean;
  authenticated: boolean;
  token: string;
  expires_at: string;
}> {
  const res = await apiFetch('/api/v1/auth/refresh', {
    method: 'POST'
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Refresh HTTP ${res.status}`);
  return body;
}

export async function logoutEdgeAdmin(): Promise<void> {
  await apiFetch('/api/v1/auth/logout', { method: 'POST' });
}

/** Google sign-in config for Settings → Security. Admin-gated; the
 *  client secret is never returned, only whether one is set. */
export async function fetchGoogleConfig(): Promise<import('../types').GoogleConfigInfo> {
  const res = await apiFetch('/api/v1/auth/google/config');
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Google config HTTP ${res.status}`);
  return body;
}

/** Save the Google client config. A blank secret keeps the saved one.
 *  Takes effect immediately; the sign-in button appears once configured. */
export async function saveGoogleConfig(params: {
  clientId: string;
  clientSecret?: string;
  redirectUris: string[];
  allowedEmail?: string;
}): Promise<import('../types').GoogleConfigInfo> {
  const res = await apiFetch('/api/v1/auth/google/config', {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      client_id: params.clientId.trim(),
      client_secret: params.clientSecret?.trim() || null,
      redirect_uris: params.redirectUris,
      allowed_email: params.allowedEmail?.trim() || null
    })
  });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Save Google config HTTP ${res.status}`);
  return body.config;
}

/** Remove the saved Google config (env fallback, if any, takes over). */
export async function deleteGoogleConfig(): Promise<import('../types').GoogleConfigInfo> {
  const res = await apiFetch('/api/v1/auth/google/config', { method: 'DELETE' });
  const body = await res.json();
  if (!res.ok) throw new Error(body.error || `Remove Google config HTTP ${res.status}`);
  return body.config;
}

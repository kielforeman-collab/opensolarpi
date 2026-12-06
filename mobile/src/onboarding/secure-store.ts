/**
 * Owner-credential storage — Phase 1 #5 (phone side).
 *
 * On a successful claim the Pi mints the owner credential (device-bound
 * long-lived token). The phone holds it behind the existing biometric lock
 * (native-bridge `requireBiometricVerification` / @capgo
 * capacitor-native-biometric): on native, the token lives in the biometric
 * keychain entry (`setCredentials`); writes are gated on a biometric prompt.
 * In a plain browser (PWA / dev) there is no secure enclave, so the token
 * falls back to localStorage — the caller is told this via `storageTier`.
 *
 * Nothing here ever stores a password: there is no password in this flow.
 */

import { requireBiometricVerification } from '../native-bridge';

export interface OwnerCredential {
  siteId: string;
  siteName?: string;
  /** Device-bound owner token minted by the Pi at claim time. */
  token: string;
  /** Pi base URL the credential belongs to (LAN IP or mDNS host). */
  baseUrl: string;
  /** When the token was stored (ms epoch). */
  storedAtMs: number;
}

export type StorageTier = 'biometric' | 'preferences' | 'local-storage';

const CREDENTIAL_KEY = 'opensolar_owner_credential';
const PHONE_DEVICE_ID_KEY = 'opensolar_phone_device_id';

function isNative(): boolean {
  const cap = (globalThis as unknown as { Capacitor?: { isNativePlatform?: () => boolean } })
    .Capacitor;
  return Boolean(cap?.isNativePlatform?.());
}

/** Stable per-phone id presented with the claim (and on later calls). */
export function getPhoneDeviceId(): string {
  let id: string | null = null;
  try {
    id = localStorage.getItem(PHONE_DEVICE_ID_KEY);
  } catch {
    id = null;
  }
  if (!id) {
    id =
      typeof crypto !== 'undefined' && 'randomUUID' in crypto
        ? crypto.randomUUID()
        : `phone-${Math.random().toString(36).slice(2)}-${Date.now().toString(36)}`;
    try {
      localStorage.setItem(PHONE_DEVICE_ID_KEY, id);
    } catch {
      // Ephemeral only — a fresh id next launch.
    }
  }
  return id;
}

/**
 * Best-effort phone Ed25519 public key for the claim handshake.
 * WebCrypto only exposes Ed25519 in recent browsers; when unavailable the
 * claim goes out with `phone_device_id` alone and the daemon decides
 * whether that is enough (see CONTRACT.md). Never fakes a key.
 */
export async function getPhonePublicKey(): Promise<string | undefined> {
  try {
    const subtle = globalThis.crypto?.subtle;
    if (!subtle) return undefined;
    const pair = await subtle.generateKey({ name: 'Ed25519' }, true, ['sign', 'verify']);
    const raw = await subtle.exportKey('raw', pair.publicKey);
    const b64 = btoa(String.fromCharCode(...new Uint8Array(raw)));
    return `ed25519:${b64}`;
  } catch {
    return undefined;
  }
}

/**
 * Store the owner credential behind the biometric lock.
 * Returns the tier actually used so the UI can be honest about it.
 */
export async function storeOwnerCredential(
  cred: Omit<OwnerCredential, 'storedAtMs'>
): Promise<StorageTier> {
  const full: OwnerCredential = { ...cred, storedAtMs: Date.now() };
  const ok = await requireBiometricVerification('Save this Pi as yours');
  if (!ok) throw new Error('Biometric check declined — the owner credential was not saved');

  if (isNative()) {
    try {
      const { NativeBiometric } = await import('@capgo/capacitor-native-biometric');
      await NativeBiometric.setCredentials({
        username: full.siteId,
        password: full.token,
        server: full.baseUrl
      });
      // Non-secret metadata rides in Preferences so the app can show the
      // paired site without unlocking the keychain.
      const { Preferences } = await import('@capacitor/preferences');
      await Preferences.set({
        key: CREDENTIAL_KEY,
        value: JSON.stringify({ ...full, token: '' })
      });
      return 'biometric';
    } catch (e) {
      if (e instanceof Error && /Biometric check declined/.test(e.message)) throw e;
      // Keychain unavailable (e.g. no lock screen set up): fall through to
      // Preferences rather than stranding the user mid-onboarding.
    }
    const { Preferences } = await import('@capacitor/preferences');
    await Preferences.set({ key: CREDENTIAL_KEY, value: JSON.stringify(full) });
    return 'preferences';
  }

  localStorage.setItem(CREDENTIAL_KEY, JSON.stringify(full));
  return 'local-storage';
}

/** Read the owner credential. On native this prompts biometrics. */
export async function loadOwnerCredential(): Promise<OwnerCredential | null> {
  if (isNative()) {
    try {
      const { Preferences } = await import('@capacitor/preferences');
      const { value } = await Preferences.get({ key: CREDENTIAL_KEY });
      if (!value) return null;
      const meta = JSON.parse(value) as OwnerCredential;
      // The token itself lives in the biometric keychain under the Pi base
      // URL as `server` (see storeOwnerCredential); the Preferences copy
      // holds only metadata (token blanked) so the app knows which entry
      // to ask the keychain for. getCredentials prompts biometrics.
      if (meta.token) return meta; // 'preferences' tier fallback (see store)
      try {
        const { NativeBiometric } = await import('@capgo/capacitor-native-biometric');
        const creds = await NativeBiometric.getCredentials({ server: meta.baseUrl });
        if (!creds.password) return null;
        return { ...meta, token: creds.password };
      } catch {
        return null;
      }
    } catch {
      return null;
    }
  }
  try {
    const raw = localStorage.getItem(CREDENTIAL_KEY);
    return raw ? (JSON.parse(raw) as OwnerCredential) : null;
  } catch {
    return null;
  }
}

/** Revoke locally (used by Settings → forget this Pi; server revoke is Phase 1 #8). */
export async function clearOwnerCredential(baseUrl?: string): Promise<void> {
  if (isNative()) {
    try {
      const { NativeBiometric } = await import('@capgo/capacitor-native-biometric');
      // Without a base URL we cannot address the keychain entry; the
      // caller (Settings) should pass the paired Pi's base URL.
      if (baseUrl) await NativeBiometric.deleteCredentials({ server: baseUrl });
    } catch {
      // No keychain entry — nothing to delete.
    }
    try {
      const { Preferences } = await import('@capacitor/preferences');
      await Preferences.remove({ key: CREDENTIAL_KEY });
    } catch {
      // Ignore.
    }
    return;
  }
  try {
    localStorage.removeItem(CREDENTIAL_KEY);
  } catch {
    // Ignore.
  }
}

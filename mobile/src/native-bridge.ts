/**
 * OpenSolarPi Native Mobile Bridge (Capacitor iOS & Android)
 *
 * Exposes native device capabilities to the Svelte 5 PWA bundle (`web/build`):
 * 1. APNs (iOS) & FCM (Android) Push Notification registration -> OpenSolar Relay
 * 2. Local mDNS (`_opensolar._tcp.local`) Raspberry Pi discovery helper
 * 3. BLE GATT Wi-Fi onboarding for headless `OpenSolarPi-XXXX` Raspberry Pi appliances
 * 4. Native Biometric Lock (Face ID / Touch ID / Android BiometricPrompt) before inverter writes
 * 5. Shared Widget Snapshot storage for iOS WidgetKit (`OpenSolarWidget.swift`) & Android AppWidget
 */

export const OPENSOLAR_BLE_SERVICE_UUID = '0000os01-736f-6c61-7270-696f70656e00';
export const OPENSOLAR_BLE_WIFI_CHAR_UUID = '0000os02-736f-6c61-7270-696f70656e00';
export const OPENSOLAR_MDNS_TYPE = '_opensolar._tcp.local';

export interface DiscoveredPi {
  name: string;
  host: string;
  port: number;
  url: string;
  siteId?: string;
}

export interface WidgetSnapshot {
  siteName: string;
  pvPowerW: number;
  loadPowerW: number;
  gridPowerW: number;
  batteryPowerW: number;
  batterySocPct: number;
  updatedAtIso: string;
}

function isCapacitorNative(): boolean {
  const cap = (globalThis as any).Capacitor;
  return Boolean(cap?.isNativePlatform?.());
}

/**
 * Registers native APNs / FCM push notifications and forwards the device token
 * to the user's self-hosted `opensolar-relay` `/api/v1/push/subscriptions` endpoint.
 */
export async function registerNativePush(relayUrl: string, bearerToken: string): Promise<string | null> {
  if (!isCapacitorNative()) return null;

  const { PushNotifications } = await import('@capacitor/push-notifications');
  const perm = await PushNotifications.requestPermissions();
  if (perm.receive !== 'granted') return null;

  return new Promise((resolve) => {
    PushNotifications.addListener('registration', async (token) => {
      try {
        await fetch(`${relayUrl.replace(/\/+$/, '')}/api/v1/push/subscriptions`, {
          method: 'POST',
          headers: {
            'Content-Type': 'application/json',
            Authorization: `Bearer ${bearerToken}`
          },
          body: JSON.stringify({
            endpoint: `native://${token.value}`,
            p256dh: 'native-apns-fcm',
            auth: 'native'
          })
        });
      } catch {
        // Retry on next app resume
      }
      resolve(token.value);
    });

    PushNotifications.addListener('registrationError', () => resolve(null));
    PushNotifications.register();
  });
}

/**
 * Prompts Face ID / Touch ID / Android Biometrics before applying inverter writes.
 * Automatically resolves `true` in non-native desktop browsers.
 */
export async function requireBiometricVerification(reason: string): Promise<boolean> {
  if (!isCapacitorNative()) return true;
  try {
    const { NativeBiometric } = await import('@capgo/capacitor-native-biometric');
    const avail = await NativeBiometric.isAvailable();
    if (!avail.isAvailable) return true;
    await NativeBiometric.verifyIdentity({
      reason,
      title: 'Confirm Inverter Change',
      subtitle: 'OpenSolarPi Biometric Guard'
    });
    return true;
  } catch {
    return false;
  }
}

/**
 * Scans via Bluetooth LE for nearby `OpenSolarPi-*` Raspberry Pi appliances in setup mode
 * and writes Wi-Fi SSID/password credentials over the OpenSolarPi GATT characteristic.
 */
export async function provisionPiOverBle(params: {
  ssid: string;
  password: string;
  country?: string;
}): Promise<{ deviceId: string; deviceName: string }> {
  const { BleClient } = await import('@capacitor-community/bluetooth-le');
  await BleClient.initialize();

  const device = await BleClient.requestDevice({
    namePrefix: 'OpenSolarPi',
    optionalServices: [OPENSOLAR_BLE_SERVICE_UUID]
  });

  await BleClient.connect(device.deviceId);
  try {
    const payload = JSON.stringify({
      ssid: params.ssid,
      password: params.password,
      country: params.country ?? 'US'
    });
    const bytes = new TextEncoder().encode(payload);
    await BleClient.write(
      device.deviceId,
      OPENSOLAR_BLE_SERVICE_UUID,
      OPENSOLAR_BLE_WIFI_CHAR_UUID,
      new DataView(bytes.buffer)
    );
    return {
      deviceId: device.deviceId,
      deviceName: device.name ?? 'OpenSolarPi'
    };
  } finally {
    await BleClient.disconnect(device.deviceId);
  }
}

/**
 * Probes well-known local mDNS hostnames (`opensolar.local`, `opensolarpi.local`)
 * and returns reachable LAN Pi instances for zero-config direct LAN failover.
 */
export async function discoverLocalPis(candidates = ['opensolar.local', 'opensolarpi.local']): Promise<DiscoveredPi[]> {
  const found: DiscoveredPi[] = [];
  await Promise.all(
    candidates.map(async (host) => {
      const url = `http://${host}:8080`;
      const ctrl = new AbortController();
      const timer = setTimeout(() => ctrl.abort(), 500);
      try {
        const res = await fetch(`${url}/api/v1/health`, { signal: ctrl.signal });
        if (res.ok) {
          const data = await res.json();
          found.push({
            name: data.site_name ?? host,
            host,
            port: 8080,
            url,
            siteId: data.site_id
          });
        }
      } catch {
        // Not reachable on current Wi-Fi
      } finally {
        clearTimeout(timer);
      }
    })
  );
  return found;
}

/**
 * Persists the latest live snapshot into Capacitor Preferences (`group.org.opensolarpi.app`)
 * so native iOS WidgetKit and Android AppWidget extensions render fresh PV/SOC/Load metrics.
 */
export async function saveWidgetSnapshot(snapshot: WidgetSnapshot): Promise<void> {
  const serialized = JSON.stringify(snapshot);
  if (isCapacitorNative()) {
    const { Preferences } = await import('@capacitor/preferences');
    await Preferences.configure({ group: 'group.org.opensolarpi.app' });
    await Preferences.set({ key: 'opensolar_widget_snapshot', value: serialized });
  } else if (typeof localStorage !== 'undefined') {
    localStorage.setItem('opensolar_widget_snapshot', serialized);
  }
}

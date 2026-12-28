/**
 * OpenSolarPi Native Mobile Bridge (Capacitor iOS & Android)
 *
 * Exposes native device capabilities to the Svelte 5 PWA bundle (`web/build`):
 * 1. Local mDNS (`_opensolar._tcp.local`) Raspberry Pi discovery helper
 * 2. BLE GATT Wi-Fi onboarding for headless `OpenSolarPi-XXXX` Raspberry Pi appliances
 * 3. Native Biometric Lock (Face ID / Touch ID / Android BiometricPrompt) before inverter writes
 * 4. Shared Widget Snapshot storage for iOS WidgetKit (`OpenSolarWidget.swift`) & Android AppWidget
 *
 * Note: native APNs/FCM push registration used to post device tokens to
 * the self-hosted relay (`/api/v1/push/subscriptions`); the relay was
 * removed in Phase 1c, so there is no push endpoint to register with.
 * Push returns only if a new delivery path is defined.
 */

// "opensolarpi" in ASCII hex + counter (valid hex; the old
// 0000os01/02-... strings were not parseable UUIDs). Must match
// OPENSOLAR_BLE_SERVICE_UUID in edge/crates/opensolar-sys/src/wifi.rs.
export const OPENSOLAR_BLE_SERVICE_UUID = '6f70656e-736f-6c61-7270-690000000000';
export const OPENSOLAR_BLE_WIFI_CHAR_UUID = '6f70656e-736f-6c61-7270-690000000001';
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

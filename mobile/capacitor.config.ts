import type { CapacitorConfig } from '@capacitor/cli';

const config: CapacitorConfig = {
  appId: 'org.opensolarpi.app',
  appName: 'OpenSolarPi',
  webDir: '../web/build',
  server: {
    // Allow direct LAN HTTP connections to http://opensolar.local:8080 and 192.168.x.x Pis
    cleartext: false,
    androidScheme: 'https'
  },
  plugins: {
    PushNotifications: {
      presentationOptions: ['badge', 'sound', 'alert']
    },
    BluetoothLe: {
      displayStrings: {
        scanning: 'Scanning for OpenSolarPi Raspberry Pi units…',
        cancel: 'Cancel',
        availableDevices: 'OpenSolarPi Devices',
        noDeviceFound: 'No OpenSolarPi BLE devices found nearby'
      }
    }
  },
  ios: {
    contentInset: 'automatic'
  },
  android: {
    allowMixedContent: false
  }
};

export default config;

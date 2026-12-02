# OpenSolarPi Native Mobile App (Capacitor iOS & Android)

This workspace packages the exact same ultra-light Svelte 5 PWA (`../web/build`) into native iOS and Android binaries via **Capacitor 6** — zero duplicated UI code.

## Native Capabilities Included (`src/native-bridge.ts`)
- **APNs & FCM Push Notifications**: Registers device tokens directly with your self-hosted `opensolar-relay` (`/api/v1/push/subscriptions`) for Pi offline and low-SOC alerts.
- **Automatic LAN ↔ Relay Failover**: Probes local mDNS (`_opensolar._tcp.local`, `opensolar.local:8080`) on Wi-Fi and seamlessly falls back to your OpenSolar Relay over cellular.
- **BLE Wi-Fi Provisioning**: Discovers headless `OpenSolarPi-XXXX` Raspberry Pis via Bluetooth LE (`0000os01-736f-6c61-7270-696f70656e00`) and transmits Wi-Fi credentials without SSH.
- **Biometric Guard**: Prompts Face ID / Touch ID / Android BiometricPrompt before writing inverter settings.
- **Home-Screen Widgets**: Native templates in `widgets/ios/OpenSolarWidget.swift` (WidgetKit) and `widgets/android/OpenSolarWidgetProvider.kt` (AppWidget).

## Build Commands

```bash
cd mobile
npm install
npm run sync          # Builds ../web/build and copies into native projects
npm run ios:add       # First-time iOS Xcode project generation (macOS)
npm run android:add   # First-time Android Studio project generation
npm run ios:open      # Open in Xcode (attach widgets/ios/OpenSolarWidget.swift target)
npm run android:open  # Open in Android Studio
```

<script lang="ts">
  // Setup wizard WifiStep — split from SetupWizard.svelte (Phase 2.2). State lives in the wizard shell; bindable props preserve it across steps.
  import { provisionWifi } from '../../api';
  let {
    back,
    demoMode,
    next,
    wifiBusy = $bindable(),
    wifiMsg = $bindable(),
    wifiPassword = $bindable(),
    wifiSkipped = $bindable(),
    wifiSsid = $bindable(),
  }: {
    back: () => void;
    demoMode: boolean;
    next: () => void;
    wifiBusy: boolean;
    wifiMsg: string | null;
    wifiPassword: string;
    wifiSkipped: boolean;
    wifiSsid: string;
  } = $props();

  async function submitWifi() {
    if (!wifiSsid.trim()) {
      wifiMsg = 'Enter your home Wi-Fi network name.';
      return;
    }
    wifiBusy = true;
    wifiMsg = null;
    try {
      if (demoMode) {
        wifiMsg = 'Demo: credentials not sent. The Pi would now join “' + wifiSsid.trim() + '”.';
      } else {
        const res = await provisionWifi({ ssid: wifiSsid.trim(), password: wifiPassword });
        wifiMsg = res.message || `Wi-Fi saved — the Pi is joining ${res.ssid}.`;
      }
      setTimeout(next, 900);
    } catch (e: any) {
      wifiMsg = e?.message ?? 'Could not save Wi-Fi credentials.';
    } finally {
      wifiBusy = false;
    }
  }
</script>

    <section class="panel">
      <h2>Home Wi-Fi</h2>
      <p>
        The Pi has no network yet — it is broadcasting its setup hotspot.
        Give it your home Wi-Fi credentials and it will join your network
        (the phone passes them over the hotspot — no BLE app needed).
        This step only appears when the Pi has no network.
      </p>
      <form
        onsubmit={(e) => {
          e.preventDefault();
          void submitWifi();
        }}
      >
        <div class="field">
          <label for="wiz-ssid">Home Wi-Fi network (SSID)</label>
          <input id="wiz-ssid" class="input" bind:value={wifiSsid} placeholder="MyHomeWiFi" autocomplete="off" />
        </div>
        <div class="field">
          <label for="wiz-wifi-pass">Wi-Fi password</label>
          <input id="wiz-wifi-pass" class="input" type="password" bind:value={wifiPassword} autocomplete="off" />
        </div>
        {#if wifiMsg}<p class="msg" role="status">{wifiMsg}</p>{/if}
        <div class="actions">
          <button class="btn" type="button" onclick={() => { wifiSkipped = true; next(); }}>Skip for now</button>
          <button class="btn primary" type="submit" disabled={wifiBusy}>{wifiBusy ? 'Saving…' : 'Connect Pi to Wi-Fi'}</button>
        </div>
      </form>
      <p class="fine">BLE provisioning (same GATT service the app uses) is an alternative path — the SoftAP form above is the PWA path.</p>
      <div class="actions"><button class="btn" onclick={back}>← Back</button></div>
    </section>

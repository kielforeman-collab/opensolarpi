<script lang="ts">
  import { onMount } from 'svelte';
  import {
    connectTailscale,
    fetchRemoteStatus,
    rotateClaimCode,
    saveConfig
  } from '../api';
  import {
    getActiveConnection,
    resetToLocalLan,
    saveTailnetInfo
  } from '../connection';
  import {
    keyExpiryInfo,
    tailnetDashboardUrl,
    TAILSCALE_ADMIN_MACHINES_URL
  } from '../onboarding';
  import type {
    ActiveConnectionInfo,
    AppConfig,
    RemoteStatusResponse
  } from '../types';

  interface Props {
    config: AppConfig | null;
    onConfigUpdated: (cfg: AppConfig) => void;
    onConnectionSwitched: (info: ActiveConnectionInfo) => void;
  }

  let { config, onConfigUpdated, onConnectionSwitched }: Props = $props();

  // Pi Remote Status
  let remoteStatus = $state<RemoteStatusResponse | null>(null);
  let piBanner = $state<string | null>(null);

  // 1-Click Tailscale form
  let tsAuthKey = $state('');
  let tsLoginServer = $state('');
  let tsMsg = $state<string | null>(null);
  let tsHint = $state<string | null>(null);

  let activeConn = $state<ActiveConnectionInfo>(getActiveConnection());

  async function refreshPiStatus() {
    try {
      remoteStatus = await fetchRemoteStatus();
      // Cache the Pi's tailnet identity so the PWA can prefer the
      // MagicDNS / 100.x address when away from home (Phase 1b #5).
      if (remoteStatus.tailscale.running) {
        saveTailnetInfo({
          dnsName: remoteStatus.tailscale.dns_name,
          ipAddresses: remoteStatus.tailscale.ip_addresses,
          tailnet: remoteStatus.tailscale.tailnet ?? null
        });
      }
    } catch {
      // handled gracefully
    }
  }

  async function handleSaveRemoteConfig() {
    if (!config) return;
    try {
      const saved = await saveConfig(config);
      onConfigUpdated(saved);
      piBanner = 'Remote access settings saved.';
      setTimeout(() => (piBanner = null), 4000);
      setTimeout(refreshPiStatus, 1200);
    } catch (e: any) {
      piBanner = `Save failed: ${e?.message}`;
    }
  }

  async function handleRotateClaim() {
    const res = await rotateClaimCode();
    if (config) {
      config.remote.claim_code = res.claim_code;
      onConfigUpdated(config);
    }
    await refreshPiStatus();
    piBanner = `Claim code rotated to ${res.claim_code}.`;
    setTimeout(() => (piBanner = null), 3500);
  }

  async function handleConnectTailscale() {
    if (!tsAuthKey.trim()) return;
    tsMsg = 'Joining Tailnet...';
    const res = await connectTailscale({
      auth_key: tsAuthKey.trim(),
      login_server: tsLoginServer.trim() || undefined
    });
    tsMsg = res.message;
    tsHint = res.command_hint ?? null;
    await refreshPiStatus();
  }

  function handleSwitchLocal() {
    resetToLocalLan();
    activeConn = getActiveConnection();
    onConnectionSwitched(activeConn);
  }

  onMount(() => {
    refreshPiStatus();
  });
</script>

<!-- Active Connection Banner (LAN ↔ Tailscale) -->
<section class="panel" style="border-color: {activeConn.transport === 'tailscale' ? 'var(--grid)' : 'var(--battery)'};">
  <div class="panel-header" style="margin-bottom:0;">
    <div>
      <h2 class="panel-title">
        Active Connection: {activeConn.siteName}
        <span class="mono" style="margin-left:8px; color:{activeConn.transport === 'tailscale' ? 'var(--grid)' : 'var(--battery)'};">
          [{activeConn.transport === 'tailscale' ? 'TAILSCALE' : 'DIRECT LAN'}{activeConn.probeRttMs ? ` · ${activeConn.probeRttMs}ms` : ''}]
        </span>
      </h2>
      <div class="panel-sub">
        Direct connection — LAN at home, Tailscale tailnet away from home · Role: <strong class="mono">{activeConn.role.toUpperCase()}</strong>
      </div>
      {#if remoteStatus?.tailscale.running}
        <!-- Phase 1b #7: the default state after the scan is simply
             "Remote: on (Tailscale)" — no mode choice up front. -->
        <div class="panel-sub" style="margin-top:6px;">
          <strong style="color:var(--battery);">Remote: on (Tailscale)</strong>
          {#if tailnetDashboardUrl({ dnsName: remoteStatus.tailscale.dns_name, ipAddresses: remoteStatus.tailscale.ip_addresses })}
            · <a class="mono" href={tailnetDashboardUrl({ dnsName: remoteStatus.tailscale.dns_name, ipAddresses: remoteStatus.tailscale.ip_addresses })}>
              {tailnetDashboardUrl({ dnsName: remoteStatus.tailscale.dns_name, ipAddresses: remoteStatus.tailscale.ip_addresses })}
            </a>
          {/if}
          <a href="/?tailnet=1" style="margin-left:8px;">Phone setup →</a>
        </div>
        {#if remoteStatus.tailscale.key_expires_at_unix}
          {@const expiry = keyExpiryInfo(remoteStatus.tailscale.key_expires_at_unix)}
          {#if expiry.level !== 'ok'}
            <div class="panel-sub" style="margin-top:4px; color:var(--danger);">{expiry.message}
              <a href={TAILSCALE_ADMIN_MACHINES_URL} target="_blank" rel="noreferrer">Disable key expiry →</a>
            </div>
          {/if}
        {/if}
      {/if}
    </div>
    {#if activeConn.transport === 'tailscale'}
      <button class="btn sm" onclick={handleSwitchLocal}>Return to Direct Local Pi</button>
    {/if}
  </div>
</section>

<!-- Pi Pairing QR Code + 1-Click Tailscale -->
{#if config && remoteStatus}
  <div class="two-col">
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Pi Pairing QR Code</h2>
          <div class="panel-sub">Ed25519 device keypair · Scan to pair another phone (same claim handshake as first boot)</div>
        </div>
      </div>

      <div style="display:flex; gap:16px; align-items:flex-start; flex-wrap:wrap; margin-bottom:14px;">
        {#if remoteStatus.pairing_qr_svg}
          <div class="qr-box">
            <img
              src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(remoteStatus.pairing_qr_svg)}`}
              alt="Pi Pairing QR Code"
            />
          </div>
        {/if}
        <div style="flex:1; min-width:210px; display:grid; gap:8px;">
          <div class="kpi-meta mono">Claim Code: <strong style="font-size:15px; color:var(--text);">{remoteStatus.claim_code}</strong></div>
          <div class="kpi-meta mono" style="word-break:break-all; font-size:11px;">Key: {remoteStatus.device_public_key}</div>
          <button class="btn sm" style="width:fit-content;" onclick={handleRotateClaim}>Rotate Claim Code</button>
        </div>
      </div>

      <!-- Phase 1b #7: mode selection no longer sits up front. The default
           is "Remote: on (Tailscale)" (banner above); the mode picker and
           LAN hint live in Advanced. -->
      <details class="advanced">
        <summary>Advanced remote settings — mode, LAN hint</summary>
        <div class="field-grid" style="margin-bottom:12px; margin-top:12px;">
          <div class="field">
            <label for="pi-rmode">Remote Access Mode</label>
            <select id="pi-rmode" class="select" bind:value={config.remote.mode}>
              <option value="local_only">Local LAN Only (Offline)</option>
              <option value="tailscale">Tailscale / Headscale VPN</option>
            </select>
          </div>
          <div class="field">
            <label for="pi-lan">LAN Probe URL Hint</label>
            <input id="pi-lan" class="input mono" bind:value={config.remote.lan_hint} placeholder="http://opensolar.local:8080" />
          </div>
        </div>

        <button class="btn primary" onclick={handleSaveRemoteConfig}>Save Pi Remote Config</button>
      </details>
      {#if piBanner}
        <p class="kpi-meta mono" style="color:var(--battery); margin-top:8px;">{piBanner}</p>
      {/if}
    </section>

    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">1-Click Tailscale / Headscale</h2>
          <div class="panel-sub">Zero-VPS mesh VPN directly from the Pi</div>
        </div>
      </div>

      <!-- Tailscale / Headscale -->
      <div class="subbox" style="margin-bottom:12px;">
        <div class="panel-header" style="margin-bottom:8px;">
          <strong>Tailscale / Headscale Mesh VPN</strong>
          <span class="status-chip">
            <span class="status-dot" class:live={remoteStatus.tailscale.running}></span>
            {remoteStatus.tailscale.running ? remoteStatus.tailscale.ip_addresses[0] ?? 'Running' : remoteStatus.tailscale.installed ? 'Stopped' : 'Not Installed'}
          </span>
        </div>
        <div class="panel-sub" style="margin-bottom:8px;">{remoteStatus.tailscale.detail}</div>
        {#if remoteStatus.tailscale.running && tailnetDashboardUrl({ dnsName: remoteStatus.tailscale.dns_name, ipAddresses: remoteStatus.tailscale.ip_addresses })}
          <div class="panel-sub" style="margin-bottom:8px;">
            Dashboard over the tailnet:
            <a class="mono" href={tailnetDashboardUrl({ dnsName: remoteStatus.tailscale.dns_name, ipAddresses: remoteStatus.tailscale.ip_addresses })}>
              {tailnetDashboardUrl({ dnsName: remoteStatus.tailscale.dns_name, ipAddresses: remoteStatus.tailscale.ip_addresses })}
            </a>
            <a href="/?tailnet=1" style="margin-left:8px;">Phone setup →</a>
          </div>
        {/if}
        <div class="field-grid" style="margin-bottom:8px;">
          <div class="field">
            <label for="ts-key">Tailscale Auth Key</label>
            <input id="ts-key" class="input mono" type="password" bind:value={tsAuthKey} placeholder="tskey-auth-..." />
          </div>
          <div class="field">
            <label for="ts-srv">Headscale Server (Optional)</label>
            <input id="ts-srv" class="input mono" bind:value={tsLoginServer} placeholder="https://hs.example.com" />
          </div>
        </div>
        <button class="btn sm primary" onclick={handleConnectTailscale}>1-Click Join Tailnet</button>
        {#if tsMsg}
          <p class="kpi-meta mono" style="margin-top:8px;">{tsMsg}</p>
        {/if}
        {#if tsHint}
          <pre class="codebox" style="margin-top:6px;">{tsHint}</pre>
        {/if}
      </div>
    </section>
  </div>
{/if}

<style>
  .advanced {
    margin-top: 4px;
  }
  .advanced summary {
    cursor: pointer;
    font-size: 13px;
    color: var(--text-muted);
  }
  .subbox {
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 12px 14px;
  }
  .qr-box {
    width: 156px;
    height: 156px;
    padding: 8px;
    background: #ffffff;
    border-radius: var(--radius-sm);
    flex-shrink: 0;
  }
  .qr-box img {
    width: 100%;
    height: 100%;
    display: block;
  }
</style>

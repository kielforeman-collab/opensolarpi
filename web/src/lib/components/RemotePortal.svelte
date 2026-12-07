<script lang="ts">
  import { onMount } from 'svelte';
  import {
    connectCloudflare,
    connectTailscale,
    fetchRemoteStatus,
    fmtWatts,
    relayAuthenticate,
    relayClaimSite,
    relayEnableTotp,
    relayFetchAlerts,
    relayFetchMembers,
    relayFetchSites,
    relayRemoveMember,
    relaySetupTotp,
    relayUpsertMember,
    rotateClaimCode,
    saveConfig
  } from '../api';
  import {
    connectToSiteWithFailover,
    getActiveConnection,
    loadRelaySession,
    resetToLocalLan,
    saveRelaySession,
    saveTailnetInfo,
    type RelaySession
  } from '../connection';
  import {
    keyExpiryInfo,
    tailnetDashboardUrl,
    TAILSCALE_ADMIN_MACHINES_URL
  } from '../onboarding';
  import type {
    ActiveConnectionInfo,
    AppConfig,
    RelayAlert,
    RelayMember,
    RelaySiteItem,
    RemoteStatusResponse,
    SiteRole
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

  // 1-Click Tailscale & Cloudflare forms
  let tsAuthKey = $state('');
  let tsLoginServer = $state('');
  let tsMsg = $state<string | null>(null);
  let tsHint = $state<string | null>(null);

  let cfToken = $state('');
  let cfMsg = $state<string | null>(null);
  let cfHint = $state<string | null>(null);

  // Relay Portal Auth & Multi-Site Directory
  const initialSession = loadRelaySession();
  let session = $state<RelaySession | null>(initialSession);
  let authRelayUrl = $state(initialSession?.relayUrl ?? 'http://127.0.0.1:8443');
  let authEmail = $state(initialSession?.email ?? '');
  let authPassword = $state('');
  let authTotp = $state('');
  let authError = $state<string | null>(null);
  let authBusy = $state(false);

  let sites = $state<RelaySiteItem[]>([]);
  let alerts = $state<RelayAlert[]>([]);
  let claimInput = $state('');
  let claimSiteName = $state('');
  let claimMsg = $state<string | null>(null);

  // TOTP 2FA setup
  let totpSetup = $state<{ secret: string; otpauth_uri: string; qr_svg?: string } | null>(null);
  let totpVerifyCode = $state('');
  let totpMsg = $state<string | null>(null);

  // Per-Site RBAC member manager
  let rbacSiteId = $state<string | null>(null);
  let rbacMembers = $state<RelayMember[]>([]);
  let rbacCallerRole = $state<SiteRole>('viewer');
  let newMemberEmail = $state('');
  let newMemberRole = $state<SiteRole>('viewer');
  let newMemberSsh = $state(false);
  let rbacMsg = $state<string | null>(null);

  let activeConn = $state<ActiveConnectionInfo>(getActiveConnection());

  async function refreshPiStatus() {
    try {
      remoteStatus = await fetchRemoteStatus();
      if (remoteStatus.relay_url && !session) {
        authRelayUrl = remoteStatus.relay_url
          .replace(/^wss:\/\//, 'https://')
          .replace(/^ws:\/\//, 'http://');
      }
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

  async function refreshRelayDirectory() {
    if (!session) return;
    try {
      const [s, a] = await Promise.all([relayFetchSites(session), relayFetchAlerts(session)]);
      sites = s;
      alerts = a;
    } catch (e: any) {
      authError = `Relay sync failed: ${e?.message}`;
    }
  }

  async function handleSaveRemoteConfig() {
    if (!config) return;
    try {
      const saved = await saveConfig(config);
      onConfigUpdated(saved);
      piBanner = 'Remote access settings saved. Reverse tunnel will apply changes automatically.';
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

  async function handleConnectCloudflare() {
    if (!cfToken.trim()) return;
    cfMsg = 'Configuring Cloudflare Tunnel...';
    const res = await connectCloudflare(cfToken.trim());
    cfMsg = res.message;
    cfHint = res.command_hint ?? null;
    await refreshPiStatus();
  }

  async function handleRelayAuth(register: boolean) {
    authBusy = true;
    authError = null;
    try {
      const sess = await relayAuthenticate({
        relayUrl: authRelayUrl,
        email: authEmail,
        password: authPassword,
        totpCode: authTotp || undefined,
        register
      });
      session = sess;
      saveRelaySession(sess);
      authPassword = '';
      authTotp = '';
      await refreshRelayDirectory();
    } catch (e: any) {
      authError = e?.message ?? String(e);
    } finally {
      authBusy = false;
    }
  }

  function handleLogout() {
    session = null;
    sites = [];
    alerts = [];
    rbacSiteId = null;
    saveRelaySession(null);
    resetToLocalLan();
    activeConn = getActiveConnection();
    onConnectionSwitched(activeConn);
  }

  async function handleClaimSite() {
    if (!session || !claimInput.trim()) return;
    claimMsg = null;
    let code = claimInput.trim();
    // Allow pasting full QR JSON payload directly
    if (code.startsWith('{')) {
      try {
        const parsed = JSON.parse(code);
        if (parsed.claim_code) code = parsed.claim_code;
      } catch {
        // treat as literal code
      }
    }
    try {
      const res = await relayClaimSite(session, code, claimSiteName.trim() || undefined);
      claimMsg = `Claimed "${res.site?.site_name}" (${res.site?.site_id}) as Owner.`;
      claimInput = '';
      claimSiteName = '';
      await refreshRelayDirectory();
    } catch (e: any) {
      claimMsg = `Claim error: ${e?.message}`;
    }
  }

  async function handleSwitchSite(site: RelaySiteItem) {
    if (!session) return;
    const info = await connectToSiteWithFailover(site, session);
    activeConn = info;
    onConnectionSwitched(info);
  }

  function handleSwitchLocal() {
    resetToLocalLan();
    activeConn = getActiveConnection();
    onConnectionSwitched(activeConn);
  }

  async function openRbac(siteId: string) {
    if (!session) return;
    rbacSiteId = siteId;
    rbacMsg = null;
    try {
      const res = await relayFetchMembers(session, siteId);
      rbacMembers = res.members;
      rbacCallerRole = res.caller_role;
    } catch (e: any) {
      rbacMsg = e?.message;
    }
  }

  async function handleUpsertMember() {
    if (!session || !rbacSiteId || !newMemberEmail.trim()) return;
    rbacMsg = null;
    try {
      rbacMembers = await relayUpsertMember(
        session,
        rbacSiteId,
        newMemberEmail.trim(),
        newMemberRole,
        newMemberSsh
      );
      newMemberEmail = '';
      rbacMsg = 'Member RBAC permissions updated.';
    } catch (e: any) {
      rbacMsg = e?.message;
    }
  }

  async function handleRemoveMember(email: string) {
    if (!session || !rbacSiteId) return;
    await relayRemoveMember(session, rbacSiteId, email);
    await openRbac(rbacSiteId);
  }

  async function handleSetupTotp() {
    if (!session) return;
    totpSetup = await relaySetupTotp(session);
    totpMsg = null;
  }

  async function handleEnableTotp() {
    if (!session || !totpVerifyCode.trim()) return;
    try {
      await relayEnableTotp(session, totpVerifyCode.trim());
      totpMsg = '2FA TOTP enabled on your Relay account.';
      totpSetup = null;
      totpVerifyCode = '';
    } catch (e: any) {
      totpMsg = e?.message;
    }
  }

  onMount(() => {
    refreshPiStatus();
    if (session) {
      refreshRelayDirectory();
    }
  });
</script>

<!-- Active Connection Banner (LAN ↔ Relay Automatic Failover) -->
<section class="panel" style="border-color: {activeConn.transport === 'relay' ? 'var(--grid)' : 'var(--battery)'};">
  <div class="panel-header" style="margin-bottom:0;">
    <div>
      <h2 class="panel-title">
        Active Connection: {activeConn.siteName}
        <span class="mono" style="margin-left:8px; color:{activeConn.transport === 'relay' ? 'var(--grid)' : 'var(--battery)'};">
          [{activeConn.transport === 'relay' ? 'RELAY TUNNEL' : 'DIRECT LAN'}{activeConn.probeRttMs ? ` · ${activeConn.probeRttMs}ms` : ''}]
        </span>
      </h2>
      <div class="panel-sub">
        Automatic 400ms LAN probe fails over transparently to zero-storage OpenSolarPi Relay when away from home · Role: <strong class="mono">{activeConn.role.toUpperCase()}</strong>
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
    {#if activeConn.transport === 'relay'}
      <button class="btn sm" onclick={handleSwitchLocal}>Return to Direct Local Pi</button>
    {/if}
  </div>
</section>

<!-- Multi-Site Relay Portal & RBAC -->
<section class="panel">
  <div class="panel-header">
    <div>
      <h2 class="panel-title">OpenSolarPi Multi-Site Relay Portal (Zero-Storage Proxy)</h2>
      <div class="panel-sub">
        Single login across multiple Raspberry Pis with Argon2id + TOTP 2FA + Per-Site RBAC (Owner / Admin / Viewer / SSH)
      </div>
    </div>
    {#if session}
      <div style="display:flex; gap:8px; align-items:center; flex-wrap:wrap;">
        <span class="status-chip mono">{session.email} @ {session.relayUrl}</span>
        <button class="btn sm" onclick={refreshRelayDirectory}>Refresh Sites</button>
        <button class="btn sm" onclick={handleSetupTotp}>2FA Setup</button>
        <button class="btn sm" style="color:var(--danger);" onclick={handleLogout}>Sign Out</button>
      </div>
    {/if}
  </div>

  {#if !session}
    <div class="field-grid" style="margin-bottom:12px;">
      <div class="field">
        <label for="rel-url">Self-Hosted Relay URL</label>
        <input id="rel-url" class="input mono" bind:value={authRelayUrl} placeholder="https://relay.example.com" />
      </div>
      <div class="field">
        <label for="rel-email">Email</label>
        <input id="rel-email" class="input" type="email" bind:value={authEmail} placeholder="you@example.com" />
      </div>
      <div class="field">
        <label for="rel-pass">Password (8+ chars)</label>
        <input id="rel-pass" class="input" type="password" bind:value={authPassword} />
      </div>
      <div class="field">
        <label for="rel-totp">2FA TOTP Code (if enabled)</label>
        <input id="rel-totp" class="input mono" bind:value={authTotp} placeholder="123456" />
      </div>
    </div>
    <div style="display:flex; gap:8px; align-items:center; flex-wrap:wrap;">
      <button class="btn primary" onclick={() => handleRelayAuth(false)} disabled={authBusy}>Sign In to Relay</button>
      <button class="btn" onclick={() => handleRelayAuth(true)} disabled={authBusy}>Create Account</button>
      {#if authError}
        <span class="c-danger mono" style="font-size:12px;">{authError}</span>
      {/if}
    </div>
  {:else}
    {#if totpSetup}
      <div class="subbox" style="margin-bottom:14px;">
        <div class="panel-title" style="margin-bottom:6px;">Enable TOTP 2FA</div>
        <p class="kpi-meta" style="margin-bottom:10px;">
          Scan the code with Google Authenticator (or any TOTP app), then enter the
          6-digit code it shows. 2FA only turns on after a correct code.
        </p>
        {#if totpSetup.qr_svg}
          <div class="qr-box">
            <img
              src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(totpSetup.qr_svg)}`}
              alt="Authenticator QR Code"
            />
          </div>
        {/if}
        <div class="kpi-meta mono" style="margin-bottom:8px;">Secret: <strong>{totpSetup.secret}</strong></div>
        <div style="display:flex; gap:8px; align-items:center; flex-wrap:wrap;">
          <input class="input mono" style="width:140px;" bind:value={totpVerifyCode} placeholder="6-digit code" />
          <button class="btn sm primary" onclick={handleEnableTotp}>Verify & Enable 2FA</button>
          <button class="btn sm" onclick={() => (totpSetup = null)}>Cancel</button>
        </div>
      </div>
    {/if}
    {#if totpMsg}
      <p class="kpi-meta mono" style="color:var(--battery); margin-bottom:10px;">{totpMsg}</p>
    {/if}

    <!-- Claim a Raspberry Pi -->
    <div class="subbox" style="margin-bottom:14px;">
      <div class="panel-title" style="margin-bottom:8px;">Claim a Raspberry Pi (Claim Code or QR JSON)</div>
      <div class="field-grid" style="margin-bottom:10px;">
        <div class="field">
          <label for="claim-code">Claim Code</label>
          <input
            id="claim-code"
            class="input mono"
            bind:value={claimInput}
            placeholder={remoteStatus?.claim_code ?? 'OSP-XXXX-XXXX'}
          />
        </div>
        <div class="field">
          <label for="claim-name">Friendly Site Name (Optional)</label>
          <input id="claim-name" class="input" bind:value={claimSiteName} placeholder="Home RX-12K" />
        </div>
      </div>
      <div style="display:flex; gap:8px; align-items:center; flex-wrap:wrap;">
        <button class="btn sm primary" onclick={handleClaimSite}>Claim Pi Site</button>
        {#if remoteStatus?.claim_code}
          <button class="btn sm" onclick={() => (claimInput = remoteStatus?.claim_code ?? '')}>
            Use This Pi's Code ({remoteStatus.claim_code})
          </button>
        {/if}
        {#if claimMsg}
          <span class="kpi-meta mono" style="color:var(--battery);">{claimMsg}</span>
        {/if}
      </div>
    </div>

    <!-- Multi-Site Switcher Cards -->
    {#if sites.length === 0}
      <p class="panel-sub">No sites claimed yet. Switch a Pi to <strong>OpenRelay</strong> mode below and claim its code above.</p>
    {:else}
      <div class="two-col" style="margin-bottom:14px;">
        {#each sites as s (s.site_id)}
          <article class="subbox" style="border-color:{activeConn.siteId === s.site_id ? 'var(--solar)' : 'var(--border)'};">
            <div class="panel-header" style="margin-bottom:8px;">
              <div>
                <strong>{s.site_name}</strong>
                <div class="panel-sub mono">{s.site_id} · role: {s.role} · ssh: {s.ssh_enabled && s.pi_ssh_enabled ? 'ready' : 'off'}</div>
              </div>
              <span class="status-chip">
                <span class="status-dot" class:live={s.online} class:offline={!s.online}></span>
                {s.online ? 'Online' : 'Offline'}
              </span>
            </div>
            {#if s.live_pill}
              <div class="kpi-meta mono" style="display:flex; gap:12px; flex-wrap:wrap; margin-bottom:10px;">
                <span class="c-battery">SOC: {s.live_pill.soc_pct ?? '—'}%</span>
                <span class="c-solar">PV: {s.live_pill.pv_power_w !== null ? fmtWatts(s.live_pill.pv_power_w) : '—'}</span>
                <span class="c-load">Load: {s.live_pill.load_power_w !== null ? fmtWatts(s.live_pill.load_power_w) : '—'}</span>
              </div>
            {/if}
            <div style="display:flex; gap:8px; flex-wrap:wrap;">
              <button class="btn sm primary" onclick={() => handleSwitchSite(s)} disabled={!s.online}>
                {activeConn.siteId === s.site_id ? 'Connected' : 'Connect (Auto LAN↔Relay)'}
              </button>
              <button class="btn sm" onclick={() => openRbac(s.site_id)}>RBAC Members</button>
            </div>
          </article>
        {/each}
      </div>
    {/if}

    <!-- Per-Site RBAC Panel -->
    {#if rbacSiteId}
      <div class="subbox" style="margin-bottom:14px;">
        <div class="panel-header" style="margin-bottom:8px;">
          <div class="panel-title">Per-Site RBAC Members — <span class="mono">{rbacSiteId}</span></div>
          <button class="btn sm" onclick={() => (rbacSiteId = null)}>Close</button>
        </div>
        <div class="table-wrap" style="margin-bottom:10px;">
          <table>
            <thead>
              <tr>
                <th>Email</th>
                <th>Role</th>
                <th>E2EE SSH</th>
                <th></th>
              </tr>
            </thead>
            <tbody class="mono">
              {#each rbacMembers as m}
                <tr>
                  <td>{m.email}</td>
                  <td>{m.role}</td>
                  <td>{m.ssh_enabled ? 'Allowed' : 'Blocked'}</td>
                  <td>
                    {#if rbacCallerRole === 'owner' && m.email !== session.email}
                      <button class="btn sm" style="color:var(--danger);" onclick={() => handleRemoveMember(m.email)}>Revoke</button>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        {#if rbacCallerRole === 'owner'}
          <div class="field-grid" style="margin-bottom:8px;">
            <div class="field">
              <label for="m-email">Member Email</label>
              <input id="m-email" class="input" bind:value={newMemberEmail} placeholder="guest@example.com" />
            </div>
            <div class="field">
              <label for="m-role">Role</label>
              <select id="m-role" class="select" bind:value={newMemberRole}>
                <option value="viewer">Viewer (Read-Only)</option>
                <option value="admin">Admin (Control & Rules)</option>
                <option value="owner">Owner (Full + RBAC)</option>
              </select>
            </div>
            <div class="field" style="justify-content:flex-end;">
              <label><input type="checkbox" bind:checked={newMemberSsh} /> Allow E2EE SSH</label>
            </div>
          </div>
          <button class="btn sm primary" onclick={handleUpsertMember}>Add / Update Member</button>
          {#if rbacMsg}
            <span class="kpi-meta mono" style="margin-left:10px;">{rbacMsg}</span>
          {/if}
        {/if}
      </div>
    {/if}

    {#if alerts.length > 0}
      <div class="subbox">
        <div class="panel-title" style="margin-bottom:6px;">Pi Heartbeat Offline / Recovery Alerts</div>
        <div class="table-wrap">
          <table>
            <tbody class="mono" style="font-size:12px;">
              {#each alerts.slice(0, 8) as a}
                <tr>
                  <td>{new Date(a.timestamp).toLocaleString()}</td>
                  <td>{a.site_id}</td>
                  <td style="color:{a.severity === 'critical' ? 'var(--danger)' : 'var(--battery)'};">{a.title}</td>
                  <td style="font-family:var(--font-sans); color:var(--text-muted);">{a.message}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </div>
    {/if}
  {/if}
</section>

<!-- Pi Pairing QR Code + Outbound Tunnel + 1-Click Tailscale & Cloudflare -->
{#if config && remoteStatus}
  <div class="two-col">
    <section class="panel">
      <div class="panel-header">
        <div>
          <h2 class="panel-title">Pi Pairing QR Code & Reverse Tunnel</h2>
          <div class="panel-sub">Ed25519 device keypair · Outbound-only tunnel · Zero router port forwarding</div>
        </div>
        <span class="status-chip">
          <span class="status-dot" class:live={remoteStatus.tunnel.connected} class:offline={config.remote.mode === 'open_relay' && !remoteStatus.tunnel.connected}></span>
          {remoteStatus.tunnel.connected
            ? `Relay Connected${remoteStatus.tunnel.rtt_ms ? ` · ${remoteStatus.tunnel.rtt_ms}ms` : ''}`
            : config.remote.mode}
        </span>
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
          {#if remoteStatus.tunnel.last_error}
            <div class="c-danger mono" style="font-size:11px;">{remoteStatus.tunnel.last_error}</div>
          {/if}
        </div>
      </div>

      <!-- Phase 1b #7: mode selection no longer sits up front. The default
           is "Remote: on (Tailscale)" (banner above); the mode picker,
           relay URL, LAN hint and SSH options live in Advanced. -->
      <details class="advanced">
        <summary>Advanced remote settings — mode, relay URL, LAN hint, SSH</summary>
        <div class="field-grid" style="margin-bottom:12px; margin-top:12px;">
          <div class="field">
            <label for="pi-rmode">Remote Access Mode</label>
            <select id="pi-rmode" class="select" bind:value={config.remote.mode}>
              <option value="local_only">Local LAN Only (Offline)</option>
              <option value="open_relay">OpenSolarPi Reverse-Tunnel Relay</option>
              <option value="tailscale">Tailscale / Headscale VPN</option>
              <option value="cloudflare_tunnel">Cloudflare Tunnel</option>
            </select>
          </div>
          <div class="field">
            <label for="pi-rurl">Relay URL</label>
            <input id="pi-rurl" class="input mono" bind:value={config.remote.relay_url} />
          </div>
          <div class="field">
            <label for="pi-lan">LAN Probe URL Hint</label>
            <input id="pi-lan" class="input mono" bind:value={config.remote.lan_hint} placeholder="http://opensolar.local:8080" />
          </div>
          <div class="field">
            <label for="pi-sshp">Local SSH Port</label>
            <input id="pi-sshp" class="input mono" type="number" bind:value={config.remote.ssh_port} />
          </div>
        </div>

        <div style="margin-bottom:12px; font-size:13px;">
          <label>
            <input type="checkbox" bind:checked={config.remote.ssh_enabled} />
            Enable E2EE Remote SSH Forwarding (key-only recommended; `ProxyCommand oscli ssh proxy {config.site_id}`)
          </label>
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
          <h2 class="panel-title">1-Click Tailscale / Headscale & Cloudflare Tunnel</h2>
          <div class="panel-sub">Zero-VPS mesh VPN or personal-domain tunnel directly from the Pi</div>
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

      <!-- Cloudflare Tunnel -->
      <div class="subbox">
        <div class="panel-header" style="margin-bottom:8px;">
          <strong>Cloudflare Tunnel (cloudflared)</strong>
          <span class="status-chip">
            <span class="status-dot" class:live={remoteStatus.cloudflare.running}></span>
            {remoteStatus.cloudflare.running ? 'Tunnel Running' : remoteStatus.cloudflare.token_configured ? 'Token Saved' : 'Unconfigured'}
          </span>
        </div>
        <div class="panel-sub" style="margin-bottom:8px;">{remoteStatus.cloudflare.detail}</div>
        <div class="field" style="margin-bottom:8px;">
          <label for="cf-tok">Cloudflare Tunnel Token</label>
          <input id="cf-tok" class="input mono" type="password" bind:value={cfToken} placeholder="eyJhIjoi..." />
        </div>
        <button class="btn sm primary" onclick={handleConnectCloudflare}>1-Click Activate Cloudflare Tunnel</button>
        {#if cfMsg}
          <p class="kpi-meta mono" style="margin-top:8px;">{cfMsg}</p>
        {/if}
        {#if cfHint}
          <pre class="codebox" style="margin-top:6px;">{cfHint}</pre>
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

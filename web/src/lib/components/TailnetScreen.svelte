<script lang="ts">
  /**
   * Phase 1b #4 — phone joins the same tailnet: post-join screen.
   * Shows the dashboard's tailnet URL as a tappable/copyable link
   * (http://<pi>.<tailnet>.ts.net:18081 for v1, plain HTTP over the
   * tailnet — the WireGuard tunnel is the encryption), a deep link to the
   * Tailscale app in the store, the "Disable key expiry" instruction +
   * deep link (Admin Console → Machines → Pi), and key-expiry warnings
   * surfaced from the status endpoint (Phase 1b #6).
   *
   * `?demo=1` renders with sample tailnet data for preview/screenshots.
   */
  import { onMount } from 'svelte';
  import { fetchRemoteStatus } from '../api';
  import { loadTailnetInfo, saveTailnetInfo } from '../connection';
  import {
    keyExpiryInfo,
    tailnetDashboardUrl,
    TAILSCALE_ADMIN_MACHINES_URL,
    TAILSCALE_APP_LINKS,
    type TailnetInfo
  } from '../onboarding';

  const demoMode =
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('demo') === '1';

  const DEMO_TAILNET: TailnetInfo = {
    dnsName: 'opensolarpi.demo-tailnet.ts.net',
    ipAddresses: ['100.64.1.23'],
    tailnet: 'demo@gmail.com'
  };

  let tailnet = $state<TailnetInfo | null>(null);
  let keyExpiresAt = $state<number | null>(null);
  let loadError = $state<string | null>(null);
  let copied = $state(false);

  const dashboardUrl = $derived(tailnet ? tailnetDashboardUrl(tailnet) : null);
  const expiry = $derived(keyExpiryInfo(keyExpiresAt));

  async function refresh() {
    if (demoMode) {
      tailnet = DEMO_TAILNET;
      keyExpiresAt = Math.floor(Date.now() / 1000) + 172 * 86400;
      return;
    }
    const cached = loadTailnetInfo();
    if (cached) tailnet = cached;
    try {
      const status = await fetchRemoteStatus();
      const info: TailnetInfo = {
        dnsName: status.tailscale.dns_name,
        ipAddresses: status.tailscale.ip_addresses,
        tailnet: status.tailscale.tailnet ?? null
      };
      if (info.dnsName || info.ipAddresses.length > 0) {
        tailnet = info;
        saveTailnetInfo(info);
      }
      keyExpiresAt = status.tailscale.key_expires_at_unix ?? null;
      loadError = null;
    } catch (e: any) {
      loadError = e?.message ?? 'Could not reach the daemon';
    }
  }

  async function copyUrl() {
    if (!dashboardUrl) return;
    try {
      await navigator.clipboard.writeText(dashboardUrl);
      copied = true;
      setTimeout(() => (copied = false), 2500);
    } catch {
      // Clipboard API unavailable (insecure context) — the link itself is tappable.
      copied = false;
    }
  }

  onMount(() => {
    void refresh();
  });
</script>

<div class="tailnet-screen">
  <header>
    <div class="brand">OpenSolarPi</div>
    <h1>Remote access is on</h1>
    <p class="lede">
      Your Pi joined your Tailscale network. Install the Tailscale app on
      this phone, sign in with the same Google account, and this link works
      at home and away — direct WireGuard, no tunnel hop.
    </p>
  </header>

  {#if demoMode}
    <div class="notice">Demo preview — sample tailnet data. No daemon connected.</div>
  {/if}
  {#if loadError && !tailnet}
    <div class="notice warn" role="alert">
      Could not reach the daemon ({loadError}). If the Pi already joined a
      tailnet, open this screen again once you are on the same network.
    </div>
  {/if}

  <section class="panel">
    <h2>Your Pi, anywhere</h2>
    {#if dashboardUrl}
      <p>
        <a class="tailnet-link mono" href={dashboardUrl}>{dashboardUrl}</a>
      </p>
      <div class="actions">
        <a class="btn primary" href={dashboardUrl}>Open the dashboard</a>
        <button class="btn" onclick={copyUrl}>{copied ? 'Copied ✓' : 'Copy link'}</button>
      </div>
      <p class="fine">
        Plain HTTP on port 18081 for v1 — the WireGuard tunnel itself is the
        encryption, so no certificate step is needed. (A future step adds
        <span class="mono"> https://&lt;pi&gt;.&lt;tailnet&gt;.ts.net</span>
        via <span class="mono">tailscale serve</span>.)
      </p>
    {:else}
      <p>
        The Pi has not joined a tailnet yet, or its MagicDNS name is not
        known here. Finish the Tailscale sign-in on the
        <a href="/?setup=1">first-run screen</a> first.
      </p>
    {/if}
  </section>

  <section class="panel">
    <h2>Get the Tailscale app</h2>
    <p>
      The phone needs the Tailscale app to join the same tailnet. Sign in
      with the same Google account you used for the Pi, then toggle
      <strong>Connect</strong> on.
    </p>
    <div class="actions">
      <a class="btn" href={TAILSCALE_APP_LINKS.ios} target="_blank" rel="noreferrer">Tailscale on the App Store</a>
      <a class="btn" href={TAILSCALE_APP_LINKS.android} target="_blank" rel="noreferrer">Tailscale on Google Play</a>
    </div>
  </section>

  <section class="panel" class:expiry-warn={expiry.level === 'warn'} class:expiry-critical={expiry.level === 'critical' || expiry.level === 'expired'}>
    <h2>Keep it connected — key expiry</h2>
    <p role="status">{expiry.message}</p>
    <p>
      Tailscale node keys expire after 180 days by default. When the Pi’s
      key lapses it drops off the tailnet until it is re-authenticated from
      the Pi. Avoid that entirely:
    </p>
    <ol>
      <li>
        Open the
        <a href={TAILSCALE_ADMIN_MACHINES_URL} target="_blank" rel="noreferrer">Tailscale admin console → Machines</a>
      </li>
      <li>Find this Pi in the machine list</li>
      <li>Open its settings and turn on <strong>Disable key expiry</strong></li>
    </ol>
    <div class="actions">
      <a class="btn primary" href={TAILSCALE_ADMIN_MACHINES_URL} target="_blank" rel="noreferrer">Open Admin Console → Machines</a>
    </div>
    <p class="fine">
      The phone’s own key also expires in 180 days, but re-authenticating in
      the app is a single tap — the Pi side is the one that strands you.
    </p>
  </section>

  <div class="actions">
    <a class="btn" href="/?wizard=1">Continue to guided setup →</a>
    <a class="btn" href="/">Back to the dashboard</a>
  </div>
</div>

<style>
  .tailnet-screen {
    max-width: 640px;
    margin: 0 auto;
    padding: 24px 16px 48px;
    display: grid;
    gap: 16px;
  }
  .brand {
    font-weight: 700;
    letter-spacing: 0.04em;
    color: var(--solar, #ffb000);
  }
  h1 {
    font-size: 30px;
    margin: 6px 0 4px;
  }
  .lede {
    color: var(--text-muted, #888);
    font-size: 15px;
    margin: 0;
  }
  .notice {
    border: 1px solid var(--border, #333);
    border-radius: 10px;
    padding: 10px 12px;
    font-size: 13px;
  }
  .notice.warn {
    border-color: var(--danger, #e5484d);
  }
  .tailnet-link {
    font-size: 17px;
    word-break: break-all;
  }
  .actions {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
    margin-top: 10px;
  }
  .fine {
    color: var(--text-muted, #888);
    font-size: 12.5px;
  }
  .expiry-warn {
    border-color: var(--solar, #ffb000);
  }
  .expiry-critical {
    border-color: var(--danger, #e5484d);
  }
</style>

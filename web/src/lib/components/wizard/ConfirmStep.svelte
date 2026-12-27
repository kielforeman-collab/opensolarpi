<script lang="ts">
  import type { DetectKind, DetectState } from './detectState';
  // Setup wizard ConfirmStep — split from SetupWizard.svelte (Phase 2.2). State lives in the wizard shell; bindable props preserve it across steps.
  import { type TailscaleLoginStatus } from '../../types';
  let {
    back,
    claimed = $bindable(),
    confirmedLabel,
    hasGenerator = $bindable(),
    hotspotPwDone = $bindable(),
    installDone = $bindable(),
    isStandalone,
    next,
    osPwDone = $bindable(),
    softapActive = $bindable(),
    tsLogin = $bindable(),
    tsSkipped = $bindable(),
    wifiSkipped = $bindable(),
    wifiSsid = $bindable(),
  }: {
    back: () => void;
    claimed: boolean;
    confirmedLabel: (kind: DetectKind) => string | null;
    hasGenerator: boolean | null;
    hotspotPwDone: boolean;
    installDone: boolean;
    isStandalone: boolean;
    next: () => void;
    osPwDone: boolean;
    softapActive: boolean;
    tsLogin: TailscaleLoginStatus | null;
    tsSkipped: boolean;
    wifiSkipped: boolean;
    wifiSsid: string;
  } = $props();
</script>

    <section class="panel">
      <h2>Confirm</h2>
      <p>Check what setup found before it goes live:</p>
      <ul class="summary">
        <li>Phone paired: <strong>{claimed ? 'Yes' : 'Not yet'}</strong></li>
        <li>
          Passwords:
          <strong>
            {[
              osPwDone ? 'OS changed' : null,
              hotspotPwDone ? 'hotspot changed' : null
            ]
              .filter(Boolean)
              .join(', ') || 'Kept as shipped'}
          </strong>
        </li>
        {#if softapActive || wifiSsid}
          <li>Home Wi-Fi: <strong>{wifiSkipped ? 'Skipped for now' : wifiSsid ? wifiSsid : 'Not entered'}</strong></li>
        {/if}
        <li>App installed: <strong>{isStandalone || installDone ? 'Yes' : 'Not yet — browser menu → Install app'}</strong></li>
        <li>
          Remote access:
          <strong>
            {tsLogin?.state === 'connected'
              ? `Tailscale (${tsLogin.tailnet ?? 'joined'})`
              : tsSkipped
                ? 'Skipped — local only, set up later in Settings'
                : 'Not set up'}
          </strong>
        </li>
        <li>
          Inverter:
          <strong>{confirmedLabel('inverter') ?? 'Not added yet'}</strong>
        </li>
        <li>
          Batteries:
          <strong>{confirmedLabel('battery') ?? 'Not added yet'}</strong>
        </li>
        <li>
          Generator:
          <strong>
            {hasGenerator === true
              ? 'Yes — AGS detail in Settings → Power'
              : hasGenerator === false
                ? 'No'
                : 'Not answered'}
          </strong>
        </li>
      </ul>
      <p class="fine">
        Anything marked “not added yet” was not detected or confirmed in
        this run — nothing was guessed. You can finish setup now and add
        devices later from Devices → + Add device or Settings → Devices.
      </p>
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        <button class="btn primary" onclick={next}>Finish setup →</button>
      </div>
    </section>

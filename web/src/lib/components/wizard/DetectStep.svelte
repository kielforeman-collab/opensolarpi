<script lang="ts">
  // Setup wizard DetectStep — split from SetupWizard.svelte (Phase 2.2). State lives in the wizard shell; bindable props preserve it across steps.
  import {
    DetectionNotAvailableError,
    confirmDetectionCandidate,
    fetchConfig,
    fetchProfiles,
    fetchSerialPorts,
    pollDetectionScan,
    saveConfig,
    startDetectionScan
  } from '../../api';
  import {
    type DeviceConfig,
    type DeviceProfileSummary
  } from '../../types';
  import { type FirstBootStepId } from '../../firstBoot';
  import {
    confidenceBand,
    confidencePct,
    profilesForKind,
    sortCandidatesByConfidence
  } from '../../detection';
  import type { DetectKind, DetectState } from './detectState';
  let {
    back,
    confirmedLabel,
    demoMode,
    detectFor,
    manualBaud = $bindable(),
    manualBusy = $bindable(),
    manualError = $bindable(),
    manualName = $bindable(),
    manualPort = $bindable(),
    manualProfileId = $bindable(),
    manualUnitId = $bindable(),
    next,
    profiles = $bindable(),
    profilesLoaded = $bindable(),
    serialPorts = $bindable(),
    step = $bindable(),
  }: {
    back: () => void;
    confirmedLabel: (kind: DetectKind) => string | null;
    demoMode: boolean;
    detectFor: (kind: DetectKind) => DetectState;
    manualBaud: number;
    manualBusy: boolean;
    manualError: string | null;
    manualName: string;
    manualPort: string;
    manualProfileId: string;
    manualUnitId: number;
    next: () => void;
    profiles: DeviceProfileSummary[];
    profilesLoaded: boolean;
    serialPorts: Array<{ path: string; persistent_by_id: string | null; description: string }>;
    step: FirstBootStepId;
  } = $props();

  const kind = $derived(step === 'battery' ? 'battery' : 'inverter');
  const st = $derived(detectFor(kind));

  async function runDetection(kind: DetectKind) {
    const st = detectFor(kind);
    st.phase = 'scanning';
    st.error = null;
    st.candidates = [];
    st.selected = null;
    st.confirmError = null;
    st.showManual = false;
    try {
      if (demoMode) {
        // Demo fixtures are labelled as such — never presented as a real scan.
        await new Promise((r) => setTimeout(r, 600));
        st.candidates =
          kind === 'inverter'
            ? [
                {
                  port: '/dev/ttyUSB0',
                  profile_id: 'ruixu_rx12k_saj_h2',
                  kind: 'inverter',
                  baud: 9600,
                  unit_id: 1,
                  confidence: 0.97,
                  evidence: 'Demo — not a real scan'
                }
              ]
            : [
                  {
                    port: '/dev/ttyUSB1',
                    profile_id: 'ruixu_rx_lfp48100_bms',
                    kind: 'battery',
                    baud: 9600,
                    unit_id: 1,
                    confidence: 0.93,
                    evidence: 'Demo — not a real scan'
                  }
                ];
        st.scanId = 'demo-scan';
        st.phase = 'done';
        st.selected = st.candidates.length ? 0 : null;
        return;
      }
      const { scan_id } = await startDetectionScan();
      st.scanId = scan_id;
      const final = await pollDetectionScan(scan_id, {
        onUpdate: (s) => {
          st.candidates = sortCandidatesByConfidence(s.candidates.filter((c) => c.kind === kind));
        }
      });
      if (final.status === 'failed') {
        st.phase = 'failed';
        st.error = final.error ?? final.message ?? 'The detection scan failed on the daemon.';
        return;
      }
      st.candidates = sortCandidatesByConfidence(final.candidates.filter((c) => c.kind === kind));
      st.phase = 'done';
      st.selected = st.candidates.length ? 0 : null;
    } catch (e: any) {
      if (e instanceof DetectionNotAvailableError) {
        st.phase = 'unavailable';
        st.error = e.message;
      } else {
        st.phase = 'failed';
        st.error = e?.message ?? 'Detection scan failed.';
      }
    }
  }

  async function confirmCandidate(kind: DetectKind) {
    const st = detectFor(kind);
    if (st.selected === null || !st.scanId) return;
    st.confirmBusy = true;
    st.confirmError = null;
    try {
      if (demoMode) {
        const c = st.candidates[st.selected];
        st.confirmed = {
          id: `demo-${kind}-1`,
          name: `Demo ${c.profile_id} (demo data)`,
          profile_id: c.profile_id,
          enabled: true,
          allow_writes: false,
          transport: { type: 'modbus_rtu', port: '/dev/ttyUSB0', baud_rate: 9600, unit_id: 1 }
        };
        st.confirmedVerification = null;
        return;
      }
      const res = await confirmDetectionCandidate(st.scanId, st.selected);
      st.confirmed = res.device;
      st.confirmedVerification = res.map_verified;
      // AGS/dry-contact detail is deferred to Settings → Power →
      // Generator (Dec 11 decision); setup asks generator yes/no only.
    } catch (e: any) {
      st.confirmError = e?.message ?? 'Could not confirm that device.';
    } finally {
      st.confirmBusy = false;
    }
  }

  async function loadManualLists() {
    if (profilesLoaded) return;
    try {
      const [ps, ports] = await Promise.all([
        fetchProfiles().catch(() => [] as DeviceProfileSummary[]),
        fetchSerialPorts().catch(() => [])
      ]);
      profiles = ps;
      serialPorts = ports;
      profilesLoaded = true;
      if (!manualPort && ports.length) manualPort = ports[0].path;
    } catch {
      // Lists stay empty; the form still allows a typed port + profile id.
    }
  }

  async function openManual(kind: DetectKind) {
    const st = detectFor(kind);
    st.showManual = true;
    await loadManualLists();
    const list = profilesForKind(profiles, kind);
    if (!manualProfileId && list.length) manualProfileId = list[0].id;
    if (!manualName) {
      manualName = kind === 'inverter' ? 'Inverter' : 'Battery bank';
    }
  }

  /** Manual add: same shape Settings → Devices saves (append a
   *  DeviceConfig, PUT /api/v1/config). No guessing — the user picks the
   *  profile and the transport. */
  async function saveManualDevice(kind: DetectKind) {
    const st = detectFor(kind);
    manualError = null;
    if (!manualProfileId) {
      manualError = 'Pick a hardware profile first.';
      return;
    }
    if (!manualPort.trim()) {
      manualError = 'Enter the serial port (e.g. /dev/ttyUSB0).';
      return;
    }
    manualBusy = true;
    try {
      if (demoMode) {
        st.confirmed = {
          id: `demo-manual-${kind}`,
          name: `${manualName.trim() || kind} (demo data — not saved)`,
          profile_id: manualProfileId,
          enabled: true,
          allow_writes: false,
          transport: {
            type: 'modbus_rtu',
            port: manualPort.trim(),
            baud_rate: Number(manualBaud) || 9600,
            unit_id: Number(manualUnitId) || 1
          }
        };
        return;
      }
      const cfg = await fetchConfig();
      const id = `${kind}-${Date.now().toString(36)}`;
      const dev: DeviceConfig = {
        id,
        name: manualName.trim() || kind,
        profile_id: manualProfileId,
        enabled: true,
        allow_writes: false,
        transport: {
          type: 'modbus_rtu',
          port: manualPort.trim(),
          baud_rate: Number(manualBaud) || 9600,
          unit_id: Number(manualUnitId) || 1
        }
      };
      await saveConfig({ ...cfg, devices: [...(cfg.devices ?? []), dev] });
      st.confirmed = dev;
    } catch (e: any) {
      manualError = e?.message ?? 'Could not save the device.';
    } finally {
      manualBusy = false;
    }
  }

  // Tailscale step — after PWA install, skippable. Honest copy: one
  // Google tap creates a free Tailscale account in the user's name.
</script>

    
    
    <section class="panel">
      <h2>
        {kind === 'inverter' ? 'Detect inverter' : 'Detect battery packs'}
      </h2>
      <p>
        {#if kind === 'inverter'}
          The Pi probes its serial / network ports and proposes the matching
          inverter (e.g. RUiXU RX-12K). Confirm it — nothing is configured
          until you do.
        {:else}
          Battery packs are found over the BMS (CAN / RS485). The wizard
          lists only what actually answered, so you can confirm the bank.
          Nothing found means nothing is invented — add it by hand or
          finish and add it later.
        {/if}
      </p>
      <div class="actions">
        <button
          class="btn primary"
          onclick={() => void runDetection(kind)}
          disabled={st.phase === 'scanning' || st.confirmBusy}
        >
          {st.phase === 'scanning' ? 'Scanning…' : st.phase === 'idle' ? 'Start detection' : 'Scan again'}
        </button>
        {#if st.phase !== 'idle' && st.phase !== 'scanning'}
          <button class="btn" onclick={() => void openManual(kind)}>None of these — add manually</button>
        {/if}
      </div>
      {#if st.phase === 'scanning'}
        <p class="notice" role="status">Scanning… the Pi is probing its ports. This usually takes a few seconds.</p>
      {:else if st.phase === 'unavailable'}
        <p class="notice" role="status">
          Detection is not available on this daemon yet — {st.error ?? 'the Phase 2 detection engine is not installed.'}
          Add the device by hand below; the scan will work once the engine lands.
        </p>
      {:else if st.phase === 'failed'}
        <p class="error" role="alert">{st.error ?? 'Detection failed.'}</p>
        <p class="fine">Check the wiring and the daemon log, then try again — or add the device by hand below.</p>
      {:else if st.phase === 'done'}
        {#if st.candidates.length === 0}
          <p class="notice" role="status">
            No {kind} found on this scan — nothing answered. Check the wiring and try again, or add it by hand below.
          </p>
        {:else}
          <p class="fine">Found {st.candidates.length} candidate{st.candidates.length === 1 ? '' : 's'} — best match first. Pick the right one:</p>
          <div class="cand-list" role="radiogroup" aria-label="Detected candidates">
            {#each st.candidates as c, i}
              <label class="cand" class:selected={st.selected === i}>
                <input type="radio" name="cand-{kind}" checked={st.selected === i} onchange={() => (st.selected = i)} />
                <span class="cand-main">
                  <span class="cand-title">{c.profile_id}</span>
                  <span class="cand-detail mono">{c.port} · {c.baud} baud · unit {c.unit_id}</span>
                  {#if c.evidence}<span class="cand-evidence">{c.evidence}</span>{/if}
                </span>
                <span class="conf {confidenceBand(c)}">{confidencePct(c)}%</span>
              </label>
            {/each}
          </div>
          {#if st.confirmed}
            <p class="msg" role="status">
              ✓ Added <strong>{confirmedLabel(kind)}</strong>{demoMode ? ' (demo — not saved)' : ''}. It will show up in Devices.
              <a href="/?view=devices">View it in Devices →</a>
            </p>
            {#if st.confirmedVerification}
              <p class="msg" role="status">
                ✓ Register map verified by the live scan (confidence {Math.round(
                  st.confirmedVerification.confidence * 100
                )}%) — this device's map is verified, so setting writes are unblocked once you opt into control.
              </p>
            {/if}
          {:else}
            <div class="actions">
              <button
                class="btn primary"
                onclick={() => void confirmCandidate(kind)}
                disabled={st.selected === null || st.confirmBusy}
              >
                {st.confirmBusy ? 'Adding…' : 'Confirm this device'}
              </button>
            </div>
            {#if st.confirmError}<p class="error" role="alert">{st.confirmError}</p>{/if}
          {/if}
        {/if}
      {/if}
      {#if st.showManual && !st.confirmed}
        {@const manualList = profilesForKind(profiles, kind)}
        <div class="manual-box">
          <h3>Add {kind} by hand</h3>
          <p class="fine">
            Pick the hardware profile and the port yourself — this saves the
            same device entry Settings → Devices uses. Nothing is guessed.
          </p>
          <div class="field">
            <label for="manual-profile-{kind}">Hardware profile</label>
            <select id="manual-profile-{kind}" class="select" bind:value={manualProfileId}>
              {#if manualList.length === 0}
                <option value="">No profiles loaded — check the daemon</option>
              {:else}
                {#each manualList as p}
                  <option value={p.id}>{p.vendor} {p.model} ({p.id})</option>
                {/each}
              {/if}
            </select>
          </div>
          <div class="field">
            <label for="manual-port-{kind}">Serial port</label>
            <input
              id="manual-port-{kind}"
              class="input mono"
              list="manual-ports-{kind}"
              bind:value={manualPort}
              placeholder="/dev/ttyUSB0"
              autocomplete="off"
            />
            <datalist id="manual-ports-{kind}">
              {#each serialPorts as sp}
                <option value={sp.path}>{sp.description}</option>
              {/each}
            </datalist>
            {#if serialPorts.length === 0}<p class="fine">No serial ports reported by the daemon — type the port by hand.</p>{/if}
          </div>
          <div class="manual-row">
            <div class="field">
              <label for="manual-baud-{kind}">Baud</label>
              <input id="manual-baud-{kind}" class="input mono" type="number" bind:value={manualBaud} />
            </div>
            <div class="field">
              <label for="manual-unit-{kind}">Unit ID</label>
              <input id="manual-unit-{kind}" class="input mono" type="number" bind:value={manualUnitId} />
            </div>
            <div class="field">
              <label for="manual-name-{kind}">Name</label>
              <input id="manual-name-{kind}" class="input" bind:value={manualName} />
            </div>
          </div>
          {#if manualError}<p class="error" role="alert">{manualError}</p>{/if}
          <div class="actions">
            <button class="btn primary" onclick={() => void saveManualDevice(kind)} disabled={manualBusy}>
              {manualBusy ? 'Saving…' : 'Save device'}
            </button>
          </div>
        </div>
      {/if}
      <div class="actions">
        <button class="btn" onclick={back}>← Back</button>
        <button class="btn primary" onclick={next}>Continue →</button>
      </div>
    </section>

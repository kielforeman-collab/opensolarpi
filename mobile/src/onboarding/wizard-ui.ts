/**
 * Guided setup wizard — Phase 1 #7 (UI shell, native app).
 *
 * Framework-free DOM renderer on top of `wizard.ts`. It is deliberately
 * NOT Svelte: the Capacitor app bundles the Svelte PWA from `../web`, and
 * this stream owns `mobile/` only, so the wizard ships as a self-contained
 * module the PWA can mount (see `index.ts` / `startOnboarding`) instead of
 * as a Svelte component in `web/`. When the web agent wires it in, the
 * mount point is a plain `<div>` — no web/ changes are needed from this
 * side beyond calling `mountOnboardingWizard(el, opts)`.
 *
 * Flow: scan (camera QR, typed-code fallback, mDNS discovery note) →
 * claim (handshake, biometric-locked credential store) → home Wi-Fi
 * (BLE provisioning when the Pi is on SoftAP) → detect inverter →
 * detect batteries → generator? → confirm → live data (+ tailnet panel).
 *
 * The wizard is navigable end-to-end without a Pi: detection steps show
 * their `not-available` state and let the user continue, and every step
 * has Back / Skip where skipping is safe. Nothing here claims a real
 * device was found until the daemon says so.
 */

import { claimSite, claimSiteByCode, ClaimError } from './claim';
import { parseOnboardingPayload, PayloadParseError, normalizeClaimCode } from './payload';
import { cameraStateCopy, scanQrCode, type QrScannerHandle } from './qr-scan';
import {
  fetchTailnetInfo,
  keyExpiryCopy,
  tailscaleStoreUrl,
  detectPlatform,
  TAILSCALE_ADMIN_MACHINES_URL,
  type TailnetInfo
} from './tailscale';
import {
  WIZARD_STEPS,
  WIZARD_STEP_LABELS,
  initialWizardState,
  nextStep,
  prevStep,
  canGoBack,
  runDetectionStep,
  skipDetectionStep,
  detectionStepDone,
  confirmSummary,
  markConfirmed,
  submitWifiOverBle,
  type WizardState,
  type WizardStep
} from './wizard';

export interface OnboardingWizardOptions {
  /** Called when the wizard reaches Live data. */
  onDone?: (state: WizardState) => void;
  /** Called when pairing completes, before the wizard continues. */
  onPaired?: (state: WizardState) => void;
}

const CSS = `
.osp-wizard { font-family: system-ui, -apple-system, sans-serif; max-width: 560px; margin: 0 auto; padding: 16px; color: #e8e8e8; background: #101418; min-height: 100%; box-sizing: border-box; }
.osp-wizard h1 { font-size: 20px; margin: 4px 0 4px; }
.osp-wizard h2 { font-size: 17px; margin: 12px 0 6px; }
.osp-wizard p { font-size: 14px; line-height: 1.5; color: #c8cdd4; }
.osp-wizard .steps { display: flex; flex-wrap: wrap; gap: 6px; margin: 12px 0; padding: 0; list-style: none; }
.osp-wizard .steps li { font-size: 12px; padding: 4px 8px; border-radius: 999px; border: 1px solid #3a4450; color: #9aa5b1; }
.osp-wizard .steps li.active { border-color: #ff9d00; color: #ffb340; }
.osp-wizard .steps li.done { border-color: #3fae5a; color: #7dd695; }
.osp-wizard video { width: 100%; border-radius: 12px; background: #000; aspect-ratio: 4/3; object-fit: cover; }
.osp-wizard input[type=text], .osp-wizard input[type=password] { width: 100%; box-sizing: border-box; font-size: 16px; padding: 10px 12px; margin: 6px 0; border-radius: 8px; border: 1px solid #3a4450; background: #1a2027; color: #fff; }
.osp-wizard button { font-size: 15px; padding: 10px 16px; margin: 6px 6px 6px 0; border-radius: 8px; border: 1px solid #ff9d00; background: #ff9d00; color: #111; cursor: pointer; }
.osp-wizard button.secondary { background: transparent; color: #ffb340; border-color: #3a4450; }
.osp-wizard button:disabled { opacity: 0.45; cursor: default; }
.osp-wizard .error { color: #ff8a80; font-size: 14px; }
.osp-wizard .ok { color: #7dd695; font-size: 14px; }
.osp-wizard .muted { color: #9aa5b1; font-size: 13px; }
.osp-wizard .card { border: 1px solid #3a4450; border-radius: 12px; padding: 12px; margin: 10px 0; }
.osp-wizard a { color: #ffb340; }
`;

export function mountOnboardingWizard(
  container: HTMLElement,
  opts: OnboardingWizardOptions = {}
): { destroy: () => void } {
  let state: WizardState = initialWizardState();
  let scanner: QrScannerHandle | null = null;
  let error = '';
  let notice = '';
  let busy = false;
  let tailnet: TailnetInfo | null | undefined;
  let destroyed = false;

  const style = document.createElement('style');
  style.textContent = CSS;
  container.appendChild(style);
  const root = document.createElement('div');
  root.className = 'osp-wizard';
  container.appendChild(root);

  const setState = (next: WizardState) => {
    state = next;
    render();
  };

  const setError = (msg: string) => {
    error = msg;
    notice = '';
    render();
  };

  const setNotice = (msg: string) => {
    notice = msg;
    error = '';
    render();
  };

  function el<K extends keyof HTMLElementTagNameMap>(
    tag: K,
    text?: string,
    className?: string
  ): HTMLElementTagNameMap[K] {
    const n = document.createElement(tag);
    if (text !== undefined) n.textContent = text;
    if (className) n.className = className;
    return n;
  }

  function button(label: string, onClick: () => void, secondary = false): HTMLButtonElement {
    const b = el('button', label, secondary ? 'secondary' : undefined);
    b.addEventListener('click', onClick);
    return b;
  }

  function stepList(): HTMLUListElement {
    const ul = el('ul', undefined, 'steps');
    for (const step of WIZARD_STEPS) {
      const idx = WIZARD_STEPS.indexOf(step);
      const li = el(
        'li',
        `${idx + 1}. ${WIZARD_STEP_LABELS[step]}`,
        step === state.step ? 'active' : idx < state.stepIndex ? 'done' : undefined
      );
      ul.appendChild(li);
    }
    return ul;
  }

  function navRow(onNext?: () => void, nextLabel = 'Continue', allowSkip = false): HTMLDivElement {
    const row = el('div');
    if (canGoBack(state)) row.appendChild(button('Back', () => setState(prevStep(state)), true));
    if (allowSkip) {
      row.appendChild(
        button('Skip for now', () => {
          if (state.step === 'wifi') setState(nextStep({ ...state, wifiSkipped: true }));
          else setState(nextStep(skipDetectionStep(state, state.step)));
        }, true)
      );
    }
    if (onNext) {
      const b = button(nextLabel, onNext);
      b.disabled = busy;
      row.appendChild(b);
    }
    return row;
  }

  async function handleScannedText(text: string): Promise<void> {
    let payload;
    try {
      payload = parseOnboardingPayload(text);
    } catch (e) {
      if (e instanceof PayloadParseError) {
        setError(e.code === 'expired' ? e.message : `That code did not scan as an OpenSolarPi code (${e.message}). Try again or type the code instead.`);
      } else {
        setError('That code did not scan as an OpenSolarPi code. Try again or type the code instead.');
      }
      return;
    }
    await runClaim(payload);
  }

  async function runClaim(payload: Parameters<typeof claimSite>[0]): Promise<void> {
    busy = true;
    render();
    try {
      const result = await claimSite(payload);
      setState({
        ...state,
        baseUrl: result.baseUrl,
        siteId: result.siteId,
        siteName: result.siteName,
        step: 'wifi',
        stepIndex: WIZARD_STEPS.indexOf('wifi')
      });
      setNotice(
        `Paired with ${result.siteName ?? result.siteId}. Your owner credential is saved behind your biometric lock (${result.storageTier}).`
      );
      opts.onPaired?.(state);
    } catch (e) {
      if (e instanceof ClaimError && e.code === 'unreachable') {
        setError(`${e.message} If the Pi only showed a name like opensolar.local, the app already tried discovery — move closer to the Pi's Wi-Fi and retry.`);
      } else {
        setError(e instanceof Error ? e.message : 'Claim failed.');
      }
    } finally {
      busy = false;
      render();
    }
  }

  function renderScan(): HTMLElement {
    const wrap = el('div');
    wrap.appendChild(el('h2', 'Scan the QR code'));
    wrap.appendChild(el('p', 'Point your phone at the big QR code on the Pi screen. The code carries the Pi’s address, site and a one-time claim code — nothing to type.'));
    const video = el('video') as HTMLVideoElement;
    video.setAttribute('playsinline', '');
    video.muted = true;
    wrap.appendChild(video);
    const status = el('p', cameraStateCopy('requesting'), 'muted');
    wrap.appendChild(status);

    const start = async () => {
      try {
        scanner?.stop();
        scanner = await scanQrCode(video);
        status.textContent = cameraStateCopy(scanner.state);
        if (scanner.state === 'denied' || scanner.state === 'unavailable') {
          setError(cameraStateCopy(scanner.state));
          return;
        }
        const res = await scanner.result;
        await handleScannedText(res.text);
      } catch (e) {
        setError(e instanceof Error ? e.message : 'Camera scan failed.');
      }
    };
    wrap.appendChild(button('Start camera scan', () => void start()));
    wrap.appendChild(
      button('Stop camera', () => {
        scanner?.stop();
        status.textContent = '';
      }, true)
    );

    wrap.appendChild(el('h2', 'No camera? Type the code'));
    wrap.appendChild(el('p', 'The 8-character code is printed under the QR on the Pi screen, like OSP-ABCD-EFGH.'));
    const codeInput = el('input') as HTMLInputElement;
    codeInput.type = 'text';
    codeInput.placeholder = 'OSP-XXXX-XXXX';
    codeInput.autocapitalize = 'characters';
    codeInput.maxLength = 13;
    const hostInput = el('input') as HTMLInputElement;
    hostInput.type = 'text';
    hostInput.placeholder = 'Pi address — opensolar.local or 192.168.1.42';
    wrap.appendChild(codeInput);
    wrap.appendChild(hostInput);
    wrap.appendChild(
      button('Claim with typed code', () => {
        const code = normalizeClaimCode(codeInput.value);
        if (!code) {
          setError('That code does not look right — it is 8 characters, like OSP-ABCD-EFGH.');
          return;
        }
        if (!hostInput.value.trim()) {
          setError('Enter the Pi address shown under the QR (opensolar.local or its IP).');
          return;
        }
        busy = true;
        render();
        claimSiteByCode({ claimCode: code, hostOrIp: hostInput.value })
          .then((result) => {
            setState({
              ...state,
              baseUrl: result.baseUrl,
              siteId: result.siteId,
              siteName: result.siteName,
              step: 'wifi',
              stepIndex: WIZARD_STEPS.indexOf('wifi')
            });
            setNotice(`Paired with ${result.siteName ?? result.siteId}.`);
            opts.onPaired?.(state);
          })
          .catch((e: unknown) => setError(e instanceof Error ? e.message : 'Claim failed.'))
          .finally(() => {
            busy = false;
            render();
          });
      })
    );
    wrap.appendChild(
      el('p', 'No QR and no code? The app also looks for the Pi on your Wi-Fi by its _opensolar._tcp.local name when the QR only carries a name.', 'muted')
    );
    return wrap;
  }

  function renderClaim(): HTMLElement {
    const wrap = el('div');
    wrap.appendChild(el('h2', 'Claim this Pi'));
    wrap.appendChild(el('p', 'This step runs automatically after a scan. If you are seeing it, the scan step did not finish — go back and scan or type the code.'));
    wrap.appendChild(navRow(() => setState(prevStep(state)), 'Back to scan'));
    return wrap;
  }

  function renderWifi(): HTMLElement {
    const wrap = el('div');
    wrap.appendChild(el('h2', 'Home Wi-Fi'));
    if (!state.piOnSoftAp) {
      wrap.appendChild(el('p', 'Is the Pi on its own setup hotspot, or already on your home Wi-Fi? If it is already on your home network, skip this step.'));
      const toggle = button('Pi is on its setup hotspot — enter Wi-Fi', () => {
        state = { ...state, piOnSoftAp: true };
        render();
      });
      wrap.appendChild(toggle);
      wrap.appendChild(navRow(() => setState(nextStep(state)), 'Pi is already on home Wi-Fi', false));
      return wrap;
    }
    wrap.appendChild(el('p', 'The phone sends your Wi-Fi name and password to the Pi over Bluetooth (BLE GATT provisioning — the same service the Pi advertises for setup). The Pi then joins your home network.'));
    const ssid = el('input') as HTMLInputElement;
    ssid.type = 'text';
    ssid.placeholder = 'Wi-Fi network name';
    const pass = el('input') as HTMLInputElement;
    pass.type = 'password';
    pass.placeholder = 'Wi-Fi password';
    wrap.appendChild(ssid);
    wrap.appendChild(pass);
    wrap.appendChild(
      button('Send Wi-Fi to Pi over Bluetooth', () => {
        busy = true;
        render();
        submitWifiOverBle({ ssid: ssid.value, password: pass.value })
          .then((d) => {
            setState(nextStep({ ...state, wifiDone: true }));
            setNotice(`Wi-Fi sent to ${d.deviceName}. Give the Pi a moment to join, then continue.`);
          })
          .catch((e: unknown) => {
            setError(
              e instanceof Error
                ? `${e.message} (If Bluetooth pairing did not appear, use the Pi’s setup-hotspot web form instead — it is the same step, just over Wi-Fi.)`
                : 'Bluetooth provisioning failed.'
            );
          })
          .finally(() => {
            busy = false;
            render();
          });
      })
    );
    wrap.appendChild(navRow(() => setState(nextStep(state)), 'Continue', true));
    return wrap;
  }

  function renderDetection(step: WizardStep): HTMLElement {
    const kind = step === 'inverter' ? 'inverter' : step === 'batteries' ? 'battery' : 'generator';
    const title =
      step === 'inverter'
        ? 'Find your inverter'
        : step === 'batteries'
          ? 'Find your batteries'
          : 'Generator?';
    const wrap = el('div');
    wrap.appendChild(el('h2', title));
    wrap.appendChild(
      el(
        'p',
        step === 'generator'
          ? 'If a generator is wired to the inverter, the Pi looks for it too. No generator? Skip this step.'
          : 'The Pi probes its ports and profiles to identify what is connected. This is the Phase 2 detection engine — until it lands, this step reports that and lets you continue.'
      )
    );
    const result = state.detection[kind];
    if (result) {
      const card = el('div', undefined, 'card');
      if (result.status === 'not-available') {
        card.appendChild(el('p', result.detail ?? 'Detection is not available in this Pi build yet.'));
        card.appendChild(el('p', 'You can continue — devices can be added manually later. Nothing here is presented as found.', 'muted'));
      } else if (result.status === 'none') {
        card.appendChild(el('p', 'Nothing found on this scan. Check the wiring and try again, or continue and add it manually later.'));
      } else {
        card.appendChild(el('p', `Found: ${result.candidates.map((c) => `${c.label} (${Math.round(c.confidence * 100)}%)`).join(', ')}`, 'ok'));
        card.appendChild(el('p', 'Confirm this is your hardware on the next step.', 'muted'));
      }
      wrap.appendChild(card);
    }
    wrap.appendChild(
      button(result ? 'Run detection again' : 'Run detection', () => {
        busy = true;
        render();
        runDetectionStep(state, step)
          .then(({ state: next, result: r }) => {
            setState(next);
            if (r?.status === 'not-available') setNotice('Detection is not in this Pi build yet (Phase 2) — continuing is fine.');
          })
          .finally(() => {
            busy = false;
            render();
          });
      })
    );
    wrap.appendChild(navRow(() => setState(nextStep(state)), 'Continue', true));
    if (result) {
      const done = el('p', detectionStepDone(state, step) ? 'Step recorded.' : '', 'ok');
      wrap.appendChild(done);
    }
    return wrap;
  }

  function renderConfirm(): HTMLElement {
    const wrap = el('div');
    wrap.appendChild(el('h2', 'Confirm'));
    wrap.appendChild(el('p', `Site: ${state.siteName ?? state.siteId ?? '—'} · Pi: ${state.baseUrl ?? '—'}`));
    for (const item of confirmSummary(state)) {
      const card = el('div', undefined, 'card');
      card.appendChild(el('p', `${item.label}: ${item.summary}`));
      wrap.appendChild(card);
    }
    wrap.appendChild(
      el('p', state.wifiSkipped ? 'Wi-Fi step was skipped (Pi already on home Wi-Fi, or to do later).' : '', 'muted')
    );
    wrap.appendChild(
      button('Confirm and show live data', () => {
        setState(nextStep(markConfirmed(state)));
      })
    );
    wrap.appendChild(navRow(undefined));
    return wrap;
  }

  function renderLive(): HTMLElement {
    const wrap = el('div');
    wrap.appendChild(el('h2', 'Live data'));
    wrap.appendChild(el('p', state.confirmed ? 'Setup confirmed. Live readings appear in the main app — open the dashboard to see them.' : 'Live readings appear in the main app — open the dashboard to see them.'));
    const open = button('Open dashboard', () => {
      if (state.baseUrl) window.open(state.baseUrl, '_blank', 'noopener');
    });
    wrap.appendChild(open);

    // Phase 1b #4 — tailnet panel (loads lazily; shows nothing until the
    // Pi reports it is on a tailnet).
    const panel = el('div', undefined, 'card');
    panel.appendChild(el('h2', 'Remote access (Tailscale)'));
    panel.appendChild(el('p', 'Checking whether the Pi has joined your tailnet…', 'muted'));
    wrap.appendChild(panel);
    if (state.baseUrl) {
      void fetchTailnetInfo(state.baseUrl).then((info) => {
        if (destroyed) return;
        tailnet = info;
        panel.replaceChildren();
        panel.appendChild(el('h2', 'Remote access (Tailscale)'));
        if (!info) {
          panel.appendChild(el('p', 'The Pi is not on a tailnet yet. Join it from Remote settings on the Pi (scan the Tailscale login QR there), then come back — this panel will show the remote dashboard link.'));
          const store = el('a', 'Get the Tailscale app for this phone');
          store.href = tailscaleStoreUrl(detectPlatform());
          store.target = '_blank';
          store.rel = 'noopener';
          panel.appendChild(store);
          return;
        }
        panel.appendChild(el('p', `Pi on tailnet as ${info.dnsName}${info.tailnet ? ` (${info.tailnet})` : ''}${info.tailnetIp ? ` · ${info.tailnetIp}` : ''}.`, 'ok'));
        const link = el('a', info.dashboardUrl);
        link.href = info.dashboardUrl;
        link.target = '_blank';
        link.rel = 'noopener';
        panel.appendChild(el('p', 'Remote dashboard (works away from home, over the tailnet):'));
        panel.appendChild(link);
        const store = el('a', 'Get the Tailscale app for this phone');
        store.href = tailscaleStoreUrl(detectPlatform());
        store.target = '_blank';
        store.rel = 'noopener';
        panel.appendChild(el('p')).appendChild(document.createElement('br'));
        panel.appendChild(store);
        panel.appendChild(el('p', keyExpiryCopy(info.keyExpiry)));
        const admin = el('a', 'Open Tailscale Admin Console → Machines');
        admin.href = info.disableKeyExpiryUrl ?? TAILSCALE_ADMIN_MACHINES_URL;
        admin.target = '_blank';
        admin.rel = 'noopener';
        panel.appendChild(admin);
      });
    }
    wrap.appendChild(button('Finish', () => opts.onDone?.(state), true));
    return wrap;
  }

  function render(): void {
    if (destroyed) return;
    root.replaceChildren();
    root.appendChild(el('h1', 'Set up your OpenSolarPi'));
    root.appendChild(stepList());
    if (error) root.appendChild(el('p', error, 'error'));
    if (notice) root.appendChild(el('p', notice, 'ok'));
    switch (state.step) {
      case 'scan':
        root.appendChild(renderScan());
        break;
      case 'claim':
        root.appendChild(renderClaim());
        break;
      case 'wifi':
        root.appendChild(renderWifi());
        break;
      case 'inverter':
      case 'batteries':
      case 'generator':
        root.appendChild(renderDetection(state.step));
        break;
      case 'confirm':
        root.appendChild(renderConfirm());
        break;
      case 'live':
        root.appendChild(renderLive());
        break;
    }
  }

  render();

  return {
    destroy() {
      destroyed = true;
      scanner?.stop();
      style.remove();
      root.remove();
    }
  };
}

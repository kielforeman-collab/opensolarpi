import { describe, it, expect } from 'vitest';
import {
  initialWizardState,
  nextStep,
  prevStep,
  goToStep,
  canGoBack,
  canGoNext,
  skipDetectionStep,
  detectionStepDone,
  confirmSummary,
  markConfirmed,
  WIZARD_STEPS
} from '../wizard';
import {
  tailnetInfoFromStatus,
  tailnetDashboardUrl,
  keyExpiryFromStatus,
  keyExpiryCopy,
  tailscaleStoreUrl
} from '../tailscale';
import { cameraStateCopy } from '../qr-scan';

describe('wizard state machine', () => {
  it('walks all 8 steps in order, end to end', () => {
    let s = initialWizardState();
    expect(s.step).toBe('scan');
    expect(WIZARD_STEPS).toEqual([
      'scan',
      'claim',
      'wifi',
      'inverter',
      'batteries',
      'generator',
      'confirm',
      'live'
    ]);
    const visited: string[] = [s.step];
    while (canGoNext(s)) {
      s = nextStep(s);
      visited.push(s.step);
    }
    expect(visited).toEqual([...WIZARD_STEPS]);
    expect(s.step).toBe('live');
    expect(canGoNext(s)).toBe(false);
  });

  it('goes back and jumps to a named step', () => {
    let s = initialWizardState();
    expect(canGoBack(s)).toBe(false);
    s = nextStep(nextStep(s));
    expect(s.step).toBe('wifi');
    s = prevStep(s);
    expect(s.step).toBe('claim');
    s = goToStep(s, 'confirm');
    expect(s.step).toBe('confirm');
    expect(s.stepIndex).toBe(6);
  });

  it('skipping a detection step records it, and the confirm summary says so', () => {
    let s = goToStep(initialWizardState(), 'inverter');
    s = skipDetectionStep(s, 'inverter');
    expect(s.detectionSkipped).toContain('inverter');
    expect(detectionStepDone(s, 'inverter')).toBe(false);
    const summary = confirmSummary(s);
    expect(summary.find((x) => x.kind === 'inverter')?.summary).toBe('Not checked yet');
  });

  it('a not-available detection result counts as done-for-now (wizard stays navigable)', () => {
    const s = {
      ...goToStep(initialWizardState(), 'inverter'),
      detection: {
        inverter: {
          kind: 'inverter' as const,
          status: 'not-available' as const,
          candidates: [],
          detail: 'Phase 2 not in this build'
        }
      }
    };
    expect(detectionStepDone(s, 'inverter')).toBe(true);
    expect(confirmSummary(s).find((x) => x.kind === 'inverter')?.summary).toMatch(
      /not available/i
    );
  });

  it('markConfirmed sticks', () => {
    const s = markConfirmed(goToStep(initialWizardState(), 'confirm'));
    expect(s.confirmed).toBe(true);
  });
});

describe('tailscale tailnet view', () => {
  it('builds the V1 dashboard URL from a MagicDNS name', () => {
    expect(tailnetDashboardUrl('opensolarpi.tail123.ts.net')).toBe(
      'http://opensolarpi.tail123.ts.net:18081'
    );
    expect(tailnetDashboardUrl('opensolarpi.tail123.ts.net.')).toBe(
      'http://opensolarpi.tail123.ts.net:18081'
    );
  });

  it('returns null when the Pi is not on a tailnet', () => {
    expect(
      tailnetInfoFromStatus({ installed: false, running: false, ip_addresses: [] })
    ).toBeNull();
    expect(
      tailnetInfoFromStatus({ installed: true, running: false, ip_addresses: [] })
    ).toBeNull();
    expect(
      tailnetInfoFromStatus({ installed: true, running: true, ip_addresses: ['100.64.0.1'] })
    ).toBeNull(); // no MagicDNS name
  });

  it('builds tailnet info from a running Pi', () => {
    const info = tailnetInfoFromStatus({
      installed: true,
      running: true,
      ip_addresses: ['100.64.0.1'],
      dns_name: 'opensolarpi.tail123.ts.net.'
    });
    expect(info?.dashboardUrl).toBe('http://opensolarpi.tail123.ts.net:18081');
    expect(info?.tailnetIp).toBe('100.64.0.1');
    expect(info?.keyExpiry.state).toBe('unknown'); // daemon sends no expiry yet
  });

  it('key expiry: countdown from the daemon fields / unknown when absent', () => {
    // Daemon shape (providers.rs): key_expiry is RFC 3339, key_expires_in_days is whole days.
    const exp = keyExpiryFromStatus(
      { installed: true, running: true, ip_addresses: [], key_expiry: '2027-02-01T00:00:00Z', key_expires_in_days: 57 },
      Date.parse('2025-12-06T00:00:00Z')
    );
    expect(exp.state).toBe('expires');
    if (exp.state === 'expires') expect(exp.daysLeft).toBe(57);
    const fromString = keyExpiryFromStatus(
      { installed: true, running: true, ip_addresses: [], key_expiry: '2026-01-05T00:00:00Z' },
      Date.parse('2025-12-06T00:00:00Z')
    );
    expect(fromString.state).toBe('expires');
    if (fromString.state === 'expires') expect(fromString.daysLeft).toBe(30);
    // Absence is unknown, never guessed as disabled (daemon omits the field
    // both when expiry is disabled and on older builds).
    expect(keyExpiryFromStatus({ installed: true, running: true, ip_addresses: [] }).state).toBe('unknown');
    expect(keyExpiryCopy({ state: 'unknown' })).toMatch(/did not report an expiry/);
    expect(keyExpiryCopy({ state: 'disabled' })).toMatch(/disabled/);
  });

  it('store links point at the Tailscale app', () => {
    expect(tailscaleStoreUrl('ios')).toContain('apps.apple.com');
    expect(tailscaleStoreUrl('android')).toContain('com.tailscale.ipn');
  });
});

describe('camera-denied copy', () => {
  it('tells the user the typed-code fallback', () => {
    expect(cameraStateCopy('denied')).toMatch(/[Tt]ype the 8-character code/);
    expect(cameraStateCopy('unavailable')).toMatch(/[Tt]ype the 8-character code/);
  });
});

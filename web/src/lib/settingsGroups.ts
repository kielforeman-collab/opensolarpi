/**
 * Settings information architecture: 8 groups in setup order,
 * off-grid first (Dec 8 direction; research report 2026-12-07).
 *
 * The former 15 sections live on as stacked sub-panels inside their
 * group — nothing was dropped except US 1:1 net metering (grid-tied
 * time-of-use sits in a Grid-Tied submenu under Power, out of the
 * off-grid flow). Legacy section ids still resolve, so old deep
 * links (`#settings/battery`) land in the right group.
 */

export type SettingsGroupId =
  | 'system'
  | 'devices'
  | 'power'
  | 'safety'
  | 'alerts'
  | 'connections'
  | 'display'
  | 'security';

export interface SettingsGroup {
  id: SettingsGroupId;
  label: string;
  /** What lives in the group, shown under the label in the nav. */
  contents: string;
  /** Former section ids folded into this group. */
  legacySections: string[];
}

export const SETTINGS_GROUPS: SettingsGroup[] = [
  {
    id: 'system',
    label: 'System',
    contents: 'Site & polling · Updates & backup',
    legacySections: ['site', 'ota']
  },
  {
    id: 'devices',
    label: 'Devices',
    contents: 'Inverters, batteries, meters · Profiles · Homestead sensors',
    legacySections: ['devices', 'profiles', 'homestead']
  },
  {
    id: 'power',
    label: 'Power',
    contents: 'Battery · Generator · Load shedding · Grid-tied',
    legacySections: ['battery', 'generator', 'loads']
  },
  {
    id: 'safety',
    label: 'Safety',
    contents: 'Write safety · Hardware guard',
    legacySections: ['safety']
  },
  {
    id: 'alerts',
    label: 'Alerts',
    contents: 'Channels & thresholds',
    legacySections: ['alerts']
  },
  {
    id: 'connections',
    label: 'Connections',
    contents: 'MQTT & Home Assistant · Plugins · Remote access',
    legacySections: ['mqtt', 'plugins']
  },
  {
    id: 'display',
    label: 'Display & Voice',
    contents: 'Theme (Light / Dark) · Voice',
    legacySections: ['appearance', 'voice']
  },
  {
    id: 'security',
    label: 'Security',
    contents: 'Paired devices · Google sign-in · Password · Two-factor',
    legacySections: ['security']
  }
];

const LEGACY_SECTION_TO_GROUP: Record<string, SettingsGroupId> = Object.fromEntries(
  SETTINGS_GROUPS.flatMap((g) => g.legacySections.map((s) => [s, g.id]))
) as Record<string, SettingsGroupId>;

/**
 * Resolve a deep-link fragment to a settings group. Accepts group ids
 * (`power`), legacy section ids (`battery`, `ota`, …), and either
 * with a `#settings/` (or `#/settings/`) prefix. Unknown input falls
 * back to the first group so a stale link never dead-ends.
 */
export function resolveSettingsGroup(input: string | null | undefined): SettingsGroupId {
  if (!input) return SETTINGS_GROUPS[0].id;
  const slug = input
    .replace(/^#?\/?settings\//, '')
    .replace(/^#/, '')
    .trim()
    .toLowerCase();
  if (SETTINGS_GROUPS.some((g) => g.id === slug)) return slug as SettingsGroupId;
  return LEGACY_SECTION_TO_GROUP[slug] ?? SETTINGS_GROUPS[0].id;
}

/** Filter index: every labelled field + panel title, mapped to its
 * group. A test asserts each label still exists in Settings.svelte,
 * so renaming a field without updating this index fails CI. */
export interface SettingsFieldRef { label: string; group: SettingsGroupId; fieldId: string }
export const SETTINGS_FIELD_INDEX: SettingsFieldRef[] = [
  { label: "Site Name", group: 'system', fieldId: 'set-site-name' },
  { label: "Site ID (read-only)", group: 'system', fieldId: 'set-site-id' },
  { label: "Timezone Offset (hours from UTC)", group: 'system', fieldId: 'set-tz' },
  { label: "Poll Interval (ms, server clamps 500\u201330,000)", group: 'system', fieldId: 'set-poll' },
  { label: "Storage Flush Interval (s, server clamps 5\u2013300)", group: 'system', fieldId: 'set-flush' },
  { label: "Device ID (slug, no spaces)", group: 'devices', fieldId: 'dev-id' },
  { label: "Display Name", group: 'devices', fieldId: 'dev-name' },
  { label: "Hardware Profile", group: 'devices', fieldId: 'dev-profile' },
  { label: "Transport", group: 'devices', fieldId: 'dev-transport' },
  { label: "Host", group: 'devices', fieldId: 'dev-host' },
  { label: "TCP Port", group: 'devices', fieldId: 'dev-port' },
  { label: "Unit ID", group: 'devices', fieldId: 'dev-unit' },
  { label: "Serial Port", group: 'devices', fieldId: 'dev-sport' },
  { label: "Baud Rate", group: 'devices', fieldId: 'dev-baud' },
  { label: "Unit ID", group: 'devices', fieldId: 'dev-sunit' },
  { label: "Cistern Level Endpoint (optional)", group: 'devices', fieldId: 'hs-cistern-ep' },
  { label: "Cistern Capacity (gal)", group: 'devices', fieldId: 'hs-cistern-cap' },
  { label: "Stop Well Pump Above (%)", group: 'devices', fieldId: 'hs-cistern-stop' },
  { label: "Cistern Low Alert Below (%)", group: 'devices', fieldId: 'hs-cistern-low' },
  { label: "Fuel Tank Endpoint (optional)", group: 'devices', fieldId: 'hs-fuel-ep' },
  { label: "Fuel Tank Type", group: 'devices', fieldId: 'hs-fuel-type' },
  { label: "Fuel Tank Capacity (units)", group: 'devices', fieldId: 'hs-fuel-cap' },
  { label: "Fuel Low Alert Below (%)", group: 'devices', fieldId: 'hs-fuel-low' },
  { label: "Battery Room 1-Wire Path (optional)", group: 'devices', fieldId: 'hs-w1' },
  { label: "Barometer Endpoint (optional)", group: 'devices', fieldId: 'hs-baro' },
  { label: "Daily write cap per device (server clamps 1\u2013500)", group: 'safety', fieldId: 'set-writecap' },
  { label: "Watchdog Timeout (s)", group: 'safety', fieldId: 'hg-wd' },
  { label: "Critical Shutdown Voltage (V)", group: 'safety', fieldId: 'hg-lvd' },
  { label: "Shutdown Dwell (s)", group: 'safety', fieldId: 'hg-dwell' },
  { label: "Bank Capacity (kWh)", group: 'power', fieldId: 'bat-kwh' },
  { label: "Autonomy Reserve SOC (%)", group: 'power', fieldId: 'bat-reserve' },
  { label: "CAN Interface", group: 'power', fieldId: 'can-iface' },
  { label: "CAN Protocol", group: 'power', fieldId: 'can-proto' },
  { label: "Target Charge Voltage (V)", group: 'power', fieldId: 'can-cv' },
  { label: "Max Charge Current (A)", group: 'power', fieldId: 'can-ccl' },
  { label: "Max Discharge Current (A)", group: 'power', fieldId: 'can-dcl' },
  { label: "Cell Taper Start (mV)", group: 'power', fieldId: 'can-taper2' },
  { label: "Cell Hard Cutoff (mV) \u2014 CCL drops to 0 A", group: 'power', fieldId: 'can-cutoff' },
  { label: "Cold Charge Cutoff (\u00b0C)", group: 'power', fieldId: 'can-cold2' },
  { label: "Heater Pad On Below (\u00b0C)", group: 'power', fieldId: 'can-heaton' },
  { label: "Heater Pad Off Above (\u00b0C)", group: 'power', fieldId: 'can-heatoff' },
  { label: "Heater Relay Endpoint (optional)", group: 'power', fieldId: 'can-heater-ep' },
  { label: "VE.Direct Port", group: 'power', fieldId: 'shunt-port' },
  { label: "External MPPT VE.Direct Port (optional)", group: 'power', fieldId: 'shunt-mppt' },
  { label: "Parallel Divergence Alert (%)", group: 'power', fieldId: 'shunt-div' },
  { label: "Relay Mode", group: 'power', fieldId: 'ags-relay-mode' },
  { label: "Relay Target (device id, GPIO pin, or Shelly URL)", group: 'power', fieldId: 'ags-target' },
  { label: "Start SOC (%)", group: 'power', fieldId: 'ags-start' },
  { label: "Bulk-Only Stop SOC (%)", group: 'power', fieldId: 'ags-stop' },
  { label: "Emergency SOC (%) \u2014 overrides quiet hours", group: 'power', fieldId: 'ags-emerg' },
  { label: "Start Voltage (V)", group: 'power', fieldId: 'ags-startv' },
  { label: "Overload Assist Threshold (W)", group: 'power', fieldId: 'ags-overw' },
  { label: "Overload Dwell (s)", group: 'power', fieldId: 'ags-overd' },
  { label: "Quiet Hours Start (0\u201323)", group: 'power', fieldId: 'ags-qs' },
  { label: "Quiet Hours End (0\u201323)", group: 'power', fieldId: 'ags-qe' },
  { label: "Warmup (s)", group: 'power', fieldId: 'ags-warm' },
  { label: "Cooldown (s)", group: 'power', fieldId: 'ags-cool' },
  { label: "Exercise Interval (days)", group: 'power', fieldId: 'ags-exd' },
  { label: "Exercise Duration (min)", group: 'power', fieldId: 'ags-exm' },
  { label: "Generator Rated Power (kW)", group: 'power', fieldId: 'ags-kw' },
  { label: "Fuel Burn at Full Load (per hour)", group: 'power', fieldId: 'ags-fuelrate' },
  { label: "Fuel Price (per unit)", group: 'power', fieldId: 'ags-fuelprice' },
  { label: "Fuel Unit", group: 'power', fieldId: 'ags-fuelunit' },
  { label: "Oil Change Interval (hours)", group: 'power', fieldId: 'ags-oil' },
  { label: "Max Continuous Run (min) \u2014 hard safety cap", group: 'power', fieldId: 'ags-maxrun' },
  { label: "Min Fuel Cutoff (%) \u2014 blocks start below this", group: 'power', fieldId: 'ags-minfuel' },
  { label: "Max Temp Cutoff (\u00b0C) \u2014 forces cooldown above this", group: 'power', fieldId: 'ags-maxtemp' },
  { label: "Split-Phase Max Imbalance (W)", group: 'power', fieldId: 'ls-imb' },
  { label: "Leg Overload Warning (W)", group: 'power', fieldId: 'ls-leg' },
  { label: "Name", group: 'power', fieldId: 'lt-name' },
  { label: "Priority (1 sheds first)", group: 'power', fieldId: 'lt-pri' },
  { label: "Shed Below SOC (%)", group: 'power', fieldId: 'lt-shed' },
  { label: "Restore Above SOC (%)", group: 'power', fieldId: 'lt-restore' },
  { label: "Enable Above SOC (%)", group: 'power', fieldId: 'lt-enable' },
  { label: "Disable Below SOC (%)", group: 'power', fieldId: 'lt-disable' },
  { label: "Min Surplus (W)", group: 'power', fieldId: 'lt-surplus' },
  { label: "Min Dwell (s)", group: 'power', fieldId: 'lt-dwell' },
  { label: "Relay Kind", group: 'power', fieldId: 'lt-kind' },
  { label: "Relay Endpoint", group: 'power', fieldId: 'lt-ep' },
  { label: "Estimated Watts", group: 'power', fieldId: 'lt-w' },
  { label: "Name", group: 'alerts', fieldId: 'ch-name' },
  { label: "Channel Type", group: 'alerts', fieldId: 'ch-kind' },
  { label: "Endpoint URL", group: 'alerts', fieldId: 'ch-ep' },
  { label: "Token / Chat ID \u2014 {editingChannel.token_or_secret ? 'stored on the Pi' : 'none stored'}", group: 'alerts', fieldId: 'ch-tok' },
  { label: "Meshtastic Endpoint", group: 'alerts', fieldId: 'la-mesh-ep' },
  { label: "Meshtastic Channel", group: 'alerts', fieldId: 'la-mesh-ch' },
  { label: "SMS Modem Port", group: 'alerts', fieldId: 'la-sms-port' },
  { label: "SMS Recipient (E.164)", group: 'alerts', fieldId: 'la-sms-to' },
  { label: "Cabin Beacon GPIO Pin", group: 'alerts', fieldId: 'la-beacon-pin' },
  { label: "Broker Host", group: 'connections', fieldId: 'mq-host' },
  { label: "Broker Port", group: 'connections', fieldId: 'mq-port' },
  { label: "Username (optional)", group: 'connections', fieldId: 'mq-user' },
  { label: "Password \u2014 {draft.mqtt.password ? 'stored on the Pi' : 'none stored'}", group: 'connections', fieldId: 'mq-pass' },
  { label: "Topic Prefix", group: 'connections', fieldId: 'mq-prefix' },
  { label: "OTA Channel", group: 'system', fieldId: 'ota-channel' },
  { label: "OTA Manifest URL", group: 'system', fieldId: 'ota-manifest' },
  { label: "OTA Watchdog (s, server clamps 15\u2013600)", group: 'system', fieldId: 'ota-wd' },
  { label: "HDMI Mode (stored; apply live from Ecosystem & Pi)", group: 'system', fieldId: 'ota-hdmi' },
  { label: "SoftAP SSID Prefix", group: 'system', fieldId: 'ota-softap' },
  { label: "New Public Key (5,184 hex chars \u2014 ML-DSA-87)", group: 'system', fieldId: 'ota-newkey' },
  { label: "Admin Password", group: 'system', fieldId: 'ota-confirm-pw' },
  { label: "2FA Code", group: 'system', fieldId: 'ota-confirm-totp' },
  { label: "Backup Target Dir (blank = data dir)", group: 'system', fieldId: 'bk-dir' },
  { label: "Keep Last (backups)", group: 'system', fieldId: 'bk-keep' },
  { label: "Interval (hours)", group: 'system', fieldId: 'bk-int' },
  { label: "Google client ID", group: 'security', fieldId: 'google-client-id' },
  { label: "Google client secret", group: 'security', fieldId: 'google-client-secret' },
  { label: "Admin password (min 8 chars)", group: 'security', fieldId: 'fallback-pw' },
  { label: "Confirm password", group: 'security', fieldId: 'fallback-pw2' },
  { label: "Admin password (to turn 2FA off)", group: 'security', fieldId: 'totp-disable-pw' },
  { label: "Admin password (for recovery-code actions)", group: 'security', fieldId: 'recovery-pw' },
  { label: "Current admin password", group: 'security', fieldId: 'os-current-pw' },
  { label: "New OS password (min 8 chars)", group: 'security', fieldId: 'os-new-pw' },
  { label: "Confirm new OS password", group: 'security', fieldId: 'os-new-pw2' },
  { label: "Current admin password", group: 'security', fieldId: 'hotspot-current-pw' },
  { label: "New hotspot password (8\u201363 chars)", group: 'security', fieldId: 'hotspot-new-pw' },
  { label: "Confirm new hotspot password", group: 'security', fieldId: 'hotspot-new-pw2' },
  { label: "Site & Polling", group: 'system', fieldId: '' },
  { label: "Updates & Backup", group: 'system', fieldId: '' },
  { label: "Offline Backup Schedule", group: 'system', fieldId: '' },
  { label: "Devices", group: 'devices', fieldId: '' },
  { label: "Homestead Sensors", group: 'devices', fieldId: '' },
  { label: "Hardware Profiles", group: 'devices', fieldId: '' },
  { label: "Battery", group: 'power', fieldId: '' },
  { label: "Generator", group: 'power', fieldId: '' },
  { label: "Load Shedding & Dump Loads", group: 'power', fieldId: '' },
  { label: "Grid-Tied", group: 'power', fieldId: '' },
  { label: "Safety & Writes", group: 'safety', fieldId: '' },
  { label: "Hardware Guard", group: 'safety', fieldId: '' },
  { label: "Alert Channels", group: 'alerts', fieldId: '' },
  { label: "MQTT & Home Assistant", group: 'connections', fieldId: '' },
  { label: "Ecosystem Plugins", group: 'connections', fieldId: '' },
  { label: "Remote Access", group: 'connections', fieldId: '' },
  { label: "Appearance", group: 'display', fieldId: '' },
  { label: "Voice", group: 'display', fieldId: '' },
  { label: "Paired Devices", group: 'security', fieldId: '' },
  { label: "Google Sign-In", group: 'security', fieldId: '' },
  { label: "Security & Two-Factor Sign-In", group: 'security', fieldId: '' },
  { label: "Device Passwords", group: 'security', fieldId: '' },
];

/**
 * Once-per-group first-open claims for the lazy Settings groups.
 *
 * The claim must happen when the lazy group component actually
 * mounts (inside its initial-fetch effect), NOT when the group is
 * selected: selection runs before the `{#await}` chunk resolves, so
 * marking the group "loaded" on selection made every group's
 * first-open fetch see `firstOpen === false` and never run.
 * `claim(id)` returns true exactly once per group — for the first
 * mount — and false for every later mount.
 */
export interface FirstOpenTracker {
  claim(id: SettingsGroupId): boolean;
  hasOpened(id: SettingsGroupId): boolean;
}

export function createFirstOpenTracker(): FirstOpenTracker {
  const opened = new Set<SettingsGroupId>();
  return {
    claim(id) {
      if (opened.has(id)) return false;
      opened.add(id);
      return true;
    },
    hasOpened(id) {
      return opened.has(id);
    }
  };
}

/** Case-insensitive substring filter over field/panel labels. */
export function filterSettingsFields(query: string): SettingsFieldRef[] {
  const q = query.trim().toLowerCase();
  if (!q) return [];
  return SETTINGS_FIELD_INDEX.filter((f) => f.label.toLowerCase().includes(q)).slice(0, 12);
}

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
    contents: 'Paired devices · Password · Two-factor',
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

// Homestead sensor source honesty (Phase 4 #28) — mirrors
// `sensor_source_kind` / `sensor_source_badge` in
// edge/crates/opensolar-offgrid/src/homestead.rs. Keep the two in sync:
// only `live:*` and `manual-override` may ever be shown as a live
// reading; simulated / offline-estimate values get a SIMULATED badge
// and read-error values get NO SENSOR, so a placeholder is never
// presented as a live measurement.

export type SensorSourceKind = 'live' | 'manual' | 'simulated' | 'unavailable';

export function sensorSourceKind(source: string | null | undefined): SensorSourceKind {
  const s = source ?? '';
  if (s.startsWith('live:')) return 'live';
  if (s === 'manual-override') return 'manual';
  if (s.startsWith('simulated-') || s === 'offline-estimate') return 'simulated';
  return 'unavailable';
}

export function sensorSourceBadge(source: string | null | undefined): string {
  switch (sensorSourceKind(source)) {
    case 'live':
      return 'LIVE';
    case 'manual':
      return 'MANUAL';
    case 'simulated':
      return 'SIMULATED';
    case 'unavailable':
      return 'NO SENSOR';
  }
}

/** True when the value is a simulated/offline placeholder, not a live reading. */
export function isSimulatedSensorSource(source: string | null | undefined): boolean {
  return sensorSourceKind(source) === 'simulated';
}

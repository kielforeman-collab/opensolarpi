// Pure derived-data helpers for the App shell (Phase 2.2 split).
// App.svelte wraps each in $derived(...); logic moved verbatim.
import { fmtDuration } from './api';
import type {
  ActiveConnectionInfo,
  AlertEventRecord,
  AppConfig,
  HistoryPoint,
  OffGridDashboardResponse,
  SiteSnapshot,
  TotalsResponse
} from './types';

export function primaryInverter(snap: SiteSnapshot | null) {
  return snap ? (snap.inverters.find((i) => i.model.includes('RX-12K')) ?? snap.inverters[0]) : null;
}
export function packCount(snap: SiteSnapshot | null): number {
  return snap?.battery_bank.packs.length ?? 0;
}
export function bankCapacityKwh(snap: SiteSnapshot | null, config: AppConfig | null): number {
  return snap?.battery_bank.full_capacity_kwh ?? config?.offgrid.battery_bank_capacity_kwh ?? 51.2;
}
export function siteName(
  snap: SiteSnapshot | null,
  config: AppConfig | null,
  activeConn: ActiveConnectionInfo
): string {
  return snap?.site_name ?? config?.site_name ?? activeConn.siteName;
}
export function hardwareLine(
  snap: SiteSnapshot | null,
  primaryInv: ReturnType<typeof primaryInverter>,
  packs: number,
  capacityKwh: number
): string {
  return snap
    ? `${primaryInv?.model ?? 'RX-12K'} · ${packs} × RX-LFP48100 · ${capacityKwh.toFixed(1)} kWh — polling every 2 s over Modbus TCP & CAN`
    : 'RUiXU RX-12K · 10 × RX-LFP48100 · 51.2 kWh';
}
export function lanHost(activeConn: ActiveConnectionInfo): string {
  return activeConn.baseUrl
    ? activeConn.baseUrl.replace(/^https?:\/\//, '')
    : typeof window !== 'undefined'
      ? window.location.host
      : '';
}
export function updatedSecs(snap: SiteSnapshot | null, now: number): number {
  return snap ? Math.max(0, Math.round((now - new Date(snap.timestamp).getTime()) / 1000)) : 0;
}
export function clockTime(now: number): string {
  return new Date(now).toLocaleTimeString('en-US', { hour: '2-digit', minute: '2-digit', hour12: false });
}
export function clockDate(now: number): string {
  return new Date(now).toLocaleDateString('en-US', { weekday: 'short', month: 'short', day: 'numeric' });
}
export function arrayKwp(config: AppConfig | null): number | null {
  return config ? config.forecast.arrays.reduce((s, a) => s + a.kwp, 0) : null;
}
export function unresolvedEvents(alertEvents: AlertEventRecord[] | null): AlertEventRecord[] {
  return (alertEvents ?? []).filter((e) => !e.resolved);
}
export function visibleAlertEvents(
  alertEvents: AlertEventRecord[] | null,
  unresolved: AlertEventRecord[],
  alertFilter: 'all' | 'unresolved'
): AlertEventRecord[] {
  return alertFilter === 'unresolved' ? unresolved : (alertEvents ?? []);
}
export interface StripAlert { id: string; title: string; message: string }
export function derivedAlert(
  snap: SiteSnapshot | null,
  unresolved: AlertEventRecord[],
  primaryInv: ReturnType<typeof primaryInverter>
): StripAlert | null {
  if (!snap || unresolved.length > 0) return null;
  const inv = primaryInv;
  if (snap.totals.battery_soc_pct < 20)
    return {
      id: 'derived-battlow',
      title: `Battery low — ${snap.totals.battery_soc_pct.toFixed(0)}% remaining.`,
      message: 'Load shedding is armed below the configured SoC thresholds.'
    };
  if (inv && inv.grid_present === false)
    return { id: 'derived-gridout', title: 'Grid outage — running off-grid.', message: 'The inverter reports no grid present.' };
  if (inv && inv.fault_codes.length > 0)
    return { id: 'derived-fault', title: `Inverter fault: ${inv.fault_codes.join(', ')}.`, message: inv.last_error ?? '' };
  return null;
}
export function topAlert(unresolved: AlertEventRecord[], derived: StripAlert | null): StripAlert | null {
  return unresolved.length > 0
    ? { id: String(unresolved[0].id), title: unresolved[0].title, message: unresolved[0].message }
    : derived;
}
export function todayStr(now: number): string {
  const n = new Date(now);
  return `${n.getFullYear()}-${String(n.getMonth() + 1).padStart(2, '0')}-${String(n.getDate()).padStart(2, '0')}`;
}
export function todayRow(totals: TotalsResponse | null, today: string) {
  return totals?.days.find((d) => d.date === today) ?? null;
}
export function yesterdayRow(totals: TotalsResponse | null, today: string) {
  if (!totals) return null;
  const idx = totals.days.findIndex((d) => d.date === today);
  if (idx > 0) return totals.days[idx - 1];
  return totals.days.length > 0 ? totals.days[totals.days.length - 1] : null;
}
export function solarDeltaPct(
  today: ReturnType<typeof todayRow>,
  yesterday: ReturnType<typeof yesterdayRow>
): string | null {
  if (!today || !yesterday || yesterday.pv_kwh <= 0.01) return null;
  return (((today.pv_kwh - yesterday.pv_kwh) / yesterday.pv_kwh) * 100).toFixed(0);
}
export function peakSolar(historyPoints: HistoryPoint[]) {
  if (historyPoints.length === 0) return null;
  let best = historyPoints[0];
  for (const p of historyPoints) if (p.pv_w > best.pv_w) best = p;
  if (best.pv_w <= 20) return null;
  return {
    kw: (best.pv_w / 1000).toFixed(2),
    at: new Date(best.ts * 1000).toLocaleTimeString('en-US', { hour: '2-digit', minute: '2-digit', hour12: false })
  };
}
export function selfSufficiencyToday(snap: SiteSnapshot | null): number | null {
  if (!snap || snap.totals.load_energy_today_kwh <= 0.01) return null;
  return Math.min(
    100,
    Math.max(0, (1 - snap.totals.grid_import_today_kwh / snap.totals.load_energy_today_kwh) * 100)
  );
}
export function battState(snap: SiteSnapshot | null): string {
  return snap
    ? snap.totals.battery_power_w > 20
      ? 'CHARGING'
      : snap.totals.battery_power_w < -20
        ? 'DISCHARGING'
        : 'IDLE'
    : '—';
}
export function battFoot(snap: SiteSnapshot | null): string {
  if (!snap) return '';
  const w = snap.totals.battery_power_w;
  if (w > 20) {
    const toFullKwh = Math.max(0, snap.battery_bank.full_capacity_kwh - snap.battery_bank.remaining_kwh);
    const mins = Math.round((toFullKwh / (w / 1000)) * 60);
    return `Full in ~${fmtDuration(mins)} at current charge rate`;
  }
  return `Est runtime ${fmtDuration(snap.battery_bank.estimated_runtime_min)}`;
}
export function genState(offgrid: OffGridDashboardResponse | null) {
  return offgrid?.ags.state ?? null;
}
export function fuelPct(offgrid: OffGridDashboardResponse | null) {
  return offgrid?.homestead.fuel_tank_pct ?? null;
}
// Status strip (mockup layout): one status word + worst alarm only,
// always visible — the mockup's strip. GEN RUNNING wins over charging.
export function stripState(snap: SiteSnapshot | null, genRunning: boolean) {
  if (!snap) return { word: '—', sub: '' };
  if (genRunning) return { word: 'GEN RUNNING', sub: 'Generator' };
  if (snap.totals.battery_power_w > 20) return { word: 'CHARGING', sub: 'Solar / Battery' };
  if (snap.totals.battery_power_w < -20) return { word: 'DISCHARGING', sub: 'Battery / Home' };
  return { word: 'IDLE', sub: 'Solar / Battery' };
}
// TODAY scoreboard (mockup layout): energy (kWh) only — live kW lives
// on the flow nodes above. Stored is the day's net into the bank.
export function storedTodayKwh(snap: SiteSnapshot | null): number {
  if (!snap) return 0;
  return (
    snap.totals.pv_energy_today_kwh +
    snap.totals.generator_energy_today_kwh -
    snap.totals.load_energy_today_kwh
  );
}
export const RING_CIRCUMFERENCE = 339.292;
export function ringOffset(snap: SiteSnapshot | null): number {
  return snap ? RING_CIRCUMFERENCE * (1 - snap.totals.battery_soc_pct / 100) : RING_CIRCUMFERENCE;
}
export function fmtUptime(seconds: number): string {
  const d = Math.floor(seconds / 86400);
  if (d >= 1) return `${d} d`;
  const h = Math.floor(seconds / 3600);
  if (h >= 1) return `${h} h`;
  return `${Math.max(1, Math.floor(seconds / 60))} m`;
}
export function fmtEventTime(ts: string): string {
  const d = new Date(ts);
  return Number.isNaN(d.getTime())
    ? ts
    : d.toLocaleTimeString('en-US', { hour: '2-digit', minute: '2-digit', hour12: false });
}

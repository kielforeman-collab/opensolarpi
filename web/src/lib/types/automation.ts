// Domain types split from types.ts (Phase 2.2); re-exported by ../types.
export type CompareOp = 'lt' | 'lte' | 'gt' | 'gte' | 'eq' | 'neq';

export type RuleCondition =
  | { type: 'time_window'; start_hour: number; end_hour: number; weekdays_only: boolean }
  | { type: 'tou_period'; period_name: string; negate: boolean }
  | { type: 'battery_soc'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'battery_voltage'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'battery_temp'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'pv_power'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'load_power'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'load_l1_power'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'load_l2_power'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'grid_present'; expected: boolean }
  | { type: 'forecast_remaining_today_kwh'; op: CompareOp; value: number; hysteresis: number }
  | { type: 'forecast_tomorrow_kwh'; op: CompareOp; value: number; hysteresis: number };

export type RuleAction =
  | { type: 'set_inverter_setting'; device_id: string; setting_key: string; value: number }
  | { type: 'send_alert'; severity: string; title: string; message: string; notify_on_clear: boolean }
  | { type: 'webhook'; url: string; token?: string | null; payload_note?: string | null }
  | { type: 'mqtt_publish'; topic: string; payload: string };

export interface AutomationRule {
  id: string;
  name: string;
  description: string;
  enabled: boolean;
  priority: number;
  logic: 'and' | 'or';
  conditions: RuleCondition[];
  actions: RuleAction[];
  min_dwell_s: number;
  cooldown_s: number;
  dry_run: boolean;
}

export interface RuleRuntimeState {
  rule_id: string;
  condition_met: boolean;
  condition_since: string | null;
  dwell_elapsed_s: number;
  active: boolean;
  last_triggered: string | null;
  last_cleared: string | null;
  trigger_count: number;
  last_outcome: string | null;
}

export interface RuleEvalPreview {
  rule_id: string;
  rule_name: string;
  enabled: boolean;
  priority: number;
  matched: boolean;
  condition_details: string[];
  planned_actions: string[];
  would_trigger: boolean;
  reason: string;
}

export interface AutomationAuditRecord {
  id: number;
  timestamp: string;
  rule_id: string;
  rule_name: string;
  event_kind: string;
  summary: string;
}

export interface ForecastHour {
  timestamp: string;
  local_hour: string;
  expected_kw: number;
  expected_kwh: number;
  irradiance_w_m2: number;
  cloud_cover_pct: number;
}

export interface ForecastReport {
  provider_used: string;
  generated_at: string;
  latitude: number;
  longitude: number;
  total_array_kwp: number;
  remaining_today_kwh: number;
  today_total_kwh: number;
  tomorrow_total_kwh: number;
  peak_kw_today: number;
  hours: ForecastHour[];
  note: string | null;
}

// --- Phase 4 Appliance, OTA & Ecosystem Plugin Types ---


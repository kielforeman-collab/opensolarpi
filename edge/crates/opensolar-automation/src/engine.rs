use chrono::{DateTime, Datelike, Timelike, Utc, Weekday};
use opensolar_core::{
    active_tou_rate, AutomationRule, CompareOp, ForecastReport, LogicOp, RuleAction, RuleCondition,
    RuleEvalPreview, RuleRuntimeState, SiteSnapshot, TariffConfig,
};
use std::collections::HashMap;

/// Action emitted by a rule tick (either on condition trigger or optional clear notification).
#[derive(Debug, Clone)]
pub enum TriggerEvent {
    Triggered {
        rule_id: String,
        rule_name: String,
        dry_run: bool,
        actions: Vec<RuleAction>,
        reason: String,
    },
    Cleared {
        rule_id: String,
        rule_name: String,
        dry_run: bool,
        clear_alerts: Vec<(String, String, String)>, // (severity, title, message)
    },
}

/// Stateful local rule-table automation engine evaluated every 5 seconds with zero cloud dependency.
#[derive(Debug, Default)]
pub struct AutomationEngine {
    states: HashMap<String, RuleRuntimeState>,
}

impl AutomationEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn runtime_states(&self) -> Vec<RuleRuntimeState> {
        self.states.values().cloned().collect()
    }

    pub fn record_outcome(&mut self, rule_id: &str, outcome: String) {
        if let Some(st) = self.states.get_mut(rule_id) {
            st.last_outcome = Some(outcome);
        }
    }

    /// Remove stale runtime states for rules that were deleted.
    pub fn retain_rules(&mut self, rules: &[AutomationRule]) {
        let ids: std::collections::HashSet<&str> = rules.iter().map(|r| r.id.as_str()).collect();
        self.states.retain(|k, _| ids.contains(k.as_str()));
    }

    /// Evaluate all rules in priority order (lowest priority number first) and emit trigger/clear events.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_tick(
        &mut self,
        now: DateTime<Utc>,
        rules: &[AutomationRule],
        snap: &SiteSnapshot,
        forecast: Option<&ForecastReport>,
        tariff: &TariffConfig,
        tz_offset_hours: i32,
        global_dry_run: bool,
    ) -> Vec<TriggerEvent> {
        self.retain_rules(rules);

        let mut ordered: Vec<&AutomationRule> = rules.iter().collect();
        ordered.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.id.cmp(&b.id)));

        let mut events = Vec::new();

        for rule in ordered {
            let state = self
                .states
                .entry(rule.id.clone())
                .or_insert_with(|| RuleRuntimeState {
                    rule_id: rule.id.clone(),
                    ..Default::default()
                });

            if !rule.enabled || rule.conditions.is_empty() {
                state.condition_met = false;
                state.condition_since = None;
                state.dwell_elapsed_s = 0;
                state.active = false;
                continue;
            }

            let (matched, details) = eval_conditions(
                now,
                rule.logic,
                &rule.conditions,
                state.active,
                snap,
                forecast,
                tariff,
                tz_offset_hours,
            );

            state.condition_met = matched;

            if matched {
                let since = state.condition_since.get_or_insert(now);
                let dwell_elapsed = (now - *since).num_seconds().max(0) as u64;
                state.dwell_elapsed_s = dwell_elapsed;

                if !state.active && dwell_elapsed >= rule.min_dwell_s {
                    let cooldown_ok = state
                        .last_triggered
                        .map(|t| (now - t).num_seconds().max(0) as u64 >= rule.cooldown_s)
                        .unwrap_or(true);

                    if cooldown_ok {
                        state.active = true;
                        state.last_triggered = Some(now);
                        state.trigger_count += 1;
                        let is_dry = rule.dry_run || global_dry_run;
                        let reason = details.join(" · ");
                        state.last_outcome = Some(if is_dry {
                            format!("Dry-run matched ({reason})")
                        } else {
                            format!("Triggered ({reason})")
                        });
                        events.push(TriggerEvent::Triggered {
                            rule_id: rule.id.clone(),
                            rule_name: rule.name.clone(),
                            dry_run: is_dry,
                            actions: rule.actions.clone(),
                            reason,
                        });
                    }
                }
            } else {
                let was_active = state.active;
                state.condition_since = None;
                state.dwell_elapsed_s = 0;
                state.active = false;
                if was_active {
                    state.last_cleared = Some(now);
                    let is_dry = rule.dry_run || global_dry_run;
                    let clear_alerts: Vec<(String, String, String)> = rule
                        .actions
                        .iter()
                        .filter_map(|a| match a {
                            RuleAction::SendAlert {
                                severity,
                                title,
                                message,
                                notify_on_clear: true,
                            } => Some((
                                severity.clone(),
                                format!("[RESOLVED] {title}"),
                                format!("Rule '{}' cleared: {message}", rule.name),
                            )),
                            _ => None,
                        })
                        .collect();
                    state.last_outcome = Some("Condition cleared".into());
                    events.push(TriggerEvent::Cleared {
                        rule_id: rule.id.clone(),
                        rule_name: rule.name.clone(),
                        dry_run: is_dry,
                        clear_alerts,
                    });
                }
            }
        }

        events
    }

    /// Stateless dry-run preview showing how every rule evaluates right now without mutating state.
    pub fn preview(
        &self,
        now: DateTime<Utc>,
        rules: &[AutomationRule],
        snap: &SiteSnapshot,
        forecast: Option<&ForecastReport>,
        tariff: &TariffConfig,
        tz_offset_hours: i32,
    ) -> Vec<RuleEvalPreview> {
        let mut ordered: Vec<&AutomationRule> = rules.iter().collect();
        ordered.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.id.cmp(&b.id)));

        ordered
            .into_iter()
            .map(|rule| {
                let cur_state = self.states.get(&rule.id);
                let is_active = cur_state.map(|s| s.active).unwrap_or(false);
                let (matched, details) = if rule.conditions.is_empty() {
                    (false, vec!["No conditions configured".into()])
                } else {
                    eval_conditions(
                        now,
                        rule.logic,
                        &rule.conditions,
                        is_active,
                        snap,
                        forecast,
                        tariff,
                        tz_offset_hours,
                    )
                };
                let planned_actions: Vec<String> =
                    rule.actions.iter().map(describe_action).collect();
                let would_trigger = rule.enabled && matched && !is_active;
                let reason = if !rule.enabled {
                    "Rule disabled".into()
                } else if is_active && matched {
                    "Already active (deduplicated until condition clears)".into()
                } else if matched {
                    format!(
                        "Matched — would trigger after {}s dwell{}",
                        rule.min_dwell_s,
                        if rule.dry_run { " (rule dry-run)" } else { "" }
                    )
                } else {
                    "Conditions not met".into()
                };

                RuleEvalPreview {
                    rule_id: rule.id.clone(),
                    rule_name: rule.name.clone(),
                    enabled: rule.enabled,
                    priority: rule.priority,
                    matched,
                    condition_details: details,
                    planned_actions,
                    would_trigger,
                    reason,
                }
            })
            .collect()
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_conditions(
    now: DateTime<Utc>,
    logic: LogicOp,
    conditions: &[RuleCondition],
    currently_active: bool,
    snap: &SiteSnapshot,
    forecast: Option<&ForecastReport>,
    tariff: &TariffConfig,
    tz_offset_hours: i32,
) -> (bool, Vec<String>) {
    let mut results = Vec::with_capacity(conditions.len());
    let mut details = Vec::with_capacity(conditions.len());

    let local_ts = now + chrono::Duration::hours(tz_offset_hours as i64);
    let local_hour = local_ts.hour() as u8;
    let is_weekend = matches!(local_ts.weekday(), Weekday::Sat | Weekday::Sun);
    let (active_tier, _, _) = active_tou_rate(now, tz_offset_hours, tariff);
    // Unknown (None) never satisfies a grid condition either way:
    // an off-grid install with no grid register must not read as an
    // outage (Sunon audit bug).
    let grid_present: Option<bool> = if snap.inverters.iter().any(|i| i.grid_present == Some(true))
    {
        Some(true)
    } else if snap.inverters.iter().any(|i| i.grid_present == Some(false)) {
        Some(false)
    } else {
        None
    };
    let l1_load: f64 = snap.inverters.iter().map(|i| i.load_power_l1_w).sum();
    let l2_load: f64 = snap.inverters.iter().map(|i| i.load_power_l2_w).sum();

    for cond in conditions {
        let (ok, desc) = match cond {
            RuleCondition::TimeWindow {
                start_hour,
                end_hour,
                weekdays_only,
            } => {
                let day_ok = !(*weekdays_only && is_weekend);
                let in_win = if start_hour <= end_hour {
                    local_hour >= *start_hour && local_hour < *end_hour
                } else {
                    local_hour >= *start_hour || local_hour < *end_hour
                };
                let ok = day_ok && in_win;
                (
                    ok,
                    format!(
                        "Time {:02}:00 in {:02}:00-{:02}:00{} -> {}",
                        local_hour,
                        start_hour,
                        end_hour,
                        if *weekdays_only { " (wkday)" } else { "" },
                        ok
                    ),
                )
            }
            RuleCondition::TouPeriod {
                period_name,
                negate,
            } => {
                let eq = active_tier.eq_ignore_ascii_case(period_name);
                let ok = if *negate { !eq } else { eq };
                (
                    ok,
                    format!(
                        "TOU '{}' {} '{}' -> {}",
                        active_tier,
                        if *negate { "!=" } else { "==" },
                        period_name,
                        ok
                    ),
                )
            }
            RuleCondition::BatterySoc {
                op,
                value,
                hysteresis,
            } => eval_numeric(
                "SOC%",
                snap.totals.battery_soc_pct,
                *op,
                *value,
                *hysteresis,
                currently_active,
            ),
            RuleCondition::BatteryVoltage {
                op,
                value,
                hysteresis,
            } => eval_numeric(
                "BattV",
                snap.totals.battery_voltage_v,
                *op,
                *value,
                *hysteresis,
                currently_active,
            ),
            RuleCondition::BatteryTemp {
                op,
                value,
                hysteresis,
            } => eval_numeric(
                "BattTempC",
                snap.totals.battery_temp_c,
                *op,
                *value,
                *hysteresis,
                currently_active,
            ),
            RuleCondition::PvPower {
                op,
                value,
                hysteresis,
            } => eval_numeric(
                "PV_W",
                snap.totals.pv_power_w,
                *op,
                *value,
                *hysteresis,
                currently_active,
            ),
            RuleCondition::LoadPower {
                op,
                value,
                hysteresis,
            } => eval_numeric(
                "Load_W",
                snap.totals.load_power_w,
                *op,
                *value,
                *hysteresis,
                currently_active,
            ),
            RuleCondition::LoadL1Power {
                op,
                value,
                hysteresis,
            } => eval_numeric(
                "LoadL1_W",
                l1_load,
                *op,
                *value,
                *hysteresis,
                currently_active,
            ),
            RuleCondition::LoadL2Power {
                op,
                value,
                hysteresis,
            } => eval_numeric(
                "LoadL2_W",
                l2_load,
                *op,
                *value,
                *hysteresis,
                currently_active,
            ),
            RuleCondition::GridPresent { expected } => {
                let ok = grid_present == Some(*expected);
                (
                    ok,
                    format!("GridPresent={grid_present:?} (expect {expected}) -> {ok}"),
                )
            }
            RuleCondition::ForecastRemainingTodayKwh {
                op,
                value,
                hysteresis,
            } => match forecast {
                Some(fc) => eval_numeric(
                    "ForecastRemToday_kWh",
                    fc.remaining_today_kwh,
                    *op,
                    *value,
                    *hysteresis,
                    currently_active,
                ),
                None => (false, "ForecastRemToday_kWh unavailable -> false".into()),
            },
            RuleCondition::ForecastTomorrowKwh {
                op,
                value,
                hysteresis,
            } => match forecast {
                Some(fc) => eval_numeric(
                    "ForecastTomorrow_kWh",
                    fc.tomorrow_total_kwh,
                    *op,
                    *value,
                    *hysteresis,
                    currently_active,
                ),
                None => (false, "ForecastTomorrow_kWh unavailable -> false".into()),
            },
        };
        results.push(ok);
        details.push(desc);
    }

    let overall = match logic {
        LogicOp::And => results.iter().all(|&b| b),
        LogicOp::Or => results.iter().any(|&b| b),
    };
    (overall, details)
}

/// Evaluate numeric comparison with hysteresis band:
/// When already `active`, a `< T` condition stays true until `actual >= T + hysteresis`,
/// and a `> T` condition stays true until `actual <= T - hysteresis`.
fn eval_numeric(
    label: &str,
    actual: f64,
    op: CompareOp,
    threshold: f64,
    hysteresis: f64,
    currently_active: bool,
) -> (bool, String) {
    let h = hysteresis.abs();
    let eff_threshold = if currently_active && h > 0.0 {
        match op {
            CompareOp::Lt | CompareOp::Lte => threshold + h,
            CompareOp::Gt | CompareOp::Gte => threshold - h,
            CompareOp::Eq | CompareOp::Neq => threshold,
        }
    } else {
        threshold
    };

    let ok = match op {
        CompareOp::Lt => actual < eff_threshold,
        CompareOp::Lte => actual <= eff_threshold,
        CompareOp::Gt => actual > eff_threshold,
        CompareOp::Gte => actual >= eff_threshold,
        CompareOp::Eq => (actual - eff_threshold).abs() <= h.max(1e-6),
        CompareOp::Neq => (actual - eff_threshold).abs() > h.max(1e-6),
    };

    let op_str = match op {
        CompareOp::Lt => "<",
        CompareOp::Lte => "<=",
        CompareOp::Gt => ">",
        CompareOp::Gte => ">=",
        CompareOp::Eq => "==",
        CompareOp::Neq => "!=",
    };
    (
        ok,
        format!("{label}={actual:.1} {op_str} {eff_threshold:.1} -> {ok}"),
    )
}

pub fn describe_action(action: &RuleAction) -> String {
    match action {
        RuleAction::SetInverterSetting {
            device_id,
            setting_key,
            value,
        } => format!("Set {device_id}.{setting_key} = {value}"),
        RuleAction::SendAlert {
            severity, title, ..
        } => format!("Alert [{severity}] {title}"),
        RuleAction::Webhook { url, .. } => format!("POST webhook {url}"),
        RuleAction::MqttPublish { topic, payload } => format!("MQTT {topic} = {payload}"),
    }
}

/// Starter Phase 2 automation rule templates (safe & dry-run by default).
pub fn default_demo_rules() -> Vec<AutomationRule> {
    vec![
        AutomationRule {
            id: "rule-pre-peak-charge".into(),
            name: "Pre-Peak Low-SOC Grid Top-Up".into(),
            // PARKED (2026-12-10): the SAJ H2 proxy map has no
            // grid-charge-enable register — the old `grid_charge_enable`
            // setting was removed with the wrong RX-12K map — so this
            // template cannot run against the RX-12K as written. It
            // stays as documentation of the intended behaviour until a
            // documented grid-charge mechanism exists (work_mode TOU
            // alone does not charge without the multi-register time
            // slots at 0x3604-0x362F, which are not single settings).
            // Disabled so enabling it cannot fail on a missing setting.
            description: "If battery SOC is below 60% and remaining solar forecast today is under 12 kWh, enable AC grid charge on RUiXU RX-12K before 4 PM Peak. PARKED: no grid-charge-enable register in the SAJ H2 map.".into(),
            enabled: false,
            priority: 10,
            logic: LogicOp::And,
            conditions: vec![
                RuleCondition::TimeWindow {
                    start_hour: 12,
                    end_hour: 16,
                    weekdays_only: true,
                },
                RuleCondition::BatterySoc {
                    op: CompareOp::Lt,
                    value: 60.0,
                    hysteresis: 5.0,
                },
                RuleCondition::ForecastRemainingTodayKwh {
                    op: CompareOp::Lt,
                    value: 12.0,
                    hysteresis: 2.0,
                },
            ],
            actions: vec![
                RuleAction::SetInverterSetting {
                    device_id: "inverter_1".into(),
                    setting_key: "grid_charge_enable".into(),
                    value: 1.0,
                },
                RuleAction::SendAlert {
                    severity: "info".into(),
                    title: "Pre-Peak Grid Charge Activated".into(),
                    message: "Low remaining solar forecast — topping up battery ahead of Peak TOU.".into(),
                    notify_on_clear: false,
                },
            ],
            min_dwell_s: 30,
            cooldown_s: 600,
            dry_run: true,
        },
        AutomationRule {
            id: "rule-grid-outage-alert".into(),
            name: "Utility Grid Outage Alert".into(),
            // NOTE: this rule used to shed the EG4 Smart Load by writing
            // `smart_load_enable` on inverter_2, but no shipped profile
            // defines that setting — the rebuilt EG4 map has no smart-load
            // enable (its thresholds live in hold 199-232, which are not in
            // the official protocol PDF, and FuncEn is a bitfield the schema
            // cannot represent), so the write was always rejected. The
            // shed action is removed rather than retargeted at a setting
            // that does not exist; shed the load via a Shelly/Tasmota
            // load-shed tier instead. Alert-only now.
            description: "Detect utility grid loss across split-phase legs and send deduplicated outage/restoration alert. (Smart-load shed removed: no shipped profile defines a smart_load_enable setting.)".into(),
            enabled: true,
            priority: 1,
            logic: LogicOp::And,
            conditions: vec![RuleCondition::GridPresent { expected: false }],
            actions: vec![
                RuleAction::SendAlert {
                    severity: "critical".into(),
                    title: "Utility Grid Outage Detected".into(),
                    message: "Inverters transitioned to off-grid backup; Smart Load shed to preserve battery.".into(),
                    notify_on_clear: true,
                },
            ],
            min_dwell_s: 10,
            cooldown_s: 300,
            dry_run: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use opensolar_core::{BatteryBankMetrics, InverterMetrics, SystemMetrics, TotalsMetrics};

    fn make_snap(ts: DateTime<Utc>, soc: f64, grid_present: bool) -> SiteSnapshot {
        SiteSnapshot {
            site_id: "home".into(),
            site_name: "Home".into(),
            timestamp: ts,
            stale: false,
            age_seconds: 0.0,
            totals: TotalsMetrics {
                battery_soc_pct: soc,
                pv_power_w: 3200.0,
                load_power_w: 2500.0,
                ..Default::default()
            },
            inverters: vec![InverterMetrics {
                online: true,
                grid_present: Some(grid_present),
                ..Default::default()
            }],
            battery_bank: BatteryBankMetrics::default(),
            system: SystemMetrics::default(),
            active_tou_tier: Some("Off-Peak".into()),
            active_tou_rate_usd: Some(0.16),
        }
    }

    #[test]
    fn dwell_hysteresis_and_clear_alert_work_end_to_end() {
        let mut engine = AutomationEngine::new();
        let tariff = TariffConfig::default();
        let rule = AutomationRule {
            id: "low-soc".into(),
            name: "Low SOC Guard".into(),
            description: "".into(),
            enabled: true,
            priority: 1,
            logic: LogicOp::And,
            conditions: vec![RuleCondition::BatterySoc {
                op: CompareOp::Lt,
                value: 20.0,
                hysteresis: 5.0,
            }],
            actions: vec![RuleAction::SendAlert {
                severity: "warning".into(),
                title: "Low SOC".into(),
                message: "Battery below 20%".into(),
                notify_on_clear: true,
            }],
            min_dwell_s: 10,
            cooldown_s: 60,
            dry_run: false,
        };

        let t0 = Utc.with_ymd_and_hms(2026, 6, 15, 19, 0, 0).unwrap();
        // t=0: SOC=18% starts dwell timer (not triggered yet)
        let ev0 = engine.evaluate_tick(
            t0,
            std::slice::from_ref(&rule),
            &make_snap(t0, 18.0, true),
            None,
            &tariff,
            -7,
            false,
        );
        assert!(ev0.is_empty());

        // t=5s: still dwelling
        let t5 = t0 + chrono::Duration::seconds(5);
        let ev5 = engine.evaluate_tick(
            t5,
            std::slice::from_ref(&rule),
            &make_snap(t5, 18.0, true),
            None,
            &tariff,
            -7,
            false,
        );
        assert!(ev5.is_empty());

        // t=11s: dwell >= 10s -> triggers once!
        let t11 = t0 + chrono::Duration::seconds(11);
        let ev11 = engine.evaluate_tick(
            t11,
            std::slice::from_ref(&rule),
            &make_snap(t11, 18.0, true),
            None,
            &tariff,
            -7,
            false,
        );
        assert_eq!(ev11.len(), 1);
        assert!(matches!(ev11[0], TriggerEvent::Triggered { .. }));

        // t=20s: SOC rises to 23% — still within hysteresis band (20 + 5 = 25), stays active without re-triggering or clearing!
        let t20 = t0 + chrono::Duration::seconds(20);
        let ev20 = engine.evaluate_tick(
            t20,
            std::slice::from_ref(&rule),
            &make_snap(t20, 23.0, true),
            None,
            &tariff,
            -7,
            false,
        );
        assert!(ev20.is_empty());

        // t=30s: SOC rises to 26% (>= 25) -> clears and emits resolved alert!
        let t30 = t0 + chrono::Duration::seconds(30);
        let ev30 = engine.evaluate_tick(
            t30,
            &[rule],
            &make_snap(t30, 26.0, true),
            None,
            &tariff,
            -7,
            false,
        );
        assert_eq!(ev30.len(), 1);
        match &ev30[0] {
            TriggerEvent::Cleared { clear_alerts, .. } => assert_eq!(clear_alerts.len(), 1),
            _ => panic!("Expected Cleared event"),
        }
    }
}

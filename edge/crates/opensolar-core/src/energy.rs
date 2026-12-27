use crate::config::{NemMode, TariffConfig, TouPeriod};
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc, Weekday};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Accumulated daily energy & US TOU financial totals.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyEnergyTotals {
    pub date: String, // YYYY-MM-DD (local or configured offset)
    pub pv_kwh: f64,
    pub grid_import_kwh: f64,
    pub grid_export_kwh: f64,
    pub load_kwh: f64,
    pub battery_charge_kwh: f64,
    pub battery_discharge_kwh: f64,
    pub generator_kwh: f64,
    pub grid_import_cost_usd: f64,
    pub grid_export_credit_usd: f64,
    pub estimated_savings_usd: f64,
}

impl DailyEnergyTotals {
    pub fn new(date: NaiveDate) -> Self {
        Self {
            date: date.format("%Y-%m-%d").to_string(),
            pv_kwh: 0.0,
            grid_import_kwh: 0.0,
            grid_export_kwh: 0.0,
            load_kwh: 0.0,
            battery_charge_kwh: 0.0,
            battery_discharge_kwh: 0.0,
            generator_kwh: 0.0,
            grid_import_cost_usd: 0.0,
            grid_export_credit_usd: 0.0,
            estimated_savings_usd: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct PowerSample {
    pv_w: f64,
    grid_w: f64,
    load_w: f64,
    battery_w: f64,
    gen_w: f64,
}

/// Trapezoidal Watt-to-kWh integrator with midnight rollover and US TOU rate accounting.
pub struct EnergyIntegrator {
    current_date: NaiveDate,
    totals: DailyEnergyTotals,
    last_ts: Option<DateTime<Utc>>,
    last_sample: Option<PowerSample>,
    tz_offset_hours: i32,
}

impl EnergyIntegrator {
    pub fn new(now: DateTime<Utc>, tz_offset_hours: i32) -> Self {
        let local_date = local_naive_date(now, tz_offset_hours);
        Self {
            current_date: local_date,
            totals: DailyEnergyTotals::new(local_date),
            last_ts: None,
            last_sample: None,
            tz_offset_hours,
        }
    }

    pub fn restore_today(&mut self, totals: DailyEnergyTotals) {
        if totals.date == self.totals.date {
            self.totals = totals;
        }
    }

    /// Phase 1.2 (audit 2.3): follow config timezone changes without
    /// a daemon restart. The next `update` re-derives the local date
    /// with the new offset (rolling the day over if the shift crosses
    /// local midnight, exactly like a natural rollover).
    pub fn set_tz_offset_hours(&mut self, tz_offset_hours: i32) {
        self.tz_offset_hours = tz_offset_hours;
    }

    pub fn tz_offset_hours(&self) -> i32 {
        self.tz_offset_hours
    }

    pub fn totals(&self) -> &DailyEnergyTotals {
        &self.totals
    }

    /// Update integrator with latest instantaneous power readings.
    /// Returns `Some(completed_day)` if a midnight rollover occurred.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        now: DateTime<Utc>,
        pv_w: f64,
        grid_w: f64,
        load_w: f64,
        battery_w: f64,
        gen_w: f64,
        tariff: &TariffConfig,
    ) -> Option<DailyEnergyTotals> {
        let mut rolled_over = None;
        let local_date = local_naive_date(now, self.tz_offset_hours);
        if local_date != self.current_date {
            rolled_over = Some(self.totals.clone());
            self.current_date = local_date;
            self.totals = DailyEnergyTotals::new(local_date);
        }

        let current = PowerSample {
            pv_w,
            grid_w,
            load_w,
            battery_w,
            gen_w,
        };

        if let (Some(prev_ts), Some(prev)) = (self.last_ts, self.last_sample) {
            let dt_secs = (now - prev_ts).num_milliseconds() as f64 / 1000.0;
            // Guard against large clock jumps or suspended processes (> 15 min for resample safety)
            if dt_secs > 0.0 && dt_secs <= 900.0 {
                let dt_hours = dt_secs / 3600.0;
                let trap_kwh = |a: f64, b: f64| ((a + b) * 0.5 * dt_hours) / 1000.0;

                let pv_kwh = trap_kwh(prev.pv_w.max(0.0), current.pv_w.max(0.0));
                let load_kwh = trap_kwh(prev.load_w.max(0.0), current.load_w.max(0.0));
                let gen_kwh = trap_kwh(prev.gen_w.max(0.0), current.gen_w.max(0.0));

                let grid_imp_kwh = trap_kwh(prev.grid_w.max(0.0), current.grid_w.max(0.0));
                let grid_exp_kwh = trap_kwh((-prev.grid_w).max(0.0), (-current.grid_w).max(0.0));

                let batt_chg_kwh = trap_kwh(prev.battery_w.max(0.0), current.battery_w.max(0.0));
                let batt_dis_kwh =
                    trap_kwh((-prev.battery_w).max(0.0), (-current.battery_w).max(0.0));

                self.totals.pv_kwh += pv_kwh;
                self.totals.load_kwh += load_kwh;
                self.totals.generator_kwh += gen_kwh;
                self.totals.grid_import_kwh += grid_imp_kwh;
                self.totals.grid_export_kwh += grid_exp_kwh;
                self.totals.battery_charge_kwh += batt_chg_kwh;
                self.totals.battery_discharge_kwh += batt_dis_kwh;

                let (_, import_rate, export_rate) =
                    active_tou_rate(now, self.tz_offset_hours, tariff);
                self.totals.grid_import_cost_usd += grid_imp_kwh * import_rate;
                self.totals.grid_export_credit_usd += grid_exp_kwh * export_rate;
                // Avoided utility purchase for load served by solar/battery + export credit
                let self_served_kwh = (load_kwh - grid_imp_kwh).max(0.0);
                self.totals.estimated_savings_usd +=
                    self_served_kwh * import_rate + grid_exp_kwh * export_rate;
            }
        }

        self.last_ts = Some(now);
        self.last_sample = Some(current);
        rolled_over
    }
}

/// Evaluate active US Utility TOU tier (name, import $/kWh, export/NEM $/kWh),
/// honoring seasonal month filters, weekday/weekend windows, and NEM mode.
pub fn active_tou_rate(
    now: DateTime<Utc>,
    tz_offset_hours: i32,
    tariff: &TariffConfig,
) -> (String, f64, f64) {
    let local_ts = now + chrono::Duration::hours(tz_offset_hours as i64);
    let hour = local_ts.hour() as u8;
    let month = local_ts.month() as u8;
    let is_weekend = matches!(local_ts.weekday(), Weekday::Sat | Weekday::Sun);

    let effective_export = |import_rate: f64, export_rate: f64| match tariff.nem_mode {
        NemMode::NetBilling => export_rate,
        NemMode::NetMetering1To1 => import_rate,
        NemMode::ZeroExport => 0.0,
    };

    for period in &tariff.periods {
        if period.weekdays_only && is_weekend {
            continue;
        }
        if !period.months.is_empty() && !period.months.contains(&month) {
            continue;
        }
        let in_window = if period.start_hour <= period.end_hour {
            hour >= period.start_hour && hour < period.end_hour
        } else {
            hour >= period.start_hour || hour < period.end_hour
        };
        if in_window {
            return (
                period.name.clone(),
                period.import_rate_usd,
                effective_export(period.import_rate_usd, period.export_rate_usd),
            );
        }
    }

    (
        "Off-Peak".into(),
        tariff.default_import_rate_usd,
        effective_export(
            tariff.default_import_rate_usd,
            tariff.default_export_rate_usd,
        ),
    )
}

/// Recompute daily energy and TOU financial totals from raw timestamped power samples
/// `(unix_ts, pv_w, grid_w, load_w, battery_w, gen_w)`.
pub fn resample_daily_totals(
    samples: &[(i64, f64, f64, f64, f64, f64)],
    tz_offset_hours: i32,
    tariff: &TariffConfig,
) -> Vec<DailyEnergyTotals> {
    if samples.is_empty() {
        return Vec::new();
    }
    let first_ts = DateTime::<Utc>::from_timestamp(samples[0].0, 0).unwrap_or_else(Utc::now);
    let mut integ = EnergyIntegrator::new(first_ts, tz_offset_hours);
    let mut out = Vec::new();

    for &(ts, pv_w, grid_w, load_w, batt_w, gen_w) in samples {
        let Some(dt) = DateTime::<Utc>::from_timestamp(ts, 0) else {
            continue;
        };
        if let Some(completed) = integ.update(dt, pv_w, grid_w, load_w, batt_w, gen_w, tariff) {
            out.push(round_daily(completed));
        }
    }
    out.push(round_daily(integ.totals().clone()));
    out
}

fn round_daily(mut d: DailyEnergyTotals) -> DailyEnergyTotals {
    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    d.pv_kwh = r3(d.pv_kwh);
    d.grid_import_kwh = r3(d.grid_import_kwh);
    d.grid_export_kwh = r3(d.grid_export_kwh);
    d.load_kwh = r3(d.load_kwh);
    d.battery_charge_kwh = r3(d.battery_charge_kwh);
    d.battery_discharge_kwh = r3(d.battery_discharge_kwh);
    d.generator_kwh = r3(d.generator_kwh);
    d.grid_import_cost_usd = r2(d.grid_import_cost_usd);
    d.grid_export_credit_usd = r2(d.grid_export_credit_usd);
    d.estimated_savings_usd = r2(d.estimated_savings_usd);
    d
}

/// Aggregated energy and bill summary for any period (30d, MTD, YTD, Weekly, Monthly).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PeriodSummary {
    pub label: String,
    pub days_count: usize,
    pub pv_kwh: f64,
    pub load_kwh: f64,
    pub grid_import_kwh: f64,
    pub grid_export_kwh: f64,
    pub battery_charge_kwh: f64,
    pub battery_discharge_kwh: f64,
    pub grid_import_cost_usd: f64,
    pub grid_export_credit_usd: f64,
    pub fixed_meter_charges_usd: f64,
    pub estimated_net_bill_usd: f64,
    pub estimated_savings_usd: f64,
    pub self_sufficiency_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TotalsAnalytics {
    pub days: Vec<DailyEnergyTotals>,
    pub weekly: Vec<PeriodSummary>,
    pub monthly: Vec<PeriodSummary>,
    pub summary_30d: PeriodSummary,
    pub mtd: PeriodSummary,
    pub prev_mtd: PeriodSummary,
    pub ytd: PeriodSummary,
}

/// Compute daily, weekly, monthly, 30-day, MTD (with previous-month comparison), and YTD analytics.
pub fn compute_totals_analytics(
    all_days: &[DailyEnergyTotals],
    now: DateTime<Utc>,
    tz_offset_hours: i32,
    tariff: &TariffConfig,
) -> TotalsAnalytics {
    let today = local_naive_date(now, tz_offset_hours);
    let recent_30: Vec<&DailyEnergyTotals> = all_days.iter().rev().take(30).collect();
    let summary_30d = summarize_slice("Last 30 Days", &recent_30, tariff.fixed_daily_charge_usd);

    let cur_year = today.year();
    let cur_month = today.month();
    let cur_day = today.day();
    let (prev_year, prev_month) = if cur_month == 1 {
        (cur_year - 1, 12)
    } else {
        (cur_year, cur_month - 1)
    };

    let mut mtd_days = Vec::new();
    let mut prev_mtd_days = Vec::new();
    let mut ytd_days = Vec::new();
    let mut week_buckets: BTreeMap<String, Vec<&DailyEnergyTotals>> = BTreeMap::new();
    let mut month_buckets: BTreeMap<String, Vec<&DailyEnergyTotals>> = BTreeMap::new();

    for d in all_days {
        if let Ok(nd) = NaiveDate::parse_from_str(&d.date, "%Y-%m-%d") {
            if nd.year() == cur_year {
                ytd_days.push(d);
                if nd.month() == cur_month {
                    mtd_days.push(d);
                }
            }
            if nd.year() == prev_year && nd.month() == prev_month && nd.day() <= cur_day {
                prev_mtd_days.push(d);
            }
            let iso = nd.iso_week();
            let week_key = format!("{}-W{:02}", iso.year(), iso.week());
            week_buckets.entry(week_key).or_default().push(d);
            let month_key = format!("{}-{:02}", nd.year(), nd.month());
            month_buckets.entry(month_key).or_default().push(d);
        }
    }

    let weekly = week_buckets
        .into_iter()
        .map(|(k, v)| summarize_slice(&k, &v, tariff.fixed_daily_charge_usd))
        .collect();
    let monthly = month_buckets
        .into_iter()
        .map(|(k, v)| summarize_slice(&k, &v, tariff.fixed_daily_charge_usd))
        .collect();

    let mtd = summarize_slice("Month-to-Date", &mtd_days, tariff.fixed_daily_charge_usd);
    let prev_mtd = summarize_slice(
        "Prev Month-to-Date",
        &prev_mtd_days,
        tariff.fixed_daily_charge_usd,
    );
    let ytd = summarize_slice("Year-to-Date", &ytd_days, tariff.fixed_daily_charge_usd);

    let last_30_days = all_days
        .iter()
        .rev()
        .take(30)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    TotalsAnalytics {
        days: last_30_days,
        weekly,
        monthly,
        summary_30d,
        mtd,
        prev_mtd,
        ytd,
    }
}

fn summarize_slice(
    label: &str,
    days: &[&DailyEnergyTotals],
    fixed_daily_charge_usd: f64,
) -> PeriodSummary {
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let pv: f64 = days.iter().map(|d| d.pv_kwh).sum();
    let load: f64 = days.iter().map(|d| d.load_kwh).sum();
    let imp: f64 = days.iter().map(|d| d.grid_import_kwh).sum();
    let exp: f64 = days.iter().map(|d| d.grid_export_kwh).sum();
    let bchg: f64 = days.iter().map(|d| d.battery_charge_kwh).sum();
    let bdis: f64 = days.iter().map(|d| d.battery_discharge_kwh).sum();
    let imp_cost: f64 = days.iter().map(|d| d.grid_import_cost_usd).sum();
    let exp_cred: f64 = days.iter().map(|d| d.grid_export_credit_usd).sum();
    let savings: f64 = days.iter().map(|d| d.estimated_savings_usd).sum();
    let fixed = fixed_daily_charge_usd * days.len() as f64;
    let net_bill = imp_cost + fixed - exp_cred;
    let self_suff = if load > 0.01 {
        ((1.0 - (imp / load)).clamp(0.0, 1.0) * 1000.0).round() / 10.0
    } else {
        100.0
    };
    PeriodSummary {
        label: label.to_string(),
        days_count: days.len(),
        pv_kwh: r2(pv),
        load_kwh: r2(load),
        grid_import_kwh: r2(imp),
        grid_export_kwh: r2(exp),
        battery_charge_kwh: r2(bchg),
        battery_discharge_kwh: r2(bdis),
        grid_import_cost_usd: r2(imp_cost),
        grid_export_credit_usd: r2(exp_cred),
        fixed_meter_charges_usd: r2(fixed),
        estimated_net_bill_usd: r2(net_bill),
        estimated_savings_usd: r2(savings),
        self_sufficiency_pct: self_suff,
    }
}

/// Built-in US residential TOU & Net-Metering utility rate presets.
pub fn us_tariff_presets() -> Vec<TariffConfig> {
    vec![
        TariffConfig {
            plan_name: "PG&E E-TOU-C (4-9 PM Peak, Summer/Winter)".into(),
            currency: "USD".into(),
            default_import_rate_usd: 0.39,
            default_export_rate_usd: 0.08,
            fixed_daily_charge_usd: 0.40,
            nem_mode: NemMode::NetBilling,
            periods: vec![
                TouPeriod {
                    name: "Summer Peak".into(),
                    start_hour: 16,
                    end_hour: 21,
                    weekdays_only: false,
                    months: vec![6, 7, 8, 9],
                    import_rate_usd: 0.62,
                    export_rate_usd: 0.12,
                },
                TouPeriod {
                    name: "Winter Peak".into(),
                    start_hour: 16,
                    end_hour: 21,
                    weekdays_only: false,
                    months: vec![1, 2, 3, 4, 5, 10, 11, 12],
                    import_rate_usd: 0.51,
                    export_rate_usd: 0.08,
                },
            ],
        },
        TariffConfig {
            plan_name: "SCE TOU-D-4-9PM (Weekday Peak + Super Off-Peak)".into(),
            currency: "USD".into(),
            default_import_rate_usd: 0.34,
            default_export_rate_usd: 0.07,
            fixed_daily_charge_usd: 0.38,
            nem_mode: NemMode::NetBilling,
            periods: vec![
                TouPeriod {
                    name: "Peak".into(),
                    start_hour: 16,
                    end_hour: 21,
                    weekdays_only: true,
                    months: vec![],
                    import_rate_usd: 0.56,
                    export_rate_usd: 0.11,
                },
                TouPeriod {
                    name: "Mid-Peak".into(),
                    start_hour: 16,
                    end_hour: 21,
                    weekdays_only: false,
                    months: vec![],
                    import_rate_usd: 0.44,
                    export_rate_usd: 0.09,
                },
                TouPeriod {
                    name: "Super Off-Peak".into(),
                    start_hour: 8,
                    end_hour: 16,
                    weekdays_only: false,
                    months: vec![1, 2, 3, 4, 5, 10, 11, 12],
                    import_rate_usd: 0.28,
                    export_rate_usd: 0.05,
                },
            ],
        },
        TariffConfig {
            plan_name: "US 1:1 Net Metering TOU (NEM 2.0)".into(),
            currency: "USD".into(),
            default_import_rate_usd: 0.18,
            default_export_rate_usd: 0.18,
            fixed_daily_charge_usd: 0.35,
            nem_mode: NemMode::NetMetering1To1,
            periods: vec![
                TouPeriod {
                    name: "Peak".into(),
                    start_hour: 16,
                    end_hour: 21,
                    weekdays_only: true,
                    months: vec![],
                    import_rate_usd: 0.42,
                    export_rate_usd: 0.42,
                },
                TouPeriod {
                    name: "Super Off-Peak".into(),
                    start_hour: 0,
                    end_hour: 6,
                    weekdays_only: false,
                    months: vec![],
                    import_rate_usd: 0.11,
                    export_rate_usd: 0.11,
                },
            ],
        },
        TariffConfig {
            plan_name: "US Flat Rate Residential (Zero Export)".into(),
            currency: "USD".into(),
            default_import_rate_usd: 0.16,
            default_export_rate_usd: 0.0,
            fixed_daily_charge_usd: 0.50,
            nem_mode: NemMode::ZeroExport,
            periods: vec![],
        },
    ]
}

fn local_naive_date(now: DateTime<Utc>, tz_offset_hours: i32) -> NaiveDate {
    (now + chrono::Duration::hours(tz_offset_hours as i64)).date_naive()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn trapezoidal_energy_integration_is_accurate() {
        let tariff = TariffConfig::default();
        let t0 = Utc.with_ymd_and_hms(2026, 6, 15, 18, 0, 0).unwrap();
        let mut integ = EnergyIntegrator::new(t0, -7);

        // 10 ticks of 36s each (360s = 0.1 hr) at constant 5000W PV & 2000W load -> 0.5 kWh PV, 0.2 kWh load
        integ.update(t0, 5000.0, -3000.0, 2000.0, 0.0, 0.0, &tariff);
        for i in 1..=10 {
            let t = t0 + chrono::Duration::seconds(36 * i);
            integ.update(t, 5000.0, -3000.0, 2000.0, 0.0, 0.0, &tariff);
        }
        assert!((integ.totals().pv_kwh - 0.5).abs() < 1e-6);
        assert!((integ.totals().load_kwh - 0.2).abs() < 1e-6);
        assert!((integ.totals().grid_export_kwh - 0.3).abs() < 1e-6);
        assert!((integ.totals().grid_import_kwh).abs() < 1e-6);
    }

    #[test]
    fn seasonal_tou_and_nem_modes_apply_correctly() {
        let mut presets = us_tariff_presets();
        let pge = &presets[0]; // PG&E Summer vs Winter peak
                               // June 15 17:00 local (UTC-7 => 2026-06-16 00:00Z)
        let summer_peak = Utc.with_ymd_and_hms(2026, 6, 16, 0, 0, 0).unwrap();
        let (tier, imp, exp) = active_tou_rate(summer_peak, -7, pge);
        assert_eq!(tier, "Summer Peak");
        assert!((imp - 0.62).abs() < 1e-6);
        assert!((exp - 0.12).abs() < 1e-6);

        // Winter peak in Jan
        let winter_peak = Utc.with_ymd_and_hms(2026, 1, 16, 1, 0, 0).unwrap();
        let (tier_w, imp_w, _) = active_tou_rate(winter_peak, -8, pge);
        assert_eq!(tier_w, "Winter Peak");
        assert!((imp_w - 0.51).abs() < 1e-6);

        // 1:1 Net metering mirrors import rate to export
        let nem2 = &mut presets[2];
        let (_, imp2, exp2) = active_tou_rate(summer_peak, -7, nem2);
        assert!((imp2 - exp2).abs() < 1e-6);

        // Zero export zeroes export rate
        nem2.nem_mode = NemMode::ZeroExport;
        let (_, _, exp3) = active_tou_rate(summer_peak, -7, nem2);
        assert!((exp3 - 0.0).abs() < 1e-6);
    }

    #[test]
    fn resample_reconstructs_daily_totals() {
        let tariff = TariffConfig::default();
        let t0 = Utc
            .with_ymd_and_hms(2026, 6, 15, 19, 0, 0)
            .unwrap()
            .timestamp();
        let mut samples = Vec::new();
        // 1 hour at 4000W PV, 1000W load, -3000W grid export (12 ticks x 300s)
        for i in 0..=12 {
            samples.push((t0 + i * 300, 4000.0, -3000.0, 1000.0, 0.0, 0.0));
        }
        let days = resample_daily_totals(&samples, -7, &tariff);
        assert_eq!(days.len(), 1);
        assert!((days[0].pv_kwh - 4.0).abs() < 1e-3);
        assert!((days[0].load_kwh - 1.0).abs() < 1e-3);
        assert!((days[0].grid_export_kwh - 3.0).abs() < 1e-3);
    }
}

use crate::config::TariffConfig;
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc, Weekday};
use serde::{Deserialize, Serialize};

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
            // Guard against large clock jumps or suspended processes (> 5 min)
            if dt_secs > 0.0 && dt_secs <= 300.0 {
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

/// Evaluate active US Utility TOU tier (name, import $/kWh, export/NEM $/kWh).
pub fn active_tou_rate(
    now: DateTime<Utc>,
    tz_offset_hours: i32,
    tariff: &TariffConfig,
) -> (String, f64, f64) {
    let local_ts = now + chrono::Duration::hours(tz_offset_hours as i64);
    let hour = local_ts.hour() as u8;
    let is_weekend = matches!(local_ts.weekday(), Weekday::Sat | Weekday::Sun);

    for period in &tariff.periods {
        if period.weekdays_only && is_weekend {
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
                period.export_rate_usd,
            );
        }
    }

    (
        "Off-Peak".into(),
        tariff.default_import_rate_usd,
        tariff.default_export_rate_usd,
    )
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
}

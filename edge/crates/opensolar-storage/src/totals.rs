#[allow(unused_imports)]
use super::*;

impl Storage {
    pub fn upsert_daily_totals(&self, d: &DailyEnergyTotals) -> Result<()> {
        let d = d.clone();
        self.write(move |conn| {
            conn.prepare_cached(
                "INSERT INTO energy_daily
                 (date, pv_kwh, grid_import_kwh, grid_export_kwh, load_kwh, battery_charge_kwh,
                  battery_discharge_kwh, generator_kwh, grid_import_cost_usd, grid_export_credit_usd,
                  estimated_savings_usd)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                 ON CONFLICT(date) DO UPDATE SET
                   pv_kwh=excluded.pv_kwh,
                   grid_import_kwh=excluded.grid_import_kwh,
                   grid_export_kwh=excluded.grid_export_kwh,
                   load_kwh=excluded.load_kwh,
                   battery_charge_kwh=excluded.battery_charge_kwh,
                   battery_discharge_kwh=excluded.battery_discharge_kwh,
                   generator_kwh=excluded.generator_kwh,
                   grid_import_cost_usd=excluded.grid_import_cost_usd,
                   grid_export_credit_usd=excluded.grid_export_credit_usd,
                   estimated_savings_usd=excluded.estimated_savings_usd")?.execute(                params![
                    d.date,
                    d.pv_kwh,
                    d.grid_import_kwh,
                    d.grid_export_kwh,
                    d.load_kwh,
                    d.battery_charge_kwh,
                    d.battery_discharge_kwh,
                    d.generator_kwh,
                    d.grid_import_cost_usd,
                    d.grid_export_credit_usd,
                    d.estimated_savings_usd
                ])?;
            Ok(())
        })
    }
    /// Upsert a batch of resampled daily totals inside a single transaction.
    pub fn upsert_daily_totals_batch(&self, days: &[DailyEnergyTotals]) -> Result<usize> {
        let days = days.to_vec();
        self.write(move |conn| {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare_cached(
                    "INSERT INTO energy_daily
                     (date, pv_kwh, grid_import_kwh, grid_export_kwh, load_kwh, battery_charge_kwh,
                      battery_discharge_kwh, generator_kwh, grid_import_cost_usd, grid_export_credit_usd,
                      estimated_savings_usd)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                     ON CONFLICT(date) DO UPDATE SET
                       pv_kwh=excluded.pv_kwh,
                       grid_import_kwh=excluded.grid_import_kwh,
                       grid_export_kwh=excluded.grid_export_kwh,
                       load_kwh=excluded.load_kwh,
                       battery_charge_kwh=excluded.battery_charge_kwh,
                       battery_discharge_kwh=excluded.battery_discharge_kwh,
                       generator_kwh=excluded.generator_kwh,
                       grid_import_cost_usd=excluded.grid_import_cost_usd,
                       grid_export_credit_usd=excluded.grid_export_credit_usd,
                       estimated_savings_usd=excluded.estimated_savings_usd",
                )?;
                for d in &days {
                    stmt.execute(params![
                        d.date,
                        d.pv_kwh,
                        d.grid_import_kwh,
                        d.grid_export_kwh,
                        d.load_kwh,
                        d.battery_charge_kwh,
                        d.battery_discharge_kwh,
                        d.generator_kwh,
                        d.grid_import_cost_usd,
                        d.grid_export_credit_usd,
                        d.estimated_savings_usd
                    ])?;
                }
            }
            tx.commit()?;
            Ok(days.len())
        })
    }
    pub fn query_daily_totals(&self, limit: usize) -> Result<Vec<DailyEnergyTotals>> {
        self.read(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT date, pv_kwh, grid_import_kwh, grid_export_kwh, load_kwh,
                        battery_charge_kwh, battery_discharge_kwh, generator_kwh,
                        grid_import_cost_usd, grid_export_credit_usd, estimated_savings_usd
                 FROM energy_daily
                 ORDER BY date DESC
                 LIMIT ?1",
            )?;
            let mut rows = stmt.query(params![limit as i64])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push(DailyEnergyTotals {
                    date: r.get(0)?,
                    pv_kwh: r.get(1)?,
                    grid_import_kwh: r.get(2)?,
                    grid_export_kwh: r.get(3)?,
                    load_kwh: r.get(4)?,
                    battery_charge_kwh: r.get(5)?,
                    battery_discharge_kwh: r.get(6)?,
                    generator_kwh: r.get(7)?,
                    grid_import_cost_usd: r.get(8)?,
                    grid_export_credit_usd: r.get(9)?,
                    estimated_savings_usd: r.get(10)?,
                });
            }
            out.reverse();
            Ok(out)
        })
    }
    pub fn record_alert(&self, severity: &str, title: &str, message: &str) -> Result<()> {
        let (severity, title, message) =
            (severity.to_string(), title.to_string(), message.to_string());
        self.write(move |conn| {
            conn.prepare_cached(
                "INSERT INTO alert_events (timestamp, severity, title, message, resolved) VALUES (?1,?2,?3,?4,0)")?.execute(params![Utc::now().to_rfc3339(), severity, title, message])?;
            Ok(())
        })
    }
}

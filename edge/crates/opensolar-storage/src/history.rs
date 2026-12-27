#[allow(unused_imports)]
use super::*;

impl Storage {
    /// Query time-series history with optional bucket downsampling (`step_s`).
    pub fn query_history(
        &self,
        from_ts: i64,
        to_ts: i64,
        step_s: i64,
    ) -> Result<Vec<HistoryPoint>> {
        self.read(|conn| {
            let step = step_s.max(1);
            let sql = if step <= 2 {
                "SELECT ts, pv_w, grid_w, load_w, battery_w, soc_pct, battery_v, load_l1_w, load_l2_w, cell_delta_mv
                 FROM telemetry_points
                 WHERE ts >= ?1 AND ts <= ?2
                 ORDER BY ts ASC"
            } else {
                "SELECT (ts / ?3) * ?3 AS bucket,
                        AVG(pv_w), AVG(grid_w), AVG(load_w), AVG(battery_w),
                        AVG(soc_pct), AVG(battery_v), AVG(load_l1_w), AVG(load_l2_w), MAX(cell_delta_mv)
                 FROM telemetry_points
                 WHERE ts >= ?1 AND ts <= ?2
                 GROUP BY bucket
                 ORDER BY bucket ASC"
            };

            let mut stmt = conn.prepare_cached(sql)?;
            let mut out = Vec::new();
            let mut rows = if step <= 2 {
                stmt.query(params![from_ts, to_ts])?
            } else {
                stmt.query(params![from_ts, to_ts, step])?
            };
            while let Some(r) = rows.next()? {
                out.push(HistoryPoint {
                    ts: r.get(0)?,
                    pv_w: r.get(1)?,
                    grid_w: r.get(2)?,
                    load_w: r.get(3)?,
                    battery_w: r.get(4)?,
                    soc_pct: r.get(5)?,
                    battery_v: r.get(6)?,
                    load_l1_w: r.get(7)?,
                    load_l2_w: r.get(8)?,
                    cell_delta_mv: r.get(9)?,
                });
            }
            Ok(out)
        })
    }
    /// Return ordered raw telemetry tuples `(ts, pv_w, grid_w, load_w, battery_w, gen_w)` for Resample Totals.
    pub fn query_telemetry_for_resample(
        &self,
        from_ts: Option<i64>,
        to_ts: Option<i64>,
    ) -> Result<Vec<ResampleTelemetryRow>> {
        self.read(|conn| {
            let lo = from_ts.unwrap_or(0);
            let hi = to_ts.unwrap_or(i64::MAX);
            let mut stmt = conn.prepare_cached(
                "SELECT ts, pv_w, grid_w, load_w, battery_w
                 FROM telemetry_points
                 WHERE ts >= ?1 AND ts <= ?2
                 ORDER BY ts ASC",
            )?;
            let mut rows = stmt.query(params![lo, hi])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                out.push((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, 0.0));
            }
            Ok(out)
        })
    }
    /// Export history range as RFC 4180 CSV.
    pub fn export_history_csv(&self, from_ts: i64, to_ts: i64, step_s: i64) -> Result<String> {
        let pts = self.query_history(from_ts, to_ts, step_s)?;
        let mut csv = String::from(
            "timestamp_utc,pv_w,grid_w,load_w,battery_w,soc_pct,battery_v,load_l1_w,load_l2_w,cell_delta_mv\n",
        );
        for p in pts {
            let iso = DateTime::<Utc>::from_timestamp(p.ts, 0)
                .map(|d| d.to_rfc3339())
                .unwrap_or_else(|| p.ts.to_string());
            csv.push_str(&format!(
                "{iso},{:.1},{:.1},{:.1},{:.1},{:.1},{:.2},{:.1},{:.1},{:.0}\n",
                p.pv_w,
                p.grid_w,
                p.load_w,
                p.battery_w,
                p.soc_pct,
                p.battery_v,
                p.load_l1_w,
                p.load_l2_w,
                p.cell_delta_mv
            ));
        }
        Ok(csv)
    }
    /// Export daily energy & TOU financial ledger as RFC 4180 CSV.
    pub fn export_daily_totals_csv(&self, limit: usize) -> Result<String> {
        let days = self.query_daily_totals(limit)?;
        let mut csv = String::from(
            "date,pv_kwh,load_kwh,grid_import_kwh,grid_export_kwh,battery_charge_kwh,battery_discharge_kwh,generator_kwh,grid_import_cost_usd,grid_export_credit_usd,estimated_savings_usd\n",
        );
        for d in &days {
            csv.push_str(&format!(
                "{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.2},{:.2},{:.2}\n",
                d.date,
                d.pv_kwh,
                d.load_kwh,
                d.grid_import_kwh,
                d.grid_export_kwh,
                d.battery_charge_kwh,
                d.battery_discharge_kwh,
                d.generator_kwh,
                d.grid_import_cost_usd,
                d.grid_export_credit_usd,
                d.estimated_savings_usd
            ));
        }
        Ok(csv)
    }
}

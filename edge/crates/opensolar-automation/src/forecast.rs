use anyhow::{bail, Result};
use chrono::{DateTime, Datelike, NaiveDateTime, Timelike, Utc};
use opensolar_core::{
    ForecastConfig, ForecastHour, ForecastProvider, ForecastReport, PvArrayConfig,
};
use serde::Deserialize;
use std::time::Duration;

/// Fetch hourly per-MPPT PV forecast from Open-Meteo or Solcast, with automatic
/// clear-sky solar-geometry fallback so the Pi still forecasts when offline.
pub async fn fetch_pv_forecast(cfg: &ForecastConfig, tz_offset_hours: i32) -> ForecastReport {
    let now = Utc::now();
    if !cfg.enabled || cfg.arrays.is_empty() {
        return build_clear_sky_forecast(
            now,
            cfg,
            tz_offset_hours,
            "clear_sky_offline",
            Some("Forecast disabled or no PV arrays configured".into()),
        );
    }

    match cfg.provider {
        ForecastProvider::OpenMeteo => match fetch_open_meteo(now, cfg, tz_offset_hours).await {
            Ok(rep) => rep,
            Err(e) => {
                tracing::warn!("Open-Meteo forecast failed ({e}); using offline clear-sky model");
                build_clear_sky_forecast(
                    now,
                    cfg,
                    tz_offset_hours,
                    "clear_sky_fallback",
                    Some(format!(
                        "Offline clear-sky fallback (Open-Meteo unavailable: {e})"
                    )),
                )
            }
        },
        ForecastProvider::Solcast => match fetch_solcast(now, cfg, tz_offset_hours).await {
            Ok(rep) => rep,
            Err(e) => {
                tracing::warn!("Solcast forecast failed ({e}); using offline clear-sky model");
                build_clear_sky_forecast(
                    now,
                    cfg,
                    tz_offset_hours,
                    "clear_sky_fallback",
                    Some(format!(
                        "Offline clear-sky fallback (Solcast unavailable: {e})"
                    )),
                )
            }
        },
        ForecastProvider::ClearSkyOffline => build_clear_sky_forecast(
            now,
            cfg,
            tz_offset_hours,
            "clear_sky_offline",
            Some("100% local clear-sky solar geometry model (no internet required)".into()),
        ),
    }
}

#[derive(Deserialize)]
struct OpenMeteoResponse {
    hourly: OpenMeteoHourly,
}

#[derive(Deserialize)]
struct OpenMeteoHourly {
    time: Vec<String>,
    #[serde(default)]
    global_tilted_irradiance: Vec<Option<f64>>,
    #[serde(default)]
    shortwave_radiation: Vec<Option<f64>>,
    #[serde(default)]
    cloud_cover: Vec<Option<f64>>,
}

async fn fetch_open_meteo(
    now: DateTime<Utc>,
    cfg: &ForecastConfig,
    tz_offset_hours: i32,
) -> Result<ForecastReport> {
    // Phase 1.2: shared client; 8 s applied per request.
    let client = opensolar_core::shared_http_client();

    let mut per_hour_kw: Vec<f64> = Vec::new();
    let mut per_hour_irr: Vec<f64> = Vec::new();
    let mut per_hour_cloud: Vec<f64> = Vec::new();
    let mut timestamps: Vec<DateTime<Utc>> = Vec::new();

    for array in &cfg.arrays {
        // Open-Meteo azimuth convention: 0 = South, -90 = East, +90 = West
        let om_azimuth = ((array.azimuth_deg - 180.0 + 540.0) % 360.0) - 180.0;
        let url = format!(
            "https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}&hourly=global_tilted_irradiance,shortwave_radiation,cloud_cover&tilt={:.1}&azimuth={:.1}&forecast_days=2&timezone=GMT",
            cfg.latitude, cfg.longitude, array.tilt_deg, om_azimuth
        );
        let resp: OpenMeteoResponse = client
            .get(&url)
            .timeout(Duration::from_secs(8))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if resp.hourly.time.is_empty() {
            bail!("Empty Open-Meteo hourly series");
        }
        if timestamps.is_empty() {
            for t in &resp.hourly.time {
                let dt = NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M")
                    .map(|n| n.and_utc())
                    .unwrap_or(now);
                timestamps.push(dt);
            }
            per_hour_kw.resize(timestamps.len(), 0.0);
            per_hour_irr.resize(timestamps.len(), 0.0);
            per_hour_cloud.resize(timestamps.len(), 0.0);
        }

        for i in 0..timestamps.len().min(resp.hourly.time.len()) {
            let gti = resp
                .hourly
                .global_tilted_irradiance
                .get(i)
                .and_then(|v| *v)
                .or_else(|| resp.hourly.shortwave_radiation.get(i).and_then(|v| *v))
                .unwrap_or(0.0)
                .max(0.0);
            let cloud = resp
                .hourly
                .cloud_cover
                .get(i)
                .and_then(|v| *v)
                .unwrap_or(0.0);
            let kw = (gti / 1000.0) * array.kwp * array.efficiency;
            per_hour_kw[i] += kw;
            per_hour_irr[i] = per_hour_irr[i].max(gti);
            per_hour_cloud[i] = cloud;
        }
    }

    let hours: Vec<ForecastHour> = timestamps
        .into_iter()
        .enumerate()
        .map(|(i, ts)| {
            let local = ts + chrono::Duration::hours(tz_offset_hours as i64);
            let kw = (per_hour_kw[i] * 100.0).round() / 100.0;
            ForecastHour {
                timestamp: ts,
                local_hour: local.format("%m-%d %H:00").to_string(),
                expected_kw: kw,
                expected_kwh: kw,
                irradiance_w_m2: per_hour_irr[i].round(),
                cloud_cover_pct: per_hour_cloud[i].round(),
            }
        })
        .collect();

    Ok(summarize_forecast(
        now,
        cfg,
        tz_offset_hours,
        "open_meteo",
        hours,
        Some("Live Open-Meteo tilted plane-of-array irradiance forecast".into()),
    ))
}

#[derive(Deserialize)]
struct SolcastResponse {
    forecasts: Vec<SolcastPoint>,
}

#[derive(Deserialize)]
struct SolcastPoint {
    pv_estimate: f64,
    period_end: String,
}

async fn fetch_solcast(
    now: DateTime<Utc>,
    cfg: &ForecastConfig,
    tz_offset_hours: i32,
) -> Result<ForecastReport> {
    let api_key = cfg
        .solcast_api_key
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Solcast API key not configured"))?;
    let resource_id = cfg
        .solcast_resource_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Solcast resource_id not configured"))?;

    // Phase 1.2: shared client; 8 s applied per request.
    let client = opensolar_core::shared_http_client();
    let url = format!(
        "https://api.solcast.com.au/rooftop_sites/{resource_id}/forecasts?format=json&hours=48"
    );
    let resp: SolcastResponse = client
        .get(&url)
        .timeout(Duration::from_secs(8))
        .bearer_auth(api_key)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    // Solcast returns 30-minute periods; fold pairs into hourly kW/kWh buckets
    let mut by_hour: std::collections::BTreeMap<i64, (f64, usize)> =
        std::collections::BTreeMap::new();
    for pt in resp.forecasts {
        if let Ok(dt) = DateTime::parse_from_rfc3339(&pt.period_end) {
            let utc = dt.with_timezone(&Utc);
            let bucket = (utc.timestamp() / 3600) * 3600;
            let entry = by_hour.entry(bucket).or_insert((0.0, 0));
            entry.0 += pt.pv_estimate.max(0.0);
            entry.1 += 1;
        }
    }

    let hours: Vec<ForecastHour> = by_hour
        .into_iter()
        .take(48)
        .map(|(ts_s, (sum_kw, cnt))| {
            let ts = DateTime::<Utc>::from_timestamp(ts_s, 0).unwrap_or(now);
            let local = ts + chrono::Duration::hours(tz_offset_hours as i64);
            let kw = ((sum_kw / cnt.max(1) as f64) * 100.0).round() / 100.0;
            ForecastHour {
                timestamp: ts,
                local_hour: local.format("%m-%d %H:00").to_string(),
                expected_kw: kw,
                expected_kwh: kw,
                irradiance_w_m2: (kw * 100.0).round(),
                cloud_cover_pct: 0.0,
            }
        })
        .collect();

    Ok(summarize_forecast(
        now,
        cfg,
        tz_offset_hours,
        "solcast",
        hours,
        Some("Live Solcast rooftop PV forecast".into()),
    ))
}

/// Deterministic clear-sky tilted-array PV forecast using solar declination & hour-angle geometry.
pub fn build_clear_sky_forecast(
    now: DateTime<Utc>,
    cfg: &ForecastConfig,
    tz_offset_hours: i32,
    provider_used: &str,
    note: Option<String>,
) -> ForecastReport {
    let local_now = now + chrono::Duration::hours(tz_offset_hours as i64);
    let local_midnight = local_now
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc()
        - chrono::Duration::hours(tz_offset_hours as i64);

    let mut hours = Vec::with_capacity(48);
    for h_idx in 0..48 {
        let ts = local_midnight + chrono::Duration::hours(h_idx);
        let local = ts + chrono::Duration::hours(tz_offset_hours as i64);
        let day_of_year = local.ordinal() as f64;
        let solar_hour = local.hour() as f64 + 0.5;

        let mut total_kw = 0.0;
        let mut peak_irr = 0.0f64;

        for arr in &cfg.arrays {
            let poa = clear_sky_poa_irradiance(cfg.latitude, day_of_year, solar_hour, arr);
            peak_irr = peak_irr.max(poa);
            total_kw += (poa / 1000.0) * arr.kwp * arr.efficiency;
        }
        let kw = (total_kw * 100.0).round() / 100.0;
        hours.push(ForecastHour {
            timestamp: ts,
            local_hour: local.format("%m-%d %H:00").to_string(),
            expected_kw: kw,
            expected_kwh: kw,
            irradiance_w_m2: peak_irr.round(),
            cloud_cover_pct: 12.0,
        });
    }

    summarize_forecast(now, cfg, tz_offset_hours, provider_used, hours, note)
}

fn clear_sky_poa_irradiance(
    lat_deg: f64,
    day_of_year: f64,
    solar_hour: f64,
    arr: &PvArrayConfig,
) -> f64 {
    let lat = lat_deg.to_radians();
    // Solar declination angle (Cooper's equation)
    let decl =
        (23.45f64 * ((360.0 / 365.0) * (284.0 + day_of_year)).to_radians().sin()).to_radians();
    // Hour angle (15 deg per hour from solar noon)
    let ha = ((solar_hour - 12.0) * 15.0).to_radians();

    let sin_elev = lat.sin() * decl.sin() + lat.cos() * decl.cos() * ha.cos();
    if sin_elev <= 0.02 {
        return 0.0;
    }

    // Kasten-Young air mass & Meinel clear-sky DNI
    let am = 1.0 / (sin_elev + 0.15 * (sin_elev.asin().to_degrees() + 3.885).powf(-1.253));
    let dni = 1361.0 * 0.7f64.powf(am.powf(0.678));
    let dhi = 0.12 * dni * sin_elev;

    // Approximate solar azimuth
    let elev = sin_elev.asin();
    let cos_az = ((decl.sin() - lat.sin() * sin_elev) / (lat.cos() * elev.cos())).clamp(-1.0, 1.0);
    let mut sun_az = cos_az.acos();
    if ha > 0.0 {
        sun_az = 2.0 * std::f64::consts::PI - sun_az;
    }

    let tilt = arr.tilt_deg.to_radians();
    let panel_az = arr.azimuth_deg.to_radians();
    let cos_aoi =
        (sin_elev * tilt.cos() + elev.cos() * tilt.sin() * (sun_az - panel_az).cos()).max(0.0);

    let poa = dni * cos_aoi + dhi * (1.0 + tilt.cos()) * 0.5;
    poa.clamp(0.0, 1150.0)
}

fn summarize_forecast(
    now: DateTime<Utc>,
    cfg: &ForecastConfig,
    tz_offset_hours: i32,
    provider_used: &str,
    hours: Vec<ForecastHour>,
    note: Option<String>,
) -> ForecastReport {
    let local_now = now + chrono::Duration::hours(tz_offset_hours as i64);
    let today_date = local_now.date_naive();
    let tomorrow_date = today_date + chrono::Duration::days(1);

    let mut remaining_today = 0.0;
    let mut today_total = 0.0;
    let mut tomorrow_total = 0.0;
    let mut peak_kw_today = 0.0f64;

    for h in &hours {
        let local = h.timestamp + chrono::Duration::hours(tz_offset_hours as i64);
        let d = local.date_naive();
        if d == today_date {
            today_total += h.expected_kwh;
            peak_kw_today = peak_kw_today.max(h.expected_kw);
            if h.timestamp + chrono::Duration::hours(1) > now {
                remaining_today += h.expected_kwh;
            }
        } else if d == tomorrow_date {
            tomorrow_total += h.expected_kwh;
        }
    }

    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let total_array_kwp: f64 = cfg.arrays.iter().map(|a| a.kwp).sum();

    ForecastReport {
        provider_used: provider_used.to_string(),
        generated_at: now,
        latitude: cfg.latitude,
        longitude: cfg.longitude,
        total_array_kwp: r2(total_array_kwp),
        remaining_today_kwh: r2(remaining_today),
        today_total_kwh: r2(today_total),
        tomorrow_total_kwh: r2(tomorrow_total),
        peak_kw_today: r2(peak_kw_today),
        hours,
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn clear_sky_model_produces_realistic_diurnal_curve() {
        let cfg = ForecastConfig::default(); // 11.2 kWp total across South + West arrays
        let noon = Utc.with_ymd_and_hms(2026, 6, 21, 19, 0, 0).unwrap(); // 12:00 PDT
        let rep = build_clear_sky_forecast(noon, &cfg, -7, "clear_sky_offline", None);
        assert_eq!(rep.hours.len(), 48);
        assert!(rep.today_total_kwh > 35.0 && rep.today_total_kwh < 95.0);
        assert!(rep.tomorrow_total_kwh > 35.0);
        assert!(rep.remaining_today_kwh > 10.0 && rep.remaining_today_kwh < rep.today_total_kwh);
        assert!(rep.peak_kw_today > 5.0 && rep.peak_kw_today <= 12.0);
        // Midnight hour (index 0) should be 0 kW
        assert_eq!(rep.hours[0].expected_kw, 0.0);
    }
}

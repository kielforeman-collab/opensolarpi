use chrono::{DateTime, Duration, Timelike, Utc};
use opensolar_core::{SpotTariffPluginConfig, SpotTariffProvider};
use serde::{Deserialize, Serialize};
use std::time::Duration as StdDuration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotPriceSlot {
    pub start_utc: DateTime<Utc>,
    pub end_utc: DateTime<Utc>,
    pub hour_label: String,
    pub wholesale_per_kwh: f64,
    pub all_in_per_kwh: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotTariffSchedule {
    pub provider: SpotTariffProvider,
    pub zone: String,
    pub currency: String,
    pub fetched_at: DateTime<Utc>,
    pub source: String,
    /// True when no live market feed could be reached and the prices
    /// below are the offline duck-curve model, not market prices.
    /// The UI must show this honestly (never present the model as a
    /// live NordPool / EPEX / Octopus / Amber feed).
    pub fallback_active: bool,
    pub current_price_per_kwh: f64,
    pub min_price_per_kwh: f64,
    pub max_price_per_kwh: f64,
    pub avg_price_per_kwh: f64,
    pub cheapest_hours: Vec<String>,
    pub slots: Vec<SpotPriceSlot>,
}

/// Fetches dynamic spot electricity prices for EU/UK/AU markets:
/// - **NordPool** (`SE1..SE4`, `NO1..NO5`, `DK1..DK2`, `FI`)
/// - **EPEX Spot** (`DE-LU`, `FR`, `NL`, `AT`, `BE`)
/// - **Octopus Agile** (UK public half-hourly rates API)
/// - **Amber Electric** (AU NEM real-time API)
///
/// Automatically falls back to a realistic regional diurnal curve when offline or unauthenticated
/// so local automations and UI dashboards continue working without cloud dependencies.
pub async fn fetch_spot_tariff_schedule(cfg: &SpotTariffPluginConfig) -> SpotTariffSchedule {
    {
        let http = opensolar_core::shared_http_client();
        match cfg.provider {
            SpotTariffProvider::OctopusAgile => {
                if let Some(sched) = try_fetch_octopus_agile(&http, cfg).await {
                    return sched;
                }
            }
            SpotTariffProvider::AmberElectric => {
                if let Some(sched) = try_fetch_amber_electric(&http, cfg).await {
                    return sched;
                }
            }
            SpotTariffProvider::EpexSpot => {
                if let Some(sched) = try_fetch_epex_awattar(&http, cfg).await {
                    return sched;
                }
            }
            SpotTariffProvider::NordPool => {
                // NordPool public JSON endpoint varies by zone; use live Energy-Charts when available
                if let Some(sched) = try_fetch_energy_charts(&http, cfg).await {
                    return sched;
                }
            }
        }
    }

    synthetic_spot_schedule(cfg)
}

async fn try_fetch_octopus_agile(
    http: &reqwest::Client,
    cfg: &SpotTariffPluginConfig,
) -> Option<SpotTariffSchedule> {
    let region = if cfg.zone.trim().is_empty() {
        "C"
    } else {
        cfg.zone.trim()
    };
    let url = format!(
        "https://api.octopus.energy/v1/products/AGILE-24-10-01/electricity-tariffs/E-1R-AGILE-24-10-01-{region}/standard-unit-rates/?page_size=48"
    );
    let resp = http
        .get(&url)
        .timeout(StdDuration::from_secs(4))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: serde_json::Value = resp.json().await.ok()?;
    let results = body.get("results")?.as_array()?;
    let mut slots = Vec::new();
    for item in results.iter().take(48) {
        let valid_from = item.get("valid_from")?.as_str()?;
        let valid_to = item.get("valid_to")?.as_str()?;
        let start = DateTime::parse_from_rfc3339(valid_from)
            .ok()?
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339(valid_to)
            .ok()?
            .with_timezone(&Utc);
        let pence = item.get("value_inc_vat")?.as_f64()?;
        let gbp = (pence / 100.0 * 10000.0).round() / 10000.0;
        let all_in = ((gbp + cfg.surcharge_per_kwh) * 10000.0).round() / 10000.0;
        slots.push(SpotPriceSlot {
            hour_label: start.format("%H:%M").to_string(),
            start_utc: start,
            end_utc: end,
            wholesale_per_kwh: gbp,
            all_in_per_kwh: all_in,
        });
    }
    slots.sort_by_key(|s| s.start_utc);
    if slots.is_empty() {
        return None;
    }
    Some(summarize_schedule(
        cfg,
        "live:octopus-agile-api".into(),
        "GBP".into(),
        slots,
    ))
}

async fn try_fetch_amber_electric(
    http: &reqwest::Client,
    cfg: &SpotTariffPluginConfig,
) -> Option<SpotTariffSchedule> {
    let token = cfg.api_token.as_deref()?.trim();
    if token.is_empty() {
        return None;
    }
    let sites_resp = http
        .get("https://api.amber.com.au/v1/sites")
        .timeout(StdDuration::from_secs(4))
        .bearer_auth(token)
        .send()
        .await
        .ok()?;
    if !sites_resp.status().is_success() {
        return None;
    }
    let sites: serde_json::Value = sites_resp.json().await.ok()?;
    let site_id = sites.as_array()?.first()?.get("id")?.as_str()?;
    let url = format!("https://api.amber.com.au/v1/sites/{site_id}/prices/current?next=24");
    let resp = http
        .get(&url)
        .timeout(StdDuration::from_secs(4))
        .bearer_auth(token)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let items: serde_json::Value = resp.json().await.ok()?;
    let mut slots = Vec::new();
    for item in items.as_array()? {
        if item.get("channelType").and_then(|v| v.as_str()) != Some("general") {
            continue;
        }
        let start = DateTime::parse_from_rfc3339(item.get("startTime")?.as_str()?)
            .ok()?
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339(item.get("endTime")?.as_str()?)
            .ok()?
            .with_timezone(&Utc);
        let cents = item.get("perKwh")?.as_f64()?;
        let aud = (cents / 100.0 * 10000.0).round() / 10000.0;
        let all_in = ((aud + cfg.surcharge_per_kwh) * 10000.0).round() / 10000.0;
        slots.push(SpotPriceSlot {
            hour_label: start.format("%H:%M").to_string(),
            start_utc: start,
            end_utc: end,
            wholesale_per_kwh: aud,
            all_in_per_kwh: all_in,
        });
    }
    if slots.is_empty() {
        return None;
    }
    Some(summarize_schedule(
        cfg,
        "live:amber-electric-api".into(),
        "AUD".into(),
        slots,
    ))
}

async fn try_fetch_epex_awattar(
    http: &reqwest::Client,
    cfg: &SpotTariffPluginConfig,
) -> Option<SpotTariffSchedule> {
    let url = if cfg.zone.eq_ignore_ascii_case("AT") {
        "https://api.awattar.at/v1/marketdata"
    } else {
        "https://api.awattar.de/v1/marketdata"
    };
    let resp = http
        .get(url)
        .timeout(StdDuration::from_secs(4))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: serde_json::Value = resp.json().await.ok()?;
    let mut slots = Vec::new();
    for item in body.get("data")?.as_array()?.iter().take(24) {
        let start_ms = item.get("start_timestamp")?.as_i64()?;
        let end_ms = item.get("end_timestamp")?.as_i64()?;
        let eur_mwh = item.get("marketprice")?.as_f64()?;
        let start = DateTime::from_timestamp_millis(start_ms)?;
        let end = DateTime::from_timestamp_millis(end_ms)?;
        let wholesale = (eur_mwh / 1000.0 * 10000.0).round() / 10000.0;
        let all_in = ((wholesale + cfg.surcharge_per_kwh) * 10000.0).round() / 10000.0;
        slots.push(SpotPriceSlot {
            hour_label: start.format("%H:%M").to_string(),
            start_utc: start,
            end_utc: end,
            wholesale_per_kwh: wholesale,
            all_in_per_kwh: all_in,
        });
    }
    if slots.is_empty() {
        return None;
    }
    Some(summarize_schedule(
        cfg,
        "live:epex-awattar".into(),
        "EUR".into(),
        slots,
    ))
}

async fn try_fetch_energy_charts(
    http: &reqwest::Client,
    cfg: &SpotTariffPluginConfig,
) -> Option<SpotTariffSchedule> {
    let bzn = if cfg.zone.trim().is_empty() {
        "SE3"
    } else {
        cfg.zone.trim()
    };
    let url = format!("https://api.energy-charts.info/price?bzn={bzn}");
    let resp = http
        .get(&url)
        .timeout(StdDuration::from_secs(4))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: serde_json::Value = resp.json().await.ok()?;
    let times = body.get("unix_seconds")?.as_array()?;
    let prices = body.get("price")?.as_array()?;
    let mut slots = Vec::new();
    for (t, p) in times.iter().zip(prices.iter()).take(24) {
        let ts = t.as_i64()?;
        let eur_mwh = p.as_f64()?;
        let start = DateTime::from_timestamp(ts, 0)?;
        let end = start + Duration::hours(1);
        let wholesale = (eur_mwh / 1000.0 * 10000.0).round() / 10000.0;
        let all_in = ((wholesale + cfg.surcharge_per_kwh) * 10000.0).round() / 10000.0;
        slots.push(SpotPriceSlot {
            hour_label: start.format("%H:%M").to_string(),
            start_utc: start,
            end_utc: end,
            wholesale_per_kwh: wholesale,
            all_in_per_kwh: all_in,
        });
    }
    if slots.is_empty() {
        return None;
    }
    Some(summarize_schedule(
        cfg,
        "live:nordpool-energy-charts".into(),
        cfg.currency.clone(),
        slots,
    ))
}

/// Deterministic offline 24h spot curve representing realistic renewable duck-curve pricing
/// (low overnight wind + solar midday dip + 17:00–20:00 evening peak).
pub fn synthetic_spot_schedule(cfg: &SpotTariffPluginConfig) -> SpotTariffSchedule {
    let now = Utc::now();
    let day_start = now
        .with_minute(0)
        .and_then(|t| t.with_second(0))
        .and_then(|t| t.with_nanosecond(0))
        .unwrap_or(now)
        - Duration::hours(now.hour() as i64);

    let (base, amp, default_currency) = match cfg.provider {
        SpotTariffProvider::NordPool => (0.065, 0.055, "EUR"),
        SpotTariffProvider::EpexSpot => (0.095, 0.085, "EUR"),
        SpotTariffProvider::OctopusAgile => (0.145, 0.125, "GBP"),
        SpotTariffProvider::AmberElectric => (0.120, 0.140, "AUD"),
    };

    let mut slots = Vec::with_capacity(24);
    for h in 0..24u32 {
        let start = day_start + Duration::hours(h as i64);
        let end = start + Duration::hours(1);
        // Duck curve: cheap 01-05 (wind) & 11-14 (solar), high 17-20 (evening ramp)
        let shape: f64 = match h {
            0..=4 => -0.55,
            5..=7 => 0.15,
            8..=10 => 0.25,
            11..=14 => -0.75,
            15..=16 => 0.20,
            17..=20 => 1.15,
            21..=22 => 0.35,
            _ => -0.25,
        };
        let wholesale = ((base + amp * shape) * 10000.0_f64).round() / 10000.0;
        let all_in = ((wholesale + cfg.surcharge_per_kwh) * 10000.0).round() / 10000.0;
        slots.push(SpotPriceSlot {
            hour_label: format!("{h:02}:00"),
            start_utc: start,
            end_utc: end,
            wholesale_per_kwh: wholesale,
            all_in_per_kwh: all_in,
        });
    }

    let currency = if cfg.currency.trim().is_empty() {
        default_currency.to_string()
    } else {
        cfg.currency.clone()
    };

    summarize_schedule(cfg, "offline-model".into(), currency, slots)
}

fn summarize_schedule(
    cfg: &SpotTariffPluginConfig,
    source: String,
    currency: String,
    slots: Vec<SpotPriceSlot>,
) -> SpotTariffSchedule {
    let now = Utc::now();
    let current = slots
        .iter()
        .find(|s| now >= s.start_utc && now < s.end_utc)
        .or_else(|| slots.first())
        .map(|s| s.all_in_per_kwh)
        .unwrap_or(0.0);

    let min_p = slots
        .iter()
        .map(|s| s.all_in_per_kwh)
        .fold(f64::INFINITY, f64::min);
    let max_p = slots
        .iter()
        .map(|s| s.all_in_per_kwh)
        .fold(f64::NEG_INFINITY, f64::max);
    let avg_p = if slots.is_empty() {
        0.0
    } else {
        slots.iter().map(|s| s.all_in_per_kwh).sum::<f64>() / slots.len() as f64
    };

    let mut ranked = slots.clone();
    ranked.sort_by(|a, b| a.all_in_per_kwh.total_cmp(&b.all_in_per_kwh));
    let cheapest_hours = ranked.into_iter().take(4).map(|s| s.hour_label).collect();

    SpotTariffSchedule {
        provider: cfg.provider,
        zone: cfg.zone.clone(),
        currency,
        fetched_at: now,
        source: source.clone(),
        // Only a `live:*` source is a real market feed; the
        // `offline-model` duck curve (and any other non-live source)
        // is a fallback estimate.
        fallback_active: !source.starts_with("live:"),
        current_price_per_kwh: (current * 10000.0).round() / 10000.0,
        min_price_per_kwh: (min_p * 10000.0).round() / 10000.0,
        max_price_per_kwh: (max_p * 10000.0).round() / 10000.0,
        avg_price_per_kwh: (avg_p * 10000.0).round() / 10000.0,
        cheapest_hours,
        slots,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_spot_schedule_produces_24h_duck_curve() {
        let cfg = SpotTariffPluginConfig {
            enabled: true,
            provider: SpotTariffProvider::NordPool,
            zone: "SE3".into(),
            currency: "EUR".into(),
            api_token: None,
            surcharge_per_kwh: 0.05,
        };
        let sched = synthetic_spot_schedule(&cfg);
        assert_eq!(sched.slots.len(), 24);
        assert!(sched.min_price_per_kwh < sched.max_price_per_kwh);
        assert_eq!(sched.cheapest_hours.len(), 4);
        // Midday solar dip should be among cheapest hours
        assert!(sched
            .cheapest_hours
            .iter()
            .any(|h| h == "12:00" || h == "13:00"));
        // The synthetic schedule IS the offline fallback — it must say so.
        assert_eq!(sched.source, "offline-model");
        assert!(sched.fallback_active);
    }

    #[test]
    fn live_source_is_not_a_fallback_but_anything_else_is() {
        let cfg = SpotTariffPluginConfig {
            enabled: true,
            provider: SpotTariffProvider::NordPool,
            zone: "SE3".into(),
            currency: "EUR".into(),
            api_token: None,
            surcharge_per_kwh: 0.0,
        };
        let slots = vec![SpotPriceSlot {
            start_utc: Utc::now(),
            end_utc: Utc::now() + Duration::hours(1),
            hour_label: "00:00".into(),
            wholesale_per_kwh: 0.1,
            all_in_per_kwh: 0.1,
        }];
        let live = summarize_schedule(
            &cfg,
            "live:octopus-agile-api".into(),
            "GBP".into(),
            slots.clone(),
        );
        assert!(!live.fallback_active);
        let model = summarize_schedule(&cfg, "offline-model".into(), "EUR".into(), slots);
        assert!(model.fallback_active);
    }
}

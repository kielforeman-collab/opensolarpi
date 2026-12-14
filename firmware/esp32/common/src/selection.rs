//! Brand selection: which inverter and battery brands the panel polls.
//!
//! The picker's lists are the generated registries
//! (`inverters::BRANDS` / `batteries::BRANDS`, from the YAML
//! `panel_*_order` fields) — designed-for brands first, then the
//! honest stubs. A selection is just two registry keys; the variant
//! crates persist them (NVS keys `inv_brand` / `batt_brand`, the same
//! namespace slint already uses for its other settings) and hand them
//! to the gateway/scanner. Default is the reference install,
//! ruixu/ruixu, so an unconfigured panel behaves exactly as the
//! hardcoded build did.
//!
//! Honesty rules, from the support-level data:
//! - A stub brand (no panel register table) stays selectable and
//!   shows as a stub: the gateway gives it one probe slot and
//!   decodes nothing, so readings stay "—", never invented.
//! - A via-inverter / charge-table battery is not on the pack bus
//!   (`PackAccess::NotOnPackBus`): selecting it polls no pack slots;
//!   battery readings come from the inverter domain where the
//!   inverter map reports them, else stay "—".
//! - A no-RTU inverter (Victron/Schneider, Modbus TCP brands)
//!   resolves to its own documented profile with `rtu: None`; the
//!   panel has no TCP transport, so its readings stay "—" until one
//!   exists. The picker tag says so.
//!
//! Read-only throughout; the generator stays locked regardless of
//! the brands picked (no Modbus generator register exists — see the
//! profiles crate docs).

use crate::batteries::{self, PackAccess, Profile, Support};
use crate::inverters;

/// NVS key for the selected inverter brand key.
pub const NVS_KEY_INVERTER: &str = "inv_brand";
/// NVS key for the selected battery brand key.
pub const NVS_KEY_BATTERY: &str = "batt_brand";

/// The reference install — the default selection.
pub const DEFAULT_INVERTER: &str = "ruixu";
/// The reference install — the default selection.
pub const DEFAULT_BATTERY: &str = "ruixu";

/// The installed brands: one registry key per bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrandSelection {
    /// Inverter brand key (in `inverters::BRANDS`).
    pub inverter: &'static str,
    /// Battery brand key (in `batteries::BRANDS`).
    pub battery: &'static str,
}

impl Default for BrandSelection {
    fn default() -> Self {
        Self {
            inverter: DEFAULT_INVERTER,
            battery: DEFAULT_BATTERY,
        }
    }
}

impl BrandSelection {
    /// A selection from stored/user keys. Unknown keys (a brand
    /// removed from the registry, corrupt NVS) fall back to the
    /// reference brand for that bus — never to an unpollable state.
    pub fn from_keys(inverter: Option<&str>, battery: Option<&str>) -> Self {
        // Migration: panels that stored the SUNON 12 under its old
        // (wrong-identity) picker key "deye" keep their selection
        // under the renamed "sunon12" key instead of falling back.
        let inverter = match inverter {
            Some("deye") => Some("sunon12"),
            other => other,
        };
        Self {
            inverter: valid_key(inverters::BRANDS, inverter, DEFAULT_INVERTER),
            battery: valid_key(batteries::BRANDS, battery, DEFAULT_BATTERY),
        }
    }

    /// The selected inverter's profile.
    pub fn inverter_profile(&self) -> &'static Profile {
        inverters::profile(self.inverter).expect("selection keys are registry-validated")
    }

    /// The selected battery's profile.
    pub fn battery_profile(&self) -> &'static Profile {
        batteries::profile(self.battery).expect("selection keys are registry-validated")
    }

    /// Advance the inverter pick by `dir` (+1 / -1), wrapping.
    pub fn cycle_inverter(&mut self, dir: i32) {
        self.inverter = cycle(inverters::BRANDS, self.inverter, dir);
    }

    /// Advance the battery pick by `dir` (+1 / -1), wrapping.
    pub fn cycle_battery(&mut self, dir: i32) {
        self.battery = cycle(batteries::BRANDS, self.battery, dir);
    }

    /// Picker row text for the inverter: display name + support tag.
    pub fn inverter_label(&self) -> String {
        label(self.inverter_profile())
    }

    /// Picker row text for the battery: display name + support tag.
    pub fn battery_label(&self) -> String {
        label(self.battery_profile())
    }

    /// Inverter picker text fitted to `max_chars` (name truncated,
    /// support tag always kept whole — it is the honesty part).
    pub fn inverter_label_fit(&self, max_chars: usize) -> String {
        label_fit(self.inverter_profile(), max_chars)
    }

    /// Battery picker text fitted to `max_chars`.
    pub fn battery_label_fit(&self, max_chars: usize) -> String {
        label_fit(self.battery_profile(), max_chars)
    }

    /// Display name alone, fitted — for narrow drawer rows that put
    /// the support tag on the kind line instead.
    pub fn inverter_name_fit(&self, max_chars: usize) -> String {
        name_fit(self.inverter_profile(), max_chars)
    }

    pub fn battery_name_fit(&self, max_chars: usize) -> String {
        name_fit(self.battery_profile(), max_chars)
    }

    /// Short model name for inverter card titles — brand-aware, so
    /// a Sunon install never reads "RX-12K" (audit bug, Dec 13).
    pub fn inverter_model_short(&self) -> &'static str {
        match self.inverter {
            "sunon12" => "SUNON 12",
            "eg4" => "12000XP",
            "victron" => "GX",
            "schneider" => "XW 6048",
            _ => "RX-12K",
        }
    }

    pub fn inverter_support_tag(&self) -> &'static str {
        support_tag(self.inverter_profile())
    }

    pub fn battery_support_tag(&self) -> &'static str {
        support_tag(self.battery_profile())
    }
}

fn valid_key(brands: &[&'static str], key: Option<&str>, default: &'static str) -> &'static str {
    match key {
        Some(k) => brands.iter().copied().find(|b| *b == k).unwrap_or(default),
        None => default,
    }
}

fn cycle(brands: &[&'static str], current: &str, dir: i32) -> &'static str {
    let i = brands.iter().position(|b| *b == current).unwrap_or(0) as i32;
    let n = brands.len() as i32;
    brands[(i + dir).rem_euclid(n) as usize]
}

/// The honest support tag shown beside a brand in the picker.
pub fn support_tag(p: &Profile) -> &'static str {
    match p.support {
        Support::Documented if p.rtu.is_none() && !p.registers.is_empty() => "NO RTU - TCP ONLY",
        Support::Documented => "DOCUMENTED",
        Support::ViaInverter => "VIA INVERTER",
        Support::ChargeTable => "CHARGE TABLE",
        Support::Stub => "STUB - NO MAP",
    }
}

fn label(p: &Profile) -> String {
    format!("{} · {}", p.name, support_tag(p))
}

fn name_fit(p: &Profile, max_chars: usize) -> String {
    if p.name.chars().count() <= max_chars {
        return p.name.to_string();
    }
    let keep: String = p.name.chars().take(max_chars.saturating_sub(2)).collect();
    format!("{}..", keep.trim_end())
}

fn label_fit(p: &Profile, max_chars: usize) -> String {
    let full = label(p);
    if full.chars().count() <= max_chars {
        return full;
    }
    let tag = support_tag(p);
    let keep = max_chars.saturating_sub(tag.chars().count() + 5);
    let name: String = p.name.chars().take(keep).collect();
    format!("{}.. · {}", name.trim_end(), tag)
}

/// True when selecting this battery polls the pack bus at all.
/// Via-inverter / charge-table brands are `NotOnPackBus`: no pack
/// slots, readings via the inverter domain or "—".
pub fn battery_on_pack_bus(p: &Profile) -> bool {
    p.pack_access != PackAccess::NotOnPackBus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_reference_install() {
        let s = BrandSelection::default();
        assert_eq!((s.inverter, s.battery), ("ruixu", "ruixu"));
        assert_eq!(BrandSelection::from_keys(None, None), s);
    }

    #[test]
    fn stored_keys_round_trip_and_fall_back() {
        // Persistence round-trip: keys out, same selection back in.
        let s = BrandSelection::from_keys(Some("sunon12"), Some("sok"));
        assert_eq!((s.inverter, s.battery), ("sunon12", "sok"));
        let back = BrandSelection::from_keys(Some(s.inverter), Some(s.battery));
        assert_eq!(back, s);
        // Migration: the SUNON 12's old picker key still resolves.
        let s = BrandSelection::from_keys(Some("deye"), Some("ruixu"));
        assert_eq!(s.inverter, "sunon12");
        // Unknown / removed brands fall back per-bus, not wholesale.
        let s = BrandSelection::from_keys(Some("nope"), Some("sok"));
        assert_eq!((s.inverter, s.battery), ("ruixu", "sok"));
        let s = BrandSelection::from_keys(Some("sunon12"), Some("tesla"));
        assert_eq!((s.inverter, s.battery), ("sunon12", "ruixu"));
    }

    #[test]
    fn cycling_wraps_the_registry() {
        let mut s = BrandSelection::default();
        s.cycle_inverter(1);
        assert_eq!(s.inverter, "sunon12");
        s.cycle_inverter(-1);
        assert_eq!(s.inverter, "ruixu");
        s.cycle_inverter(-1);
        assert_eq!(s.inverter, *inverters::BRANDS.last().unwrap());
        s.cycle_battery(1);
        assert_eq!(s.battery, batteries::BRANDS[1]);
        // A full lap returns to the start.
        for _ in 0..batteries::BRANDS.len() {
            s.cycle_battery(1);
        }
        assert_eq!(s.battery, batteries::BRANDS[1]);
    }

    #[test]
    fn stub_and_via_inverter_brands_present_honestly() {
        // EG4 inverter: stub, no table, tag says so.
        let s = BrandSelection::from_keys(Some("eg4"), Some("eg4"));
        assert!(s.inverter_profile().registers.is_empty());
        assert_eq!(support_tag(s.inverter_profile()), "STUB - NO MAP");
        assert!(s.inverter_label().contains("STUB"));
        // EG4 battery: read via the inverter, not on the pack bus.
        assert_eq!(support_tag(s.battery_profile()), "VIA INVERTER");
        assert!(!battery_on_pack_bus(s.battery_profile()));
        // Victron inverter: documented but TCP-only on this panel.
        let s = BrandSelection::from_keys(Some("victron"), None);
        assert_eq!(support_tag(s.inverter_profile()), "NO RTU - TCP ONLY");
        // Long names truncate, the support tag never does.
        let s = BrandSelection::from_keys(None, Some("victron"));
        let fit = s.battery_label_fit(32);
        assert!(fit.chars().count() <= 32, "{fit}");
        assert!(fit.ends_with("STUB - NO MAP"), "{fit}");
        // Reference brands are documented and pollable.
        let s = BrandSelection::default();
        assert_eq!(support_tag(s.inverter_profile()), "DOCUMENTED");
        assert!(battery_on_pack_bus(s.battery_profile()));
    }
}

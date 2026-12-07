use anyhow::{Context, Result};
use opensolar_core::DeviceProfile;
use std::collections::BTreeMap;
use std::path::Path;

const BUILTIN_PROFILES: &[&str] = &[
    // Inverters
    include_str!("../../../profiles/inverters/ruixu_rx12k_saj_h2.yaml"),
    include_str!("../../../profiles/inverters/eg4_12000xp_luxpower.yaml"),
    include_str!("../../../profiles/inverters/eg4_18kpv_flexboss_luxpower.yaml"),
    include_str!("../../../profiles/inverters/deye_sunsynk_solark_15k.yaml"),
    include_str!("../../../profiles/inverters/growatt_sph_spf.yaml"),
    include_str!("../../../profiles/inverters/srne_powmr_sungoldpower.yaml"),
    include_str!("../../../profiles/inverters/voltronic_axpert_max.yaml"),
    include_str!("../../../profiles/inverters/solis_s6_hybrid.yaml"),
    include_str!("../../../profiles/inverters/goodwe_et_eh.yaml"),
    include_str!("../../../profiles/inverters/victron_venus_vebus.yaml"),
    // Standalone DC MPPT Charge Controllers
    include_str!("../../../profiles/inverters/epever_tracer_mppt.yaml"),
    include_str!("../../../profiles/inverters/midnite_classic_mppt.yaml"),
    // Battery BMS
    include_str!("../../../profiles/batteries/ruixu_lithi2_16.yaml"),
    include_str!("../../../profiles/batteries/ruixu_rxlfp48100.yaml"),
    include_str!("../../../profiles/batteries/eg4_lls.yaml"),
    include_str!("../../../profiles/batteries/pylontech_us5000.yaml"),
    include_str!("../../../profiles/batteries/jk_bms_modbus.yaml"),
    include_str!("../../../profiles/batteries/seplos_v3_bms.yaml"),
    include_str!("../../../profiles/batteries/jbd_daly_16s_bms.yaml"),
    // Smart Meters
    include_str!("../../../profiles/meters/shelly_pro_3em_modbus.yaml"),
];

/// Registry of built-in and user-supplied YAML device profiles.
#[derive(Debug, Default)]
pub struct ProfileRegistry {
    profiles: BTreeMap<String, DeviceProfile>,
}

impl ProfileRegistry {
    pub fn load(extra_dir: Option<&Path>) -> Result<Self> {
        let mut reg = Self::default();
        for raw in BUILTIN_PROFILES {
            let prof: DeviceProfile =
                serde_yaml::from_str(raw).context("Failed parsing built-in YAML profile")?;
            reg.profiles.insert(prof.id.clone(), prof);
        }

        if let Some(dir) = extra_dir {
            if dir.exists() {
                reg.load_dir_recursive(dir)?;
            }
        }
        Ok(reg)
    }

    fn load_dir_recursive(&mut self, dir: &Path) -> Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                self.load_dir_recursive(&path)?;
            } else if matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("yaml" | "yml")
            ) {
                let text = std::fs::read_to_string(&path)?;
                match Self::validate_profile_yaml_ex(&text, true) {
                    Ok(prof) => {
                        tracing::info!(
                            "Loaded external profile {} from {}",
                            prof.id,
                            path.display()
                        );
                        self.profiles.insert(prof.id.clone(), prof);
                    }
                    Err(e) => {
                        tracing::warn!("Skipping invalid external profile {}: {e}", path.display());
                    }
                }
            }
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&DeviceProfile> {
        self.profiles.get(id)
    }

    pub fn list(&self) -> Vec<&DeviceProfile> {
        self.profiles.values().collect()
    }

    /// Validates a YAML profile string (non-custom context).
    pub fn validate_profile_yaml(raw_yaml: &str) -> Result<DeviceProfile> {
        Self::validate_profile_yaml_ex(raw_yaml, false)
    }

    /// Validates a YAML profile string with full safety invariants:
    /// - Valid slug `id`, non-empty `read_blocks` and `metrics`
    /// - Every metric address covered by a declared `read_block`
    /// - If `is_custom_writable_dir == true`, refuses `register_map_verified: true`
    /// - If `register_map_verified: true`, requires a non-empty `source_reference`
    /// - Every setting address must fall inside a declared `read_block` with `scale != 0` and `min <= max`
    pub fn validate_profile_yaml_ex(
        raw_yaml: &str,
        is_custom_writable_dir: bool,
    ) -> Result<DeviceProfile> {
        let prof: DeviceProfile =
            serde_yaml::from_str(raw_yaml).context("YAML syntax or schema error")?;
        if prof.id.trim().is_empty()
            || prof.id.contains('/')
            || prof.id.contains("..")
            || prof.id.contains(' ')
        {
            anyhow::bail!("Profile `id` must be a non-empty slug without spaces or path separators");
        }
        if prof.register_map_verified && is_custom_writable_dir {
            anyhow::bail!(
                "Custom writable profile `{}` cannot set `register_map_verified: true`",
                prof.id
            );
        }
        if prof.register_map_verified && prof.source_reference.trim().is_empty() {
            anyhow::bail!(
                "Profile `{}` sets `register_map_verified: true` without a `source_reference` citing the OEM manual",
                prof.id
            );
        }
        if prof.read_blocks.is_empty() {
            anyhow::bail!("Profile `{}` must define at least one read_block", prof.id);
        }
        if prof.metrics.is_empty() {
            anyhow::bail!("Profile `{}` must define at least one metric", prof.id);
        }
        for metric in &prof.metrics {
            let covered = prof.read_blocks.iter().any(|b| {
                b.space == metric.space
                    && metric.address >= b.start
                    && metric.address < b.start.saturating_add(b.count)
            });
            if !covered {
                anyhow::bail!(
                    "Metric `{}` at {:?}:{} is not covered by any read_block",
                    metric.field,
                    metric.space,
                    metric.address
                );
            }
        }
        for block in &prof.settings_blocks {
            if block.space != opensolar_core::RegisterSpace::Holding {
                anyhow::bail!(
                    "Settings block `{}` must use `space: holding`",
                    block.name
                );
            }
            if block.count == 0 || block.count > 125 {
                anyhow::bail!(
                    "Settings block `{}` count {} must be in 1..=125",
                    block.name,
                    block.count
                );
            }
        }
        for setting in &prof.settings {
            if !setting.scale.is_finite() || setting.scale == 0.0 {
                anyhow::bail!(
                    "Setting `{}` has invalid scale {} (must be finite and non-zero)",
                    setting.key,
                    setting.scale
                );
            }
            if let (Some(min), Some(max)) = (setting.min, setting.max) {
                if min > max {
                    anyhow::bail!(
                        "Setting `{}` has inverted bounds (min {min} > max {max})",
                        setting.key
                    );
                }
            }
            let covered = prof
                .read_blocks
                .iter()
                .chain(prof.settings_blocks.iter())
                .any(|b| {
                    b.space == opensolar_core::RegisterSpace::Holding
                        && setting.address >= b.start
                        && setting.address < b.start.saturating_add(b.count)
                });
            if !covered {
                anyhow::bail!(
                    "Setting `{}` at Holding:{} is not covered by any declared holding read_block or settings_block",
                    setting.key,
                    setting.address
                );
            }
        }
        Ok(prof)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_builtin_flagship_and_ecosystem_profiles() {
        let reg = ProfileRegistry::load(None).unwrap();
        assert!(
            reg.list().len() >= 19,
            "expected at least 19 built-in profiles, got {}",
            reg.list().len()
        );

        let expected = [
            "ruixu_rx12k_saj_h2",
            "eg4_12000xp_luxpower",
            "eg4_18kpv_flexboss_luxpower",
            "deye_sunsynk_solark_15k",
            "growatt_sph_spf",
            "srne_powmr_sungoldpower",
            "voltronic_axpert_max",
            "solis_s6_hybrid",
            "goodwe_et_eh",
            "victron_venus_vebus",
            "epever_tracer_mppt",
            "midnite_classic_mppt",
            "ruixu_lithi2_16",
            "ruixu_rxlfp48100",
            "eg4_lls_bms",
            "pylontech_us5000",
            "jk_bms_modbus",
            "seplos_v3_bms",
            "jbd_daly_16s_bms",
            "shelly_pro_3em_modbus",
        ];

        for id in expected {
            let prof = reg
                .get(id)
                .unwrap_or_else(|| panic!("missing built-in profile: {id}"));
            assert!(!prof.read_blocks.is_empty(), "{id} has no read_blocks");
            assert!(!prof.metrics.is_empty(), "{id} has no metrics");
            for metric in &prof.metrics {
                let covered = prof.read_blocks.iter().any(|b| {
                    b.space == metric.space
                        && metric.address >= b.start
                        && metric.address < b.start.saturating_add(b.count)
                });
                assert!(
                    covered,
                    "profile {id} metric `{}` at {:?}:{} is not covered by any read_block",
                    metric.field, metric.space, metric.address
                );
            }
        }

        for raw in BUILTIN_PROFILES {
            let prof = ProfileRegistry::validate_profile_yaml(raw)
                .expect("every shipped built-in YAML profile must pass validate_profile_yaml");
            assert!(
                !prof.register_map_verified,
                "shipped profile `{}` should remain unverified until bench-tested",
                prof.id
            );
        }

        // Explicitly verify both flagship profiles pass both standard and custom-dir validation
        let rx12k = include_str!("../../../profiles/inverters/ruixu_rx12k_saj_h2.yaml");
        let eg4 = include_str!("../../../profiles/inverters/eg4_12000xp_luxpower.yaml");
        assert!(ProfileRegistry::validate_profile_yaml_ex(rx12k, true).is_ok());
        assert!(ProfileRegistry::validate_profile_yaml_ex(eg4, true).is_ok());
    }

    #[test]
    fn profile_validation_enforces_source_reference_custom_dir_and_setting_bounds() {
        let base_ok = r#"
id: test_verified_inv
vendor: TestVendor
model: ModelX
kind: inverter
register_map_verified: true
source_reference: "TestVendor Modbus Manual Rev 2.1, pp. 14-18"
transport_defaults: {}
read_blocks:
  - name: main_block
    space: holding
    start: 100
    count: 10
metrics:
  - field: pv_power_w
    space: holding
    address: 100
    data_type: u16
    scale: 1.0
settings:
  - key: charge_current_a
    label: Charge Current
    category: charging
    address: 105
    data_type: u16
    scale: 1.0
    min: 0.0
    max: 100.0
"#;
        // Valid non-custom verified profile passes
        assert!(ProfileRegistry::validate_profile_yaml_ex(base_ok, false).is_ok());

        // Custom writable dir MUST refuse register_map_verified: true
        assert!(ProfileRegistry::validate_profile_yaml_ex(base_ok, true).is_err());

        // Verified profile without source_reference MUST fail
        let no_ref = base_ok.replace(
            "source_reference: \"TestVendor Modbus Manual Rev 2.1, pp. 14-18\"",
            "source_reference: \"\"",
        );
        assert!(ProfileRegistry::validate_profile_yaml_ex(&no_ref, false).is_err());

        // Setting with inverted bounds (min > max) MUST fail
        let bad_bounds = base_ok.replace("min: 0.0\n    max: 100.0", "min: 200.0\n    max: 100.0");
        assert!(ProfileRegistry::validate_profile_yaml_ex(&bad_bounds, false).is_err());

        // Setting with scale == 0 MUST fail
        let zero_scale = base_ok.replace("    scale: 1.0\n    min: 0.0", "    scale: 0.0\n    min: 0.0");
        assert!(ProfileRegistry::validate_profile_yaml_ex(&zero_scale, false).is_err());

        // Setting address outside declared read_block MUST fail
        let outside_block = base_ok.replace("address: 105", "address: 500");
        assert!(ProfileRegistry::validate_profile_yaml_ex(&outside_block, false).is_err());
    }
}

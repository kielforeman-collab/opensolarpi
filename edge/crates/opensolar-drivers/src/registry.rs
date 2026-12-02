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
                match serde_yaml::from_str::<DeviceProfile>(&text) {
                    Ok(prof) => {
                        tracing::info!(
                            "Loaded external profile {} from {}",
                            prof.id,
                            path.display()
                        );
                        self.profiles.insert(prof.id.clone(), prof);
                    }
                    Err(e) => {
                        tracing::warn!("Skipping invalid profile {}: {e}", path.display());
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

    /// Validates a YAML profile string for the Interactive Modbus Profile Studio:
    /// checks schema syntax, non-empty read blocks & metrics, and ensures every metric
    /// address is covered by a declared `read_block`.
    pub fn validate_profile_yaml(raw_yaml: &str) -> Result<DeviceProfile> {
        let prof: DeviceProfile =
            serde_yaml::from_str(raw_yaml).context("YAML syntax or schema error")?;
        if prof.id.trim().is_empty()
            || prof.id.contains('/')
            || prof.id.contains("..")
            || prof.id.contains(' ')
        {
            anyhow::bail!("Profile `id` must be a non-empty slug without spaces or path separators");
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
    }
}

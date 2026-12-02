use anyhow::{Context, Result};
use opensolar_core::DeviceProfile;
use std::collections::BTreeMap;
use std::path::Path;

const BUILTIN_PROFILES: &[&str] = &[
    include_str!("../../../profiles/inverters/ruixu_rx12k_saj_h2.yaml"),
    include_str!("../../../profiles/inverters/eg4_12000xp_luxpower.yaml"),
    include_str!("../../../profiles/batteries/ruixu_lithi2_16.yaml"),
    include_str!("../../../profiles/batteries/eg4_lls.yaml"),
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_builtin_flagship_profiles() {
        let reg = ProfileRegistry::load(None).unwrap();
        assert!(reg.get("ruixu_rx12k_saj_h2").is_some());
        assert!(reg.get("eg4_12000xp_luxpower").is_some());
        assert!(reg.get("ruixu_lithi2_16").is_some());
        assert!(reg.get("eg4_lls_bms").is_some());
    }
}

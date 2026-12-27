#[allow(unused_imports)]
use super::*;

pub(super) fn resolve_ota_root(data_dir: &Path) -> PathBuf {
    // Phase 1.2: probe prod-root writability once per process —
    // get_ota_state is polled and must not create/delete a file
    // on every read.
    static PROD_WRITABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let prod = Path::new("/opt/opensolar/versions");
    let writable = *PROD_WRITABLE.get_or_init(|| {
        prod.exists()
            && std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(prod.join(".writable_check"))
                .map(|_| {
                    let _ = std::fs::remove_file(prod.join(".writable_check"));
                    true
                })
                .unwrap_or(false)
    });
    if writable {
        return prod.to_path_buf();
    }
    data_dir.join("ota").join("versions")
}
/// Phase 1.2: atomic ota-state.json write (temp + fsync + rename +
/// dir fsync) — a power cut never leaves a torn state file.
pub(super) fn save_meta(root: &Path, meta: &PersistedOtaMeta) -> Result<()> {
    opensolar_core::atomic_write_file(
        &root.join("ota-state.json"),
        serde_json::to_string_pretty(meta)?.as_bytes(),
        false,
    )
}
pub(super) fn sha256_file_hex(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex_encode(&h.finalize()))
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PersistedOtaMeta {
    pub(super) active_version: String,
    pub(super) previous_version: Option<String>,
    #[serde(default)]
    pub(super) pending_health_confirm: bool,
    pub(super) last_updated_at: Option<String>,
    pub(super) last_event: String,
}
pub(super) fn load_or_init_meta(root: &Path) -> Result<PersistedOtaMeta> {
    std::fs::create_dir_all(root)?;
    let meta_path = root.join("ota-state.json");
    if meta_path.exists() {
        let raw = std::fs::read_to_string(&meta_path)?;
        return serde_json::from_str::<PersistedOtaMeta>(&raw).map_err(|e| {
            anyhow!(
                "Corrupt OTA state file {}: {e} — refusing to reset",
                meta_path.display()
            )
        });
    }
    let current_ver = env!("CARGO_PKG_VERSION").to_string();
    let vdir = root.join(&current_ver);
    std::fs::create_dir_all(&vdir)?;
    let meta = PersistedOtaMeta {
        active_version: current_ver,
        previous_version: None,
        pending_health_confirm: false,
        last_updated_at: Some(Utc::now().to_rfc3339()),
        last_event: "Initialized baseline version slot".into(),
    };
    save_meta(root, &meta)?;
    Ok(meta)
}
pub fn get_ota_state(data_dir: &Path, watchdog_seconds: u64) -> Result<OtaState> {
    let root = resolve_ota_root(data_dir);
    let meta = load_or_init_meta(&root)?;
    let mut installed = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if !name.starts_with('.') {
                        installed.push(name.to_string());
                    }
                }
            }
        }
    }
    installed.sort();
    Ok(OtaState {
        active_version: meta.active_version,
        previous_version: meta.previous_version,
        installed_versions: installed,
        ota_root: root.display().to_string(),
        watchdog_seconds,
        pending_health_confirm: meta.pending_health_confirm,
        last_updated_at: meta.last_updated_at,
        last_event: meta.last_event,
    })
}

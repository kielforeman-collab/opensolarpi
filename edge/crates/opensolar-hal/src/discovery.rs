use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredSerialPort {
    pub path: String,
    pub persistent_by_id: Option<String>,
    pub description: String,
}

/// Discover USB-RS485 / USB-Serial adapters on Linux / Raspberry Pi,
/// resolving stable `/dev/serial/by-id/...` symlinks so device order never shifts across reboots.
pub fn discover_serial_ports() -> Vec<DiscoveredSerialPort> {
    let mut results = Vec::new();
    let by_id_dir = Path::new("/dev/serial/by-id");

    if by_id_dir.exists() {
        if let Ok(entries) = std::fs::read_dir(by_id_dir) {
            for entry in entries.flatten() {
                let by_id_path = entry.path();
                let target = std::fs::canonicalize(&by_id_path)
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| by_id_path.display().to_string());
                let name = entry.file_name().to_string_lossy().to_string();
                results.push(DiscoveredSerialPort {
                    path: target,
                    persistent_by_id: Some(by_id_path.display().to_string()),
                    description: name,
                });
            }
        }
    }

    // Fallback scan of /dev/ttyUSB* and /dev/ttyACM*
    if let Ok(entries) = std::fs::read_dir("/dev") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("ttyUSB")
                || name.starts_with("ttyACM")
                || name.starts_with("ttyAMA")
            {
                let full = format!("/dev/{name}");
                if !results.iter().any(|r| r.path == full) {
                    results.push(DiscoveredSerialPort {
                        path: full,
                        persistent_by_id: None,
                        description: format!("Serial Interface ({name})"),
                    });
                }
            }
        }
    }

    results.sort_by(|a, b| a.path.cmp(&b.path));
    results
}

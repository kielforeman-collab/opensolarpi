//! Interactive Modbus Profile Studio endpoints (Phase 2.1: split out
//! of offgrid.rs — profile authoring is not off-grid control).

use crate::state::SharedState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use opensolar_drivers::ProfileRegistry;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Deserialize)]
pub struct ProfileStudioBody {
    pub yaml: String,
}

/// Interactive Modbus Profile Studio: validates YAML syntax, schema, and read_block coverage.
pub async fn post_validate_profile_yaml(Json(body): Json<ProfileStudioBody>) -> impl IntoResponse {
    match ProfileRegistry::validate_profile_yaml(&body.yaml) {
        Ok(prof) => Json(serde_json::json!({
            "ok": true,
            "id": prof.id,
            "vendor": prof.vendor,
            "model": prof.model,
            "kind": prof.kind,
            "read_blocks": prof.read_blocks.len(),
            "metrics": prof.metrics.len(),
            "settings": prof.settings.len(),
            "message": format!(
                "Valid YAML profile `{}` ({} read blocks, {} metrics, {} writable settings).",
                prof.id, prof.read_blocks.len(), prof.metrics.len(), prof.settings.len()
            ),
        }))
        .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Interactive Modbus Profile Studio: validates and saves a custom YAML profile to `<data_dir>/profiles/<id>.yaml`.
pub async fn post_save_custom_profile(
    State(state): State<Arc<SharedState>>,
    Json(body): Json<ProfileStudioBody>,
) -> impl IntoResponse {
    match ProfileRegistry::validate_profile_yaml_ex(&body.yaml, true) {
        Ok(prof) => {
            let dir = state.data_dir.join("profiles");
            if let Err(e) = tokio::fs::create_dir_all(&dir).await {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": e.to_string() })),
                )
                    .into_response();
            }
            let dest = dir.join(format!("{}.yaml", prof.id));
            // Write temp + rename (F6 race fix): a direct write lets
            // two concurrent saves of the same profile interleave, and
            // a load mid-write reads partial YAML. The rename is atomic
            // on the same filesystem; the tmp name is unique per call.
            let tmp = dest.with_extension(format!(
                "yaml.tmp-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            let save_res = match tokio::fs::write(&tmp, &body.yaml).await {
                Ok(()) => tokio::fs::rename(&tmp, &dest).await,
                Err(e) => Err(e),
            };
            if let Err(e) = save_res {
                let _ = tokio::fs::remove_file(&tmp).await;
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": e.to_string() })),
                )
                    .into_response();
            }
            Json(serde_json::json!({
                "ok": true,
                "id": prof.id,
                "path": dest.display().to_string(),
                "message": format!("Saved validated custom profile `{}` to {}.", prof.id, dest.display()),
            }))
            .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// A custom profile id is used as a filename (`<data_dir>/profiles/<id>.yaml`),
/// so it must be a plain slug — anything with a path separator or `..` is
/// refused rather than resolved.
pub fn validate_custom_profile_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.contains('/')
        || id.contains('\\')
        || id.contains("..")
        || id
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    {
        return Err(format!("Invalid custom profile id '{id}'"));
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct CustomProfileEntry {
    pub id: String,
    pub vendor: String,
    pub model: String,
    pub kind: String,
    pub path: String,
    /// Custom profiles can never be bench-verified: the registry refuses
    /// `register_map_verified: true` in the writable custom directory.
    pub register_map_verified: bool,
    pub error: Option<String>,
}

/// Lists the YAML profiles a user saved through Profile Studio
/// (`<data_dir>/profiles/*.yaml`). Shipped profiles are not listed here —
/// they come from GET /api/v1/profiles. The in-memory registry only loads
/// custom profiles at daemon startup, so a profile deleted here (or saved
/// in Studio) takes effect after a restart.
pub async fn list_custom_profiles(State(state): State<Arc<SharedState>>) -> impl IntoResponse {
    // Phase 1.2: directory scan + YAML reads off the async worker.
    let dir = state.data_dir.join("profiles");
    let entries = tokio::task::spawn_blocking(move || scan_custom_profiles(&dir))
        .await
        .unwrap_or_default();
    Json(serde_json::json!({ "profiles": entries })).into_response()
}

fn scan_custom_profiles(dir: &std::path::Path) -> Vec<CustomProfileEntry> {
    let mut entries: Vec<CustomProfileEntry> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            let is_yaml = matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("yaml" | "yml")
            );
            if !is_yaml {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            match ProfileRegistry::validate_profile_yaml_ex(&text, true) {
                Ok(prof) => entries.push(CustomProfileEntry {
                    id: prof.id,
                    vendor: prof.vendor,
                    model: prof.model,
                    kind: format!("{:?}", prof.kind),
                    path: path.display().to_string(),
                    register_map_verified: false,
                    error: None,
                }),
                Err(e) => entries.push(CustomProfileEntry {
                    id: path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("?")
                        .to_string(),
                    vendor: String::new(),
                    model: String::new(),
                    kind: String::new(),
                    path: path.display().to_string(),
                    register_map_verified: false,
                    error: Some(e.to_string()),
                }),
            }
        }
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    entries
}

/// Deletes a user-saved custom profile file. Refuses unsafe ids, 404s when
/// the file does not exist, and — like Studio saves — takes effect in the
/// running daemon only after a restart (registry loads at startup).
pub async fn delete_custom_profile(
    State(state): State<Arc<SharedState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> impl IntoResponse {
    if let Err(e) = validate_custom_profile_id(&id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": e })),
        )
            .into_response();
    }
    let dir = state.data_dir.join("profiles");
    let yaml_path = dir.join(format!("{id}.yaml"));
    let yml_path = dir.join(format!("{id}.yml"));
    let target = if tokio::fs::try_exists(&yaml_path).await.unwrap_or(false) {
        Some(yaml_path)
    } else if tokio::fs::try_exists(&yml_path).await.unwrap_or(false) {
        Some(yml_path)
    } else {
        None
    };
    let Some(target) = target else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": format!("No custom profile '{id}' found") })),
        )
            .into_response();
    };
    match tokio::fs::remove_file(&target).await {
        Ok(()) => Json(serde_json::json!({
            "ok": true,
            "id": id,
            "message": format!("Deleted custom profile '{id}'. Restart the daemon for the removal to take effect."),
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_profile_id_validation_rejects_paths() {
        assert!(validate_custom_profile_id("custom_offgrid_mppt").is_ok());
        assert!(validate_custom_profile_id("eg4-12000xp_v2").is_ok());
        assert!(validate_custom_profile_id("").is_err());
        assert!(validate_custom_profile_id("../etc/passwd").is_err());
        assert!(validate_custom_profile_id("a/b").is_err());
        assert!(validate_custom_profile_id("a\\b").is_err());
        assert!(validate_custom_profile_id("a b").is_err());
        assert!(validate_custom_profile_id("a.yaml").is_err());
    }
}

#[allow(unused_imports)]
use super::*;

pub(super) fn token_plugins(spot: Option<&str>, meter: Option<&str>) -> PluginsConfig {
    let mut p = PluginsConfig::default();
    p.spot_tariff.api_token = spot.map(|s| s.to_string());
    p.smart_meter.api_token = meter.map(|s| s.to_string());
    p
}
#[test]
pub(super) fn redacted_sentinel_preserves_stored_plugin_tokens() {
    let existing = token_plugins(Some("amber-live-token"), Some("shelly-token"));
    let mut incoming = token_plugins(Some("***"), Some("***"));
    preserve_redacted_plugin_tokens(&mut incoming, &existing);
    assert_eq!(
        incoming.spot_tariff.api_token.as_deref(),
        Some("amber-live-token")
    );
    assert_eq!(
        incoming.smart_meter.api_token.as_deref(),
        Some("shelly-token")
    );
}
#[test]
pub(super) fn explicit_null_clears_token_and_new_token_replaces() {
    let existing = token_plugins(Some("amber-live-token"), Some("shelly-token"));
    // Explicit clear (user clicked "Clear token") is honoured.
    let mut incoming = token_plugins(None, Some("new-meter-token"));
    preserve_redacted_plugin_tokens(&mut incoming, &existing);
    assert_eq!(incoming.spot_tariff.api_token, None);
    assert_eq!(
        incoming.smart_meter.api_token.as_deref(),
        Some("new-meter-token")
    );
    // A fresh draft with no stored token stays null instead of gaining "***".
    let existing_empty = token_plugins(None, None);
    let mut incoming = token_plugins(Some("***"), Some("***"));
    preserve_redacted_plugin_tokens(&mut incoming, &existing_empty);
    assert_eq!(incoming.spot_tariff.api_token, None);
    assert_eq!(incoming.smart_meter.api_token, None);
}
#[test]
pub(super) fn ota_key_validation_accepts_5184_hex_and_rejects_everything_else() {
    assert!(validate_ota_mldsa87_public_key_hex(&"ab".repeat(2592)).is_ok());
    assert!(validate_ota_mldsa87_public_key_hex(&"AB".repeat(2592)).is_ok());
    assert!(validate_ota_mldsa87_public_key_hex("deadbeef").is_err());
    assert!(validate_ota_mldsa87_public_key_hex(&"zz".repeat(2592)).is_err());
    assert!(validate_ota_mldsa87_public_key_hex("").is_err());
    assert!(validate_ota_mldsa87_public_key_hex(&"ab".repeat(2593)).is_err());
    // Old 64-char Ed25519 length is not a key anymore
    assert!(validate_ota_mldsa87_public_key_hex(&"ab".repeat(32)).is_err());
}
#[test]
pub(super) fn firmware_path_allowlist_rejects_traversal_and_unknown_variants() {
    let dir = std::path::Path::new("/data");
    for v in FIRMWARE_VARIANTS {
        assert_eq!(
            firmware_file_path(dir, v, "manifest.json"),
            Some(dir.join("firmware").join(v).join("manifest.json"))
        );
    }
    for bad in [
        "../etc",
        "..",
        "slint-p4/../agc-p4",
        "unknown",
        "",
        "SLINT-P4",
    ] {
        assert_eq!(firmware_file_path(dir, bad, "firmware.bin"), None, "{bad}");
    }
}

//! OTA update policy + dependency-free OTA core (PLAN.md §3, §9; OTA.md).
//!
//! Policy (unchanged since Dec 9, 2026):
//! - Advisory AR2026-006: ECDSA secure boot is broken at the ROM level on
//!   shipping ESP32-P4 silicon (invalid signatures accepted, no software
//!   fix). This policy rejects ECDSA and requires RSA-3072 for secure boot
//!   and OTA image verification.
//! - Never update silently: an update needs an explicit operator action
//!   (USB `espflash`, or the CHECK / INSTALL taps in Settings -> UPDATE).
//!   There is no background check and no auto-apply anywhere.
//!
//! Decided Dec 12, 2026 (Kiel picked firmware OTA): the update source is
//! the Pi daemon on the LAN. A panel GETs
//! `http://{daemon_host}:8080/api/v1/firmware/{variant}/manifest.json`,
//! verifies the manifest's RSA-3072 PKCS#1 v1.5 SHA-256 signature over
//! [`canonical_payload`], then streams `.../firmware.bin` into the
//! inactive OTA slot while hashing it. This module is the pure half of
//! that design — version compare, manifest field validation, the state
//! machine the UI renders, and the rollback decision — with no crypto, no
//! JSON and no ESP-IDF, so host tests cover it all. The transport half
//! (JSON/base64/hex, RSA verify, HTTP, `esp_ota`) lives in
//! `common::ota`.

use core::cmp::Ordering;

/// Firmware variants the daemon serves images for. The variant string is
/// part of the signed canonical payload, so an image built for one panel
/// can never verify on another.
pub const VARIANT_SLINT_P4: &str = "slint-p4";
pub const VARIANT_AGC_P4: &str = "agc-p4";
pub const VARIANT_CROWPANEL_S3: &str = "crowpanel-s3";
pub const VARIANT_CROWPANEL_S3_SMALL: &str = "crowpanel-s3-small";
pub const OTA_VARIANTS: [&str; 4] = [
    VARIANT_SLINT_P4,
    VARIANT_AGC_P4,
    VARIANT_CROWPANEL_S3,
    VARIANT_CROWPANEL_S3_SMALL,
];

pub fn is_known_variant(variant: &str) -> bool {
    OTA_VARIANTS.contains(&variant)
}

/// OTA slot size per variant (the partition tables in each variant
/// folder). A manifest advertising a larger image is refused before a
/// single byte is downloaded.
pub fn max_image_size(variant: &str) -> u64 {
    match variant {
        VARIANT_CROWPANEL_S3 | VARIANT_CROWPANEL_S3_SMALL => 0x18_0000, // 1.5 MB slots, 4 MB flash
        _ => 0x80_0000, // 8 MB slots, 32 MB flash (slint / agc)
    }
}

// ---------------------------------------------------------------------------
// Policy gate (PLAN.md §3, §9)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtaSigning {
    Rsa3072,
    /// Explicitly rejected on ESP32-P4 per advisory AR2026-006.
    EcdsaP256,
    /// Explicitly rejected on ESP32-P4 per advisory AR2026-006.
    EcdsaP384,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtaTrigger {
    ExplicitUsbFlash,
    ExplicitUserAction,
    BackgroundAutoCheck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtaPolicyError {
    /// ECDSA is prohibited on ESP32-P4 due to ROM advisory AR2026-006.
    EcdsaForbiddenByAr2026006,
    /// Silent background auto-updates are forbidden by PLAN.md §9.
    SilentAutoUpdateForbidden,
}

/// Validate an OTA update request against PLAN.md §3 and §9 policy before
/// touching flash.
pub const fn validate_ota_request(
    alg: OtaSigning,
    trigger: OtaTrigger,
) -> Result<(), OtaPolicyError> {
    match alg {
        OtaSigning::Rsa3072 => {}
        OtaSigning::EcdsaP256 | OtaSigning::EcdsaP384 => {
            return Err(OtaPolicyError::EcdsaForbiddenByAr2026006);
        }
    }
    match trigger {
        OtaTrigger::ExplicitUsbFlash | OtaTrigger::ExplicitUserAction => Ok(()),
        OtaTrigger::BackgroundAutoCheck => Err(OtaPolicyError::SilentAutoUpdateForbidden),
    }
}

// ---------------------------------------------------------------------------
// Version
// ---------------------------------------------------------------------------

/// A firmware version, `major.minor.patch`. Strict form only: exactly
/// three decimal components, no leading zeros (except `0` itself), no
/// pre-release/build suffix. Strictness matters because the version
/// string goes into the signed canonical payload verbatim — one version,
/// one spelling, no ambiguity between signer and panel. A release bumps
/// the version in every variant's `Cargo.toml` (and `common`'s, which is
/// what the running panel reports); OTA refuses anything not strictly
/// newer than the running version, so there is no downgrade path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    pub fn parse(s: &str) -> Option<Version> {
        let mut parts = [0u32; 3];
        let mut it = s.split('.');
        for part in parts.iter_mut() {
            let p = it.next()?;
            if p.is_empty() || p.len() > 6 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            if p.len() > 1 && p.starts_with('0') {
                return None; // leading zero: non-canonical spelling
            }
            *part = p.parse().ok()?;
        }
        if it.next().is_some() {
            return None;
        }
        Some(Version::new(parts[0], parts[1], parts[2]))
    }

    /// True when `self` is strictly newer than `running` (the only
    /// direction OTA will ever move).
    pub fn is_newer_than(self, running: Version) -> bool {
        self > running
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl core::fmt::Display for Version {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

// ---------------------------------------------------------------------------
// Manifest fields + canonical payload
// ---------------------------------------------------------------------------

/// The manifest fields, as parsed from the daemon's `manifest.json`:
/// `{"variant":"slint-p4","version":"0.2.0","size":123456,
///   "sha256":"<64 lowercase hex>","signature":"<base64 RSA-3072 sig>"}`
/// Parsing the JSON is `common::ota`'s job; validating the fields is
/// here, so every variant applies exactly the same rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManifestFields<'a> {
    pub variant: &'a str,
    pub version: &'a str,
    pub size: u64,
    pub sha256_hex: &'a str,
}

/// Why a manifest was refused. Every variant is a hard stop: nothing is
/// downloaded, the running firmware is untouched, and the UI shows the
/// reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestError {
    /// Manifest is for a different panel variant (or an unknown one).
    WrongVariant,
    /// Version string is not strict `major.minor.patch`.
    BadVersion,
    /// Advertised image is empty or larger than this variant's OTA slot.
    BadSize,
    /// SHA-256 is not exactly 64 lowercase hex chars.
    BadSha256,
}

impl ManifestError {
    pub fn message(self) -> &'static str {
        match self {
            ManifestError::WrongVariant => "Update is for a different panel model — refused.",
            ManifestError::BadVersion => "Update manifest has an invalid version — refused.",
            ManifestError::BadSize => "Update image size is invalid for this panel — refused.",
            ManifestError::BadSha256 => "Update manifest has an invalid checksum — refused.",
        }
    }
}

/// What a validated manifest means for this panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestDecision {
    /// Strictly newer than running: may be offered for INSTALL (after
    /// the signature verifies — that check is `common::ota`'s).
    Available(Version),
    /// Same version or older: no downgrade, ever.
    UpToDate(Version),
}

/// Validate manifest fields for `expected_variant` against the running
/// version. Order matters for the honest error: variant first (a
/// wrong-panel image is refused even if its version is nonsense), then
/// version form, size bounds, checksum form.
pub fn validate_manifest(
    fields: &ManifestFields<'_>,
    expected_variant: &str,
    running: Version,
) -> Result<ManifestDecision, ManifestError> {
    if !is_known_variant(fields.variant) || fields.variant != expected_variant {
        return Err(ManifestError::WrongVariant);
    }
    let version = Version::parse(fields.version).ok_or(ManifestError::BadVersion)?;
    if fields.size == 0 || fields.size > max_image_size(expected_variant) {
        return Err(ManifestError::BadSize);
    }
    if !is_sha256_hex(fields.sha256_hex) {
        return Err(ManifestError::BadSha256);
    }
    Ok(if version.is_newer_than(running) {
        ManifestDecision::Available(version)
    } else {
        ManifestDecision::UpToDate(version)
    })
}

/// Exactly 64 lowercase hex chars. Uppercase is refused: the hex string
/// goes into the signed payload verbatim, so signer and panel must agree
/// on one spelling (the signing script emits lowercase).
pub fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The exact bytes the RSA-3072 signature covers:
/// `opensolarpi-firmware\n{variant}\n{version}\n{size}\n{sha256}`
/// (no trailing newline). The signing script
/// (`firmware/esp32/tools/sign-firmware.sh`) builds the identical bytes;
/// the host tests pin this format against a real openssl signature.
pub fn canonical_payload(variant: &str, version: &str, size: u64, sha256_hex: &str) -> String {
    format!("opensolarpi-firmware\n{variant}\n{version}\n{size}\n{sha256_hex}")
}

/// Daemon URLs for a variant. Plain HTTP on the LAN: authenticity comes
/// from the RSA signature + image SHA-256, not the transport (the panel
/// has no TLS trust store for a Pi on the local network, and the daemon
/// is reached by a user-typed host). A tampered or spoofed daemon can at
/// worst offer an old or invalid image, which the version + signature
/// checks refuse.
pub fn manifest_url(daemon_host: &str, variant: &str) -> String {
    format!(
        "http://{}:8080/api/v1/firmware/{variant}/manifest.json",
        daemon_host.trim()
    )
}

pub fn image_url(daemon_host: &str, variant: &str) -> String {
    format!(
        "http://{}:8080/api/v1/firmware/{variant}/firmware.bin",
        daemon_host.trim()
    )
}

/// A daemon host the panel will actually try: an IP or hostname, same
/// charset rule as the MQTT broker host. Empty is its own honest state
/// ([`OtaState::NoHostConfigured`]), not an error.
pub fn valid_daemon_host(host: &str) -> bool {
    let host = host.trim();
    !host.is_empty()
        && host.len() <= 63
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-'])
        && !host.contains("..")
}

// ---------------------------------------------------------------------------
// State machine (what the Settings -> UPDATE screen renders)
// ---------------------------------------------------------------------------

/// OTA state, shared between the OTA thread (`common::ota`) and the UI.
/// Transitions happen only on explicit taps: CHECK moves
/// Idle/UpToDate/Failed -> Checking -> Available/UpToDate/
/// NoKeyConfigured/Failed; INSTALL moves Available -> Verifying ->
/// Downloading -> Verifying -> ReadyToReboot (then the panel reboots
/// itself) or Failed. Nothing here ever starts on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OtaState {
    Idle,
    Checking,
    /// A strictly newer, signature-verified update is on offer.
    Available {
        version: Version,
    },
    Downloading {
        percent: u8,
    },
    /// Signature re-check before download, and image hash + `esp_ota_end`
    /// validation after it.
    Verifying,
    /// Boot partition switched; rebooting into the new image.
    ReadyToReboot,
    Failed {
        reason: String,
    },
    UpToDate,
    /// A newer version exists (see the panel settings' available-version
    /// line) but no RSA public key is embedded in this build, so INSTALL
    /// is refused. The check still reports the version honestly.
    NoKeyConfigured,
    /// No daemon host configured: CHECK cannot run.
    NoHostConfigured,
}

impl OtaState {
    /// True while the OTA thread is working; CHECK/INSTALL taps are
    /// ignored in these states (one update at a time).
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            OtaState::Checking
                | OtaState::Downloading { .. }
                | OtaState::Verifying
                | OtaState::ReadyToReboot
        )
    }

    /// INSTALL is offered only for a verified newer version.
    pub fn can_install(&self) -> bool {
        matches!(self, OtaState::Available { .. })
    }

    pub fn percent(&self) -> Option<u8> {
        match self {
            OtaState::Downloading { percent } => Some(*percent),
            _ => None,
        }
    }

    /// The status line under the buttons. `running` and `available`
    /// (the version a check found, kept even when install is refused)
    /// let every state say something true and specific.
    pub fn status_text(&self, running: Version, available: Option<Version>) -> String {
        match self {
            OtaState::Idle => format!("Running firmware {running}. Tap CHECK FOR UPDATE."),
            OtaState::Checking => "Checking the daemon for an update…".to_string(),
            OtaState::Available { version } => {
                format!("Update {version} is available (running {running}). Tap INSTALL to update.")
            }
            OtaState::Downloading { percent } => format!("Downloading update… {percent}%"),
            OtaState::Verifying => "Verifying update…".to_string(),
            OtaState::ReadyToReboot => "Update installed — restarting…".to_string(),
            OtaState::Failed { reason } => reason.clone(),
            OtaState::UpToDate => match available {
                Some(v) if v != running => {
                    format!("Daemon offers {v}; running {running}. No downgrade — up to date.")
                }
                _ => format!("Up to date — firmware {running} is the latest offered."),
            },
            OtaState::NoKeyConfigured => match available {
                Some(v) => format!(
                    "Update {v} is available, but this build has no signing key embedded — install refused. Update over USB."
                ),
                None => "No signing key embedded in this build — install refused. Update over USB."
                    .to_string(),
            },
            OtaState::NoHostConfigured => {
                "No daemon host set. Enter the Pi's address above, then tap CHECK FOR UPDATE."
                    .to_string()
            }
        }
    }
}

/// State a CHECK tap starts from: no host is its own honest state, a
/// busy thread ignores the tap (`None` = do nothing).
pub fn on_check_requested(state: &OtaState, daemon_host: &str) -> Option<OtaState> {
    if state.is_busy() {
        return None;
    }
    if !valid_daemon_host(daemon_host) {
        return Some(OtaState::NoHostConfigured);
    }
    Some(OtaState::Checking)
}

/// State an INSTALL tap starts from. Only a verified
/// [`OtaState::Available`] proceeds, and only with a key embedded —
/// belt and braces, since Available already implies the signature
/// verified at check time. `None` = tap ignored.
pub fn on_install_requested(state: &OtaState, key_configured: bool) -> Option<OtaState> {
    if !state.can_install() {
        return None;
    }
    if !key_configured {
        return Some(OtaState::NoKeyConfigured);
    }
    Some(OtaState::Verifying)
}

// ---------------------------------------------------------------------------
// Rollback
// ---------------------------------------------------------------------------

/// Running-slot state, mirroring ESP-IDF's `esp_ota_img_states_t`
/// without depending on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotState {
    /// Factory image / never OTA-updated: nothing to confirm.
    Factory,
    /// Freshly OTA-installed, first boot not yet confirmed.
    PendingVerify,
    /// Confirmed good.
    Valid,
    /// Marked invalid/aborted by the bootloader.
    Invalid,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollbackAction {
    /// Call `esp_ota_mark_app_valid_cancel_rollback`.
    MarkValid,
    /// Do not confirm yet. If the panel resets in this state the
    /// bootloader rolls back to the previous image
    /// (`CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE=y`).
    LeavePending,
    /// Nothing to do (not a pending OTA image).
    NotApplicable,
}

/// Rollback decision. A pending image is confirmed only once the boot
/// has demonstrably succeeded (`boot_ok`: UI up and the first
/// render/poll cycle done — slint passes network+UI init). Confirming
/// earlier would defeat rollback; never confirming would roll back a
/// good update on the next power cut, so the call site matters as much
/// as this helper.
pub fn rollback_decision(slot: SlotState, boot_ok: bool) -> RollbackAction {
    match slot {
        SlotState::PendingVerify if boot_ok => RollbackAction::MarkValid,
        SlotState::PendingVerify => RollbackAction::LeavePending,
        _ => RollbackAction::NotApplicable,
    }
}

// ---------------------------------------------------------------------------
// Panel settings (Settings -> UPDATE screen state)
// ---------------------------------------------------------------------------

/// OTA settings as the settings screen edits them (firmware persists
/// `host` to NVS key `ota_host`, namespace `osp32`; default empty = OTA
/// check unavailable, an honest state, never a guessed address).
/// Separate from the MQTT broker host on purpose: the daemon and the
/// broker usually share the Pi, but they are different services and
/// either may move.
#[derive(Clone, Debug, PartialEq)]
pub struct OtaPanelSettings {
    pub host: String,
    /// Edit buffer while the host keyboard is open.
    pub edit: String,
    pub editing: bool,
    /// Validation message in the editor; empty = none.
    pub error: String,
    /// Mirrored from the OTA thread by the firmware main loop.
    pub status: OtaState,
    /// Newest version a check found, kept even when install is refused
    /// (no key) so the screen can still report it.
    pub available_version: Option<Version>,
}

impl Default for OtaPanelSettings {
    fn default() -> Self {
        Self {
            host: String::new(),
            edit: String::new(),
            editing: false,
            error: String::new(),
            status: OtaState::NoHostConfigured,
            available_version: None,
        }
    }
}

impl OtaPanelSettings {
    pub fn begin_edit(&mut self) {
        if self.status.is_busy() {
            return; // never edit the host mid-download
        }
        self.edit = self.host.clone();
        self.editing = true;
        self.error.clear();
    }

    pub fn cancel_edit(&mut self) {
        self.edit = self.host.clone();
        self.editing = false;
        self.error.clear();
    }

    /// One keyboard tap: host charset only (lowercase, digits, `.`, `-`),
    /// capped at the NVS read buffer (63).
    pub fn key_press(&mut self, key: &str) {
        if !self.editing {
            return;
        }
        if key == "\u{232b}" {
            self.edit.pop();
            return;
        }
        let mut chars = key.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return;
        };
        if self.edit.len() >= 63 {
            return;
        }
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' {
            self.edit.push(c);
            self.error.clear();
        }
    }

    /// DONE: validate and commit. Empty is allowed (clears the host back
    /// to the honest no-host state); a malformed host stays in the
    /// editor with `error` set and nothing is saved.
    pub fn commit_edit(&mut self) -> bool {
        let host = self.edit.trim();
        if !host.is_empty() && !valid_daemon_host(host) {
            self.error = "Host must be an IP address or hostname.".to_string();
            return false;
        }
        self.host = host.to_string();
        self.edit = self.host.clone();
        self.editing = false;
        self.error.clear();
        if self.host.is_empty() && !self.status.is_busy() {
            self.status = OtaState::NoHostConfigured;
            self.available_version = None;
        } else if self.status == OtaState::NoHostConfigured {
            self.status = OtaState::Idle;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ota_policy_enforces_rsa3072_and_explicit_trigger() {
        assert_eq!(
            validate_ota_request(OtaSigning::Rsa3072, OtaTrigger::ExplicitUsbFlash),
            Ok(())
        );
        assert_eq!(
            validate_ota_request(OtaSigning::Rsa3072, OtaTrigger::ExplicitUserAction),
            Ok(())
        );
        assert_eq!(
            validate_ota_request(OtaSigning::EcdsaP256, OtaTrigger::ExplicitUsbFlash),
            Err(OtaPolicyError::EcdsaForbiddenByAr2026006)
        );
        assert_eq!(
            validate_ota_request(OtaSigning::EcdsaP384, OtaTrigger::ExplicitUserAction),
            Err(OtaPolicyError::EcdsaForbiddenByAr2026006)
        );
        assert_eq!(
            validate_ota_request(OtaSigning::Rsa3072, OtaTrigger::BackgroundAutoCheck),
            Err(OtaPolicyError::SilentAutoUpdateForbidden)
        );
    }

    #[test]
    fn version_parse_strict_and_compare() {
        assert_eq!(Version::parse("0.1.0"), Some(Version::new(0, 1, 0)));
        assert_eq!(Version::parse("10.20.30"), Some(Version::new(10, 20, 30)));
        for bad in [
            "",
            "0.1",
            "0.1.0.1",
            "v0.1.0",
            "0.1.0-rc1",
            "0.1.0+build",
            "01.0.0",
            "0.01.0",
            "0..0",
            "-1.0.0",
            "0.1.x",
            " 0.1.0",
            "0.1.0 ",
            "9999999.0.0",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad:?} must be refused");
        }
        assert!(Version::new(0, 2, 0).is_newer_than(Version::new(0, 1, 9)));
        assert!(Version::new(1, 0, 0).is_newer_than(Version::new(0, 99, 99)));
        assert!(!Version::new(0, 1, 0).is_newer_than(Version::new(0, 1, 0)));
        assert!(!Version::new(0, 1, 0).is_newer_than(Version::new(0, 2, 0)));
        assert_eq!(Version::new(0, 2, 0).to_string(), "0.2.0");
    }

    fn fields<'a>(
        variant: &'a str,
        version: &'a str,
        size: u64,
        sha: &'a str,
    ) -> ManifestFields<'a> {
        ManifestFields {
            variant,
            version,
            size,
            sha256_hex: sha,
        }
    }

    const SHA: &str = "ba75cbb1862a9c652e5d3ebebad019f88d96373dbdb29a59480150119217a46b";

    #[test]
    fn manifest_validation_order_and_decisions() {
        let running = Version::new(0, 1, 0);
        // Newer, well-formed: available.
        assert_eq!(
            validate_manifest(
                &fields("slint-p4", "0.2.0", 123_456, SHA),
                "slint-p4",
                running
            ),
            Ok(ManifestDecision::Available(Version::new(0, 2, 0)))
        );
        // Same or older: up to date, never a downgrade.
        assert_eq!(
            validate_manifest(
                &fields("slint-p4", "0.1.0", 123_456, SHA),
                "slint-p4",
                running
            ),
            Ok(ManifestDecision::UpToDate(Version::new(0, 1, 0)))
        );
        assert_eq!(
            validate_manifest(
                &fields("slint-p4", "0.0.9", 123_456, SHA),
                "slint-p4",
                running
            ),
            Ok(ManifestDecision::UpToDate(Version::new(0, 0, 9)))
        );
        // Wrong variant wins over every other defect.
        assert_eq!(
            validate_manifest(&fields("agc-p4", "junk", 0, "junk"), "slint-p4", running),
            Err(ManifestError::WrongVariant)
        );
        assert_eq!(
            validate_manifest(&fields("slint-p5", "0.2.0", 1, SHA), "slint-p5", running),
            Err(ManifestError::WrongVariant),
            "unknown variants are refused even if expected"
        );
        assert_eq!(
            validate_manifest(&fields("slint-p4", "0.2", 1, SHA), "slint-p4", running),
            Err(ManifestError::BadVersion)
        );
        assert_eq!(
            validate_manifest(&fields("slint-p4", "0.2.0", 0, SHA), "slint-p4", running),
            Err(ManifestError::BadSize)
        );
        // Slot bounds are per variant: 2 MB fits slint (8 MB slot), not
        // crowpanel (1.5 MB slot).
        assert!(validate_manifest(
            &fields("slint-p4", "0.2.0", 0x20_0000, SHA),
            "slint-p4",
            running
        )
        .is_ok());
        assert_eq!(
            validate_manifest(
                &fields("crowpanel-s3", "0.2.0", 0x20_0000, SHA),
                "crowpanel-s3",
                running
            ),
            Err(ManifestError::BadSize)
        );
        assert!(validate_manifest(
            &fields("crowpanel-s3-small", "0.2.0", 0x18_0000, SHA),
            "crowpanel-s3-small",
            running
        )
        .is_ok());
        // Checksum form: lowercase hex, exactly 64.
        for bad_sha in [
            "",
            "abc",
            "BA75CBB1862A9C652E5D3EBEBAD019F88D96373DBDB29A59480150119217A46B",
            "ba75cbb1862a9c652e5d3ebebad019f88d96373dbdb29a59480150119217a46", // 63
            "ba75cbb1862a9c652e5d3ebebad019f88d96373dbdb29a59480150119217a46bb", // 65
            "za75cbb1862a9c652e5d3ebebad019f88d96373dbdb29a59480150119217a46b",
        ] {
            assert_eq!(
                validate_manifest(
                    &fields("slint-p4", "0.2.0", 1, bad_sha),
                    "slint-p4",
                    running
                ),
                Err(ManifestError::BadSha256),
                "{bad_sha:?}"
            );
        }
    }

    #[test]
    fn canonical_payload_and_urls_are_pinned() {
        // The exact signed bytes. Changing this string breaks every
        // signature the signing script has ever produced.
        assert_eq!(
            canonical_payload("slint-p4", "0.2.0", 123_456, SHA),
            format!("opensolarpi-firmware\nslint-p4\n0.2.0\n123456\n{SHA}")
        );
        assert_eq!(
            manifest_url("192.168.1.10", "slint-p4"),
            "http://192.168.1.10:8080/api/v1/firmware/slint-p4/manifest.json"
        );
        assert_eq!(
            image_url("pi.local", "crowpanel-s3-small"),
            "http://pi.local:8080/api/v1/firmware/crowpanel-s3-small/firmware.bin"
        );
        assert_eq!(max_image_size("slint-p4"), 0x80_0000);
        assert_eq!(max_image_size("agc-p4"), 0x80_0000);
        assert_eq!(max_image_size("crowpanel-s3"), 0x18_0000);
        assert_eq!(max_image_size("crowpanel-s3-small"), 0x18_0000);
    }

    #[test]
    fn daemon_host_validation() {
        for good in ["192.168.1.10", "pi.local", "opensolarpi", "a-b.c"] {
            assert!(valid_daemon_host(good), "{good}");
        }
        for bad in [
            "",
            "  ",
            "-pi",
            "pi-",
            ".pi",
            "pi.",
            "pi..local",
            "pi/local",
            "pi:8080",
            "pi_local",
        ] {
            assert!(!valid_daemon_host(bad), "{bad:?}");
        }
    }

    #[test]
    fn state_machine_gates_check_and_install() {
        // CHECK: no host is an honest state, busy ignores taps.
        assert_eq!(
            on_check_requested(&OtaState::Idle, ""),
            Some(OtaState::NoHostConfigured)
        );
        assert_eq!(
            on_check_requested(&OtaState::Idle, "192.168.1.10"),
            Some(OtaState::Checking)
        );
        assert_eq!(
            on_check_requested(&OtaState::Downloading { percent: 40 }, "192.168.1.10"),
            None
        );
        assert_eq!(
            on_check_requested(&OtaState::Failed { reason: "x".into() }, "pi.local"),
            Some(OtaState::Checking),
            "a failed check can be retried"
        );
        // INSTALL: only Available, and only with a key.
        let avail = OtaState::Available {
            version: Version::new(0, 2, 0),
        };
        assert_eq!(
            on_install_requested(&avail, true),
            Some(OtaState::Verifying)
        );
        assert_eq!(
            on_install_requested(&avail, false),
            Some(OtaState::NoKeyConfigured)
        );
        for s in [
            OtaState::Idle,
            OtaState::UpToDate,
            OtaState::NoKeyConfigured,
            OtaState::Checking,
            OtaState::Downloading { percent: 1 },
        ] {
            assert_eq!(on_install_requested(&s, true), None, "{s:?}");
            assert!(!s.can_install());
        }
        assert!(OtaState::Downloading { percent: 42 }.is_busy());
        assert_eq!(OtaState::Downloading { percent: 42 }.percent(), Some(42));
        assert_eq!(OtaState::Idle.percent(), None);
    }

    #[test]
    fn status_text_is_honest_per_state() {
        let running = Version::new(0, 1, 0);
        let newer = Some(Version::new(0, 2, 0));
        assert!(OtaState::Available {
            version: Version::new(0, 2, 0)
        }
        .status_text(running, newer)
        .contains("0.2.0"));
        assert!(OtaState::NoKeyConfigured
            .status_text(running, newer)
            .contains("no signing key"));
        assert!(OtaState::NoKeyConfigured
            .status_text(running, newer)
            .contains("0.2.0"));
        assert!(OtaState::UpToDate
            .status_text(running, Some(Version::new(0, 0, 9)))
            .contains("No downgrade"));
        assert!(OtaState::Downloading { percent: 37 }
            .status_text(running, newer)
            .contains("37%"));
        assert_eq!(
            OtaState::Failed {
                reason: "boom".into()
            }
            .status_text(running, None),
            "boom"
        );
    }

    #[test]
    fn rollback_decision_only_confirms_pending_after_good_boot() {
        assert_eq!(
            rollback_decision(SlotState::PendingVerify, true),
            RollbackAction::MarkValid
        );
        assert_eq!(
            rollback_decision(SlotState::PendingVerify, false),
            RollbackAction::LeavePending
        );
        for slot in [
            SlotState::Factory,
            SlotState::Valid,
            SlotState::Invalid,
            SlotState::Unknown,
        ] {
            assert_eq!(rollback_decision(slot, true), RollbackAction::NotApplicable);
            assert_eq!(
                rollback_decision(slot, false),
                RollbackAction::NotApplicable
            );
        }
    }

    #[test]
    fn panel_settings_editor_commit_cancel_and_clear() {
        let mut o = OtaPanelSettings::default();
        assert_eq!(o.status, OtaState::NoHostConfigured);
        o.begin_edit();
        for k in ["1", "9", "2", ".", "1", "6", "8", ".", "1", ".", "1", "0"] {
            o.key_press(k);
        }
        o.key_press("A"); // host charset rejects uppercase
        o.key_press("/");
        assert_eq!(o.edit, "192.168.1.10");
        assert!(o.commit_edit());
        assert_eq!(o.host, "192.168.1.10");
        assert_eq!(o.status, OtaState::Idle);
        // Malformed host does not save.
        o.begin_edit();
        o.edit = "-bad-".to_string();
        assert!(!o.commit_edit());
        assert_eq!(o.host, "192.168.1.10");
        assert!(!o.error.is_empty());
        o.cancel_edit();
        assert_eq!(o.edit, "192.168.1.10");
        // Clearing the host returns to the honest no-host state.
        o.begin_edit();
        o.edit.clear();
        assert!(o.commit_edit());
        assert_eq!(o.status, OtaState::NoHostConfigured);
        // No editing mid-download.
        o.status = OtaState::Downloading { percent: 10 };
        o.begin_edit();
        assert!(!o.editing);
    }
}

//! Panel-side OTA client — firmware update from the Pi daemon (OTA.md).
//!
//! Flow (explicit taps only, never silent — PLAN.md §9):
//!
//! 1. CHECK: GET `http://{daemon_host}:8080/api/v1/firmware/{variant}/manifest.json`,
//!    parse it (bounded, hand-rolled — no JSON crate in the firmware),
//!    validate variant/version/size/checksum form
//!    (`model::ota::validate_manifest`), then verify the RSA-3072
//!    PKCS#1 v1.5 SHA-256 signature over the canonical payload. Only
//!    then is an update "available". With no public key embedded the
//!    check still reports the offered version, but INSTALL is refused
//!    ([`OtaState::NoKeyConfigured`]).
//! 2. INSTALL: re-verify the signature, GET `.../firmware.bin`, stream
//!    it into the inactive OTA slot (`esp_ota`) while SHA-256 hashing,
//!    compare the hash, `esp_ota_end` (image validation),
//!    `esp_ota_set_boot_partition`, reboot. Any failure aborts the slot
//!    and leaves the running firmware untouched.
//! 3. Rollback: `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE=y` in every
//!    variant. The new image must confirm itself via
//!    [`mark_running_valid`] after a successful boot (slint: network + UI
//!    up) or the bootloader rolls back on the next reset. NVS is a
//!    separate partition and is never touched by OTA, so brand/settings
//!    survive updates.
//!
//! Signing is RSA-3072 only: ECDSA secure boot is ROM-broken on the P4
//! (advisory AR2026-006). Secure-boot eFuse enabling is a separate,
//! explicit decision for Kiel and is NOT enabled by this code or the
//! sdkconfigs — the signature check here is application-level.
//!
//! The pure half (manifest parse, base64/hex, RSA verify, streaming
//! hash) is host-tested, including a real RSA-3072 sign/verify vector
//! generated with openssl. On the ESP target the verify runs through
//! ESP-IDF's mbedTLS (already linked for Wi-Fi/TLS) instead of the
//! pure-Rust `rsa` crate, which is now a host-only dependency
//! (Phase 2.3, audit §2.7 — S3 flash headroom); the host vector tests
//! pin the exact semantics both paths must satisfy. The transport
//! half is ESP-IDF's HTTP client + `EspOta` on a thread spawned
//! lazily by the first CHECK/INSTALL tap and exiting when its queue
//! drains — no 16 KB stack idles for the life of the panel
//! (Phase 2.3). UNVERIFIED on hardware: no panel or daemon firmware
//! endpoint was available when this landed.

use open_solar_esp32_model::ota::{
    canonical_payload, validate_manifest, ManifestDecision, ManifestFields, OtaState, Version,
};
#[cfg(target_os = "espidf")]
use open_solar_esp32_model::ota::{image_url, manifest_url};
use sha2::{Digest, Sha256};

/// Running firmware version. A release bumps `version` in
/// `common/Cargo.toml` and every variant's `Cargo.toml` together; OTA
/// only ever moves to a strictly newer version.
pub const FIRMWARE_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn running_version() -> Version {
    Version::parse(FIRMWARE_VERSION).expect("common Cargo.toml version must be major.minor.patch")
}

/// RSA-3072 public key (SubjectPublicKeyInfo DER) that manifest
/// signatures must verify against.
///
/// EMPTY PLACEHOLDER: Kiel generates the release keypair and embeds the
/// public-key DER here before the first OTA release (see OTA.md
/// "Key generation"; `tools/sign-firmware.sh` prints the exact bytes).
/// The private key never enters this repo. While this is empty, CHECK
/// still reports the offered version but INSTALL is refused with
/// [`OtaState::NoKeyConfigured`] — USB flash remains the update path.
pub const OTA_RSA3072_PUBLIC_KEY_DER: &[u8] = &[];

pub fn key_configured() -> bool {
    !OTA_RSA3072_PUBLIC_KEY_DER.is_empty()
}

/// RSA-3072 signature length; anything else in a manifest is refused.
pub const SIGNATURE_LEN: usize = 384;
/// Manifest JSON cap. The real manifest is ~700 bytes (512 of it the
/// base64 signature); 4 KB leaves room for future fields, no more.
pub const MAX_MANIFEST_BYTES: usize = 4096;

// ---------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------

/// A parsed daemon manifest. Field *validation* (variant, version,
/// size, checksum form) is `model::ota::validate_manifest`; this struct
/// only carries what the JSON said, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub variant: String,
    pub version: String,
    pub size: u64,
    pub sha256_hex: String,
    pub sha256: [u8; 32],
    pub signature: Vec<u8>,
}

impl Manifest {
    pub fn fields(&self) -> ManifestFields<'_> {
        ManifestFields {
            variant: &self.variant,
            version: &self.version,
            size: self.size,
            sha256_hex: &self.sha256_hex,
        }
    }

    /// The exact bytes the signature covers.
    pub fn canonical_payload(&self) -> String {
        canonical_payload(&self.variant, &self.version, self.size, &self.sha256_hex)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestParseError {
    TooLarge,
    NotUtf8,
    /// Not a flat JSON object of string/number values.
    Malformed,
    MissingField(&'static str),
    WrongType(&'static str),
    DuplicateField(&'static str),
    BadSha256Hex,
    BadSignatureBase64,
    BadSignatureLength,
}

impl ManifestParseError {
    pub fn message(self) -> String {
        match self {
            ManifestParseError::TooLarge => "Update manifest is too large — refused.".into(),
            ManifestParseError::NotUtf8 | ManifestParseError::Malformed => {
                "Update manifest is not valid JSON — refused.".into()
            }
            ManifestParseError::MissingField(f) => {
                format!("Update manifest is missing \"{f}\" — refused.")
            }
            ManifestParseError::WrongType(f) => {
                format!("Update manifest field \"{f}\" has the wrong type — refused.")
            }
            ManifestParseError::DuplicateField(f) => {
                format!("Update manifest repeats \"{f}\" — refused.")
            }
            ManifestParseError::BadSha256Hex => {
                "Update manifest has an invalid checksum — refused.".into()
            }
            ManifestParseError::BadSignatureBase64 | ManifestParseError::BadSignatureLength => {
                "Update manifest signature is malformed — refused.".into()
            }
        }
    }
}

/// Parse a manifest. Bounded and strict: at most [`MAX_MANIFEST_BYTES`],
/// one flat JSON object, the five known fields exactly once each with
/// the right types. Unknown fields are refused too — the daemon and
/// panel ship together, and a field this build does not understand is
/// not something to silently ignore in a signed-update path.
pub fn parse_manifest(bytes: &[u8]) -> Result<Manifest, ManifestParseError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestParseError::TooLarge);
    }
    let text = core::str::from_utf8(bytes).map_err(|_| ManifestParseError::NotUtf8)?;
    let mut p = JsonParser {
        bytes: text.as_bytes(),
        pos: 0,
    };
    p.skip_ws();
    p.expect(b'{')?;
    let mut variant: Option<String> = None;
    let mut version: Option<String> = None;
    let mut size: Option<u64> = None;
    let mut sha256_hex: Option<String> = None;
    let mut signature_b64: Option<String> = None;
    loop {
        p.skip_ws();
        if p.eat(b'}') {
            break;
        }
        let key = p.string()?;
        p.skip_ws();
        p.expect(b':')?;
        p.skip_ws();
        match key.as_str() {
            "variant" => set_once(&mut variant, p.string_field("variant")?, "variant")?,
            "version" => set_once(&mut version, p.string_field("version")?, "version")?,
            "sha256" => set_once(&mut sha256_hex, p.string_field("sha256")?, "sha256")?,
            "signature" => set_once(
                &mut signature_b64,
                p.string_field("signature")?,
                "signature",
            )?,
            "size" => set_once(&mut size, p.number_field("size")?, "size")?,
            _ => return Err(ManifestParseError::Malformed),
        }
        p.skip_ws();
        if p.eat(b',') {
            continue;
        }
        p.expect(b'}')?;
        break;
    }
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err(ManifestParseError::Malformed);
    }
    let sha256_hex = sha256_hex.ok_or(ManifestParseError::MissingField("sha256"))?;
    let sha256 = decode_hex_32(&sha256_hex).ok_or(ManifestParseError::BadSha256Hex)?;
    let signature_b64 = signature_b64.ok_or(ManifestParseError::MissingField("signature"))?;
    let signature = decode_base64(&signature_b64).ok_or(ManifestParseError::BadSignatureBase64)?;
    if signature.len() != SIGNATURE_LEN {
        return Err(ManifestParseError::BadSignatureLength);
    }
    Ok(Manifest {
        variant: variant.ok_or(ManifestParseError::MissingField("variant"))?,
        version: version.ok_or(ManifestParseError::MissingField("version"))?,
        size: size.ok_or(ManifestParseError::MissingField("size"))?,
        sha256_hex,
        sha256,
        signature,
    })
}

fn set_once<T>(
    slot: &mut Option<T>,
    value: T,
    field: &'static str,
) -> Result<(), ManifestParseError> {
    if slot.is_some() {
        return Err(ManifestParseError::DuplicateField(field));
    }
    *slot = Some(value);
    Ok(())
}

/// Minimal JSON reader for one flat object: string keys, string or
/// unsigned-integer values. Everything else (nested objects, arrays,
/// floats, negatives, literals) is malformed for a manifest.
struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl JsonParser<'_> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.pos += 1;
        }
    }

    fn eat(&mut self, b: u8) -> bool {
        if self.bytes.get(self.pos) == Some(&b) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, b: u8) -> Result<(), ManifestParseError> {
        if self.eat(b) {
            Ok(())
        } else {
            Err(ManifestParseError::Malformed)
        }
    }

    /// A JSON string with the standard escapes. Control characters must
    /// be escaped; `\uXXXX` is decoded for the BMP (surrogates refused —
    /// manifest fields are ASCII).
    fn string(&mut self) -> Result<String, ManifestParseError> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let b = *self
                .bytes
                .get(self.pos)
                .ok_or(ManifestParseError::Malformed)?;
            self.pos += 1;
            match b {
                b'"' => return Ok(out),
                b'\\' => {
                    let e = *self
                        .bytes
                        .get(self.pos)
                        .ok_or(ManifestParseError::Malformed)?;
                    self.pos += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let mut code: u32 = 0;
                            for _ in 0..4 {
                                let h = *self
                                    .bytes
                                    .get(self.pos)
                                    .ok_or(ManifestParseError::Malformed)?;
                                self.pos += 1;
                                code = code * 16
                                    + (h as char)
                                        .to_digit(16)
                                        .ok_or(ManifestParseError::Malformed)?;
                            }
                            out.push(char::from_u32(code).ok_or(ManifestParseError::Malformed)?);
                        }
                        _ => return Err(ManifestParseError::Malformed),
                    }
                }
                0x00..=0x1f => return Err(ManifestParseError::Malformed),
                _ => {
                    // Copy the whole UTF-8 scalar (input was validated).
                    let start = self.pos - 1;
                    let len = utf8_len(b);
                    let end = start + len;
                    let s = core::str::from_utf8(
                        self.bytes
                            .get(start..end)
                            .ok_or(ManifestParseError::Malformed)?,
                    )
                    .map_err(|_| ManifestParseError::Malformed)?;
                    out.push_str(s);
                    self.pos = end;
                }
            }
            if out.len() > MAX_MANIFEST_BYTES {
                return Err(ManifestParseError::TooLarge);
            }
        }
    }

    fn string_field(&mut self, field: &'static str) -> Result<String, ManifestParseError> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err(ManifestParseError::WrongType(field));
        }
        self.string()
    }

    fn number_field(&mut self, field: &'static str) -> Result<u64, ManifestParseError> {
        let start = self.pos;
        while self.bytes.get(self.pos).is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(ManifestParseError::WrongType(field));
        }
        // No fraction/exponent/sign: size is a plain byte count. A
        // following '.'/'e'/'-' makes the object malformed, caught by
        // the caller's ',' / '}' expectation.
        let digits = core::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| ManifestParseError::Malformed)?;
        if digits.len() > 1 && digits.starts_with('0') {
            return Err(ManifestParseError::Malformed);
        }
        digits
            .parse::<u64>()
            .map_err(|_| ManifestParseError::Malformed)
    }
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >> 5 == 0b110 {
        2
    } else if first >> 4 == 0b1110 {
        3
    } else {
        4
    }
}

// ---------------------------------------------------------------------------
// base64 / hex (bounded, strict)
// ---------------------------------------------------------------------------

/// Standard base64 with padding, strict: length a multiple of 4, no
/// whitespace, padding only at the end. Bounded by the manifest cap.
pub fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() % 4 != 0 || bytes.len() > MAX_MANIFEST_BYTES {
        return None;
    }
    let value = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let padding = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if padding > 2 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks_exact(4) {
        let mut acc: u32 = 0;
        for (i, &b) in chunk.iter().enumerate() {
            acc <<= 6;
            if b == b'=' {
                // Padding only in the final chunk's last two slots.
                if chunk.as_ptr() as usize != bytes[bytes.len() - 4..].as_ptr() as usize || i < 2 {
                    return None;
                }
            } else {
                acc |= value(b)?;
            }
        }
        out.push((acc >> 16) as u8);
        out.push((acc >> 8) as u8);
        out.push(acc as u8);
    }
    out.truncate(out.len() - padding);
    Some(out)
}

/// Exactly 64 hex chars (either case decodes; the manifest validation
/// separately requires lowercase, since the string is signed verbatim).
pub fn decode_hex_32(s: &str) -> Option<[u8; 32]> {
    let bytes = s.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = (bytes[2 * i] as char).to_digit(16)?;
        let lo = (bytes[2 * i + 1] as char).to_digit(16)?;
        out[i] = ((hi << 4) | lo) as u8;
    }
    Some(out)
}

pub fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

// ---------------------------------------------------------------------------
// Signature verification + streaming hash
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyError {
    /// No public key embedded in this build (empty placeholder).
    NoKeyConfigured,
    /// Embedded key does not parse, or is not RSA-3072.
    BadKey,
    /// Signature does not verify over the canonical payload.
    BadSignature,
}

impl VerifyError {
    pub fn message(self) -> &'static str {
        match self {
            VerifyError::NoKeyConfigured => {
                "No signing key embedded in this build — install refused. Update over USB."
            }
            VerifyError::BadKey => {
                "Embedded signing key is invalid — install refused. Update over USB."
            }
            VerifyError::BadSignature => {
                "Update signature does not verify — refused. The running firmware is untouched."
            }
        }
    }
}

/// Verify a manifest's RSA-3072 PKCS#1 v1.5 SHA-256 signature over its
/// canonical payload against a SubjectPublicKeyInfo DER public key.
/// An empty key is [`VerifyError::NoKeyConfigured`], never a pass.
pub fn verify_manifest_signature(
    manifest: &Manifest,
    public_key_der: &[u8],
) -> Result<(), VerifyError> {
    if public_key_der.is_empty() {
        return Err(VerifyError::NoKeyConfigured);
    }
    let digest = Sha256::digest(manifest.canonical_payload().as_bytes());
    verify_rsa3072_pkcs1v15_sha256(public_key_der, &digest, &manifest.signature)
}

/// Host verify: pure-Rust `rsa`. This is the path the openssl vector
/// tests exercise; the ESP path below must match it exactly.
#[cfg(not(target_os = "espidf"))]
fn verify_rsa3072_pkcs1v15_sha256(
    public_key_der: &[u8],
    digest: &[u8],
    signature: &[u8],
) -> Result<(), VerifyError> {
    use rsa::pkcs8::DecodePublicKey;
    use rsa::traits::SignatureScheme;
    let key =
        rsa::RsaPublicKey::from_public_key_der(public_key_der).map_err(|_| VerifyError::BadKey)?;
    // RSA-3072 only (AR2026-006 policy): a smaller key embedded by
    // mistake must not silently weaken verification.
    if rsa::traits::PublicKeyParts::size(&key) != SIGNATURE_LEN {
        return Err(VerifyError::BadKey);
    }
    rsa::Pkcs1v15Sign::new::<Sha256>()
        .verify(&key, digest, signature)
        .map_err(|_| VerifyError::BadSignature)
}

/// ESP verify: ESP-IDF's mbedTLS, already linked into every variant
/// (Wi-Fi WPA3 / TLS), so the pure-Rust `rsa` crate no longer ships
/// in the firmware image (Phase 2.3, audit §2.7). Same policy as
/// the host path: SPKI DER, RSA type, exactly 3072 bits, PKCS#1
/// v1.5 over the SHA-256 digest. UNVERIFIED on hardware — the first
/// real CHECK against a signed manifest is the gate.
#[cfg(target_os = "espidf")]
fn verify_rsa3072_pkcs1v15_sha256(
    public_key_der: &[u8],
    digest: &[u8],
    signature: &[u8],
) -> Result<(), VerifyError> {
    use esp_idf_svc::sys::*;
    // SAFETY: ctx is initialised before use and freed on every path;
    // all pointers/lengths come from live slices.
    unsafe {
        let mut ctx: mbedtls_pk_context = core::mem::zeroed();
        mbedtls_pk_init(&mut ctx);
        let parsed =
            mbedtls_pk_parse_public_key(&mut ctx, public_key_der.as_ptr(), public_key_der.len());
        if parsed != 0
            || mbedtls_pk_get_type(&ctx) != mbedtls_pk_type_t_MBEDTLS_PK_RSA
            || mbedtls_pk_get_bitlen(&ctx) != SIGNATURE_LEN * 8
        {
            mbedtls_pk_free(&mut ctx);
            return Err(VerifyError::BadKey);
        }
        let rc = mbedtls_pk_verify(
            &mut ctx,
            mbedtls_md_type_t_MBEDTLS_MD_SHA256,
            digest.as_ptr(),
            digest.len(),
            signature.as_ptr(),
            signature.len(),
        );
        mbedtls_pk_free(&mut ctx);
        if rc == 0 {
            Ok(())
        } else {
            Err(VerifyError::BadSignature)
        }
    }
}

/// Streaming SHA-256 for the image download: feed chunks as they land
/// in the OTA slot, compare at the end. Also counts bytes so a short
/// or over-long download is caught even before the hash compare.
#[derive(Default)]
pub struct StreamingHasher {
    inner: Sha256,
    pub len: u64,
}

impl StreamingHasher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, chunk: &[u8]) {
        self.inner.update(chunk);
        self.len += chunk.len() as u64;
    }

    pub fn percent_of(&self, total: u64) -> u8 {
        if total == 0 {
            return 100;
        }
        ((self.len.saturating_mul(100)) / total).min(100) as u8
    }

    /// True only when exactly `expected_len` bytes hashed to
    /// `expected_sha256`.
    pub fn matches(self, expected_len: u64, expected_sha256: &[u8; 32]) -> bool {
        self.len == expected_len && self.inner.finalize().as_slice() == expected_sha256
    }
}

/// The CHECK decision, pure: validate the manifest, then (only for a
/// newer version) verify the signature. Returns the state to show and
/// the offered version to remember. `UpToDate` needs no signature — an
/// old image is refused either way, and demanding a valid signature
/// for it would only produce scarier errors. A newer version with no
/// key embedded reports [`OtaState::NoKeyConfigured`] with the version
/// still surfaced.
pub fn check_decision(
    manifest: &Manifest,
    expected_variant: &str,
    running: Version,
    public_key_der: &[u8],
) -> (OtaState, Option<Version>) {
    match validate_manifest(&manifest.fields(), expected_variant, running) {
        Err(e) => (
            OtaState::Failed {
                reason: e.message().to_string(),
            },
            None,
        ),
        Ok(ManifestDecision::UpToDate(version)) => (OtaState::UpToDate, Some(version)),
        Ok(ManifestDecision::Available(version)) => {
            match verify_manifest_signature(manifest, public_key_der) {
                Ok(()) => (OtaState::Available { version }, Some(version)),
                Err(VerifyError::NoKeyConfigured) => (OtaState::NoKeyConfigured, Some(version)),
                Err(e) => (
                    OtaState::Failed {
                        reason: e.message().to_string(),
                    },
                    Some(version),
                ),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Shared handle (UI <-> OTA thread)
// ---------------------------------------------------------------------------

// Host builds only queue/inspect commands; the fields are read by the
// ESP transport thread.
#[cfg_attr(not(target_os = "espidf"), allow(dead_code))]
enum OtaCommand {
    Check { host: String },
    Install { host: String },
}

struct OtaInner {
    /// Variant registered by `spawn` (ESP only): the lazy thread
    /// needs it when the first command queues.
    #[cfg(target_os = "espidf")]
    variant: std::sync::Mutex<Option<&'static str>>,
    /// True while the lazy OTA thread is alive. Guarded together
    /// with `command` (see transport::ensure_thread).
    #[cfg(target_os = "espidf")]
    thread_running: std::sync::Mutex<bool>,
    state: std::sync::Mutex<OtaState>,
    available_version: std::sync::Mutex<Option<Version>>,
    /// Manifest from the last successful CHECK, signature already
    /// verified. INSTALL consumes it (and re-verifies).
    manifest: std::sync::Mutex<Option<Manifest>>,
    command: std::sync::Mutex<Option<OtaCommand>>,
}

/// Handle shared between the UI and the OTA thread. The UI calls
/// [`OtaHandle::request_check`] / [`OtaHandle::request_install`] on
/// explicit taps only and mirrors [`OtaHandle::snapshot`] into the
/// settings screen. Nothing polls the daemon on its own.
#[derive(Clone)]
pub struct OtaHandle {
    inner: std::sync::Arc<OtaInner>,
}

impl Default for OtaHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl OtaHandle {
    pub fn new() -> Self {
        Self {
            inner: std::sync::Arc::new(OtaInner {
                #[cfg(target_os = "espidf")]
                variant: std::sync::Mutex::new(None),
                #[cfg(target_os = "espidf")]
                thread_running: std::sync::Mutex::new(false),
                state: std::sync::Mutex::new(OtaState::Idle),
                available_version: std::sync::Mutex::new(None),
                manifest: std::sync::Mutex::new(None),
                command: std::sync::Mutex::new(None),
            }),
        }
    }

    /// CHECK tap. Returns the new state; a command is queued only when
    /// a check will actually run (valid host, not busy).
    pub fn request_check(&self, daemon_host: &str) -> OtaState {
        let (next, queued) = {
            let mut state = self.inner.state.lock().unwrap();
            match open_solar_esp32_model::ota::on_check_requested(&state, daemon_host) {
                Some(next) => {
                    let queued = next == OtaState::Checking;
                    if queued {
                        *self.inner.command.lock().unwrap() = Some(OtaCommand::Check {
                            host: daemon_host.trim().to_string(),
                        });
                    }
                    *state = next.clone();
                    (next, queued)
                }
                None => (state.clone(), false),
            }
        };
        #[cfg(target_os = "espidf")]
        if queued {
            transport::ensure_thread(self);
        }
        #[cfg(not(target_os = "espidf"))]
        let _ = queued;
        next
    }

    /// INSTALL tap. Only a verified `Available` state proceeds.
    pub fn request_install(&self, daemon_host: &str) -> OtaState {
        let (next, queued) = {
            let mut state = self.inner.state.lock().unwrap();
            match open_solar_esp32_model::ota::on_install_requested(&state, key_configured()) {
                Some(next) => {
                    let queued = next == OtaState::Verifying;
                    if queued {
                        *self.inner.command.lock().unwrap() = Some(OtaCommand::Install {
                            host: daemon_host.trim().to_string(),
                        });
                    }
                    *state = next.clone();
                    (next, queued)
                }
                None => (state.clone(), false),
            }
        };
        #[cfg(target_os = "espidf")]
        if queued {
            transport::ensure_thread(self);
        }
        #[cfg(not(target_os = "espidf"))]
        let _ = queued;
        next
    }

    /// Daemon host changed in Settings: forget any prior check result
    /// (it described a different daemon). Ignored while busy — the UI
    /// already refuses host edits mid-download.
    pub fn reset(&self, daemon_host: &str) {
        let mut state = self.inner.state.lock().unwrap();
        if state.is_busy() {
            return;
        }
        *self.inner.manifest.lock().unwrap() = None;
        *self.inner.available_version.lock().unwrap() = None;
        *self.inner.command.lock().unwrap() = None;
        *state = if open_solar_esp32_model::ota::valid_daemon_host(daemon_host) {
            OtaState::Idle
        } else {
            OtaState::NoHostConfigured
        };
    }

    /// (state, offered version) for the settings screen.
    pub fn snapshot(&self) -> (OtaState, Option<Version>) {
        (
            self.inner.state.lock().unwrap().clone(),
            *self.inner.available_version.lock().unwrap(),
        )
    }

    #[cfg(target_os = "espidf")]
    fn set_state(&self, state: OtaState) {
        *self.inner.state.lock().unwrap() = state;
    }

    #[cfg(target_os = "espidf")]
    fn fail(&self, reason: String) {
        self.set_state(OtaState::Failed { reason });
    }
}

// ---------------------------------------------------------------------------
// ESP transport
// ---------------------------------------------------------------------------

/// Confirm the running image after a successful boot, cancelling
/// rollback. Call once the UI is up (slint: after network + UI init) —
/// earlier defeats rollback, never means a good update rolls back on
/// the next power cut. A no-op success when the running slot is not
/// pending verification (factory/USB image, or already confirmed).
/// Call before spawning the OTA thread: `EspOta` is a singleton.
#[cfg(target_os = "espidf")]
pub fn mark_running_valid() -> Result<(), String> {
    use open_solar_esp32_model::ota::{rollback_decision, RollbackAction, SlotState};
    let mut ota = esp_idf_svc::ota::EspOta::new()
        .map_err(|e| format!("ota: cannot obtain EspOta to mark valid: {e:?}"))?;
    // Map the running slot state through the model helper so the
    // decision logic stays host-tested. An unreadable state is treated
    // as pending: confirming is the safe direction once boot succeeded,
    // and esp_ota_mark_app_valid_cancel_rollback is harmless otherwise.
    let slot = match ota.get_running_slot() {
        Ok(slot) => match slot.state {
            esp_idf_svc::ota::SlotState::Factory => SlotState::Factory,
            esp_idf_svc::ota::SlotState::Unverified => SlotState::PendingVerify,
            esp_idf_svc::ota::SlotState::Valid => SlotState::Valid,
            esp_idf_svc::ota::SlotState::Invalid => SlotState::Invalid,
            esp_idf_svc::ota::SlotState::Unknown => SlotState::PendingVerify,
        },
        Err(e) => {
            log::warn!("ota: running slot state unreadable ({e:?}) — confirming anyway");
            SlotState::PendingVerify
        }
    };
    match rollback_decision(slot, true) {
        RollbackAction::MarkValid => ota
            .mark_running_slot_valid()
            .map_err(|e| format!("ota: mark valid failed: {e:?}")),
        _ => Ok(()),
    }
}

#[cfg(target_os = "espidf")]
mod transport {
    use super::*;
    use esp_idf_svc::http::client::{
        Configuration, EspHttpConnection, FollowRedirectsPolicy, Method,
    };
    use std::time::Duration;

    /// Register the OTA client for `variant`. No thread is spawned
    /// here (Phase 2.3, audit §2.7): the 16 KB OTA stack used to
    /// idle for the life of the panel waiting for a tap that may
    /// never come. The thread spawns lazily on the first queued
    /// CHECK/INSTALL (`ensure_thread`) and exits when its queue
    /// drains. Always returns `true` — registration cannot fail;
    /// a lazy spawn failure surfaces as a Failed state on the tap.
    pub fn spawn(variant: &'static str, handle: OtaHandle) -> bool {
        *handle.inner.variant.lock().unwrap() = Some(variant);
        true
    }

    /// Spawn the OTA thread if a command is queued and none is
    /// running. `command` is held across the running check so the
    /// exiting thread (which clears `thread_running` under the same
    /// lock) cannot strand a freshly queued command.
    pub fn ensure_thread(handle: &OtaHandle) {
        let Some(variant) = *handle.inner.variant.lock().unwrap() else {
            return;
        };
        let command = handle.inner.command.lock().unwrap();
        if command.is_none() {
            return;
        }
        let mut running = handle.inner.thread_running.lock().unwrap();
        if *running {
            return;
        }
        *running = true;
        drop(running);
        drop(command);
        let thread_handle = handle.clone();
        let spawned = std::thread::Builder::new()
            .name("ota".into())
            .stack_size(16384)
            .spawn(move || run(variant, thread_handle));
        if let Err(e) = spawned {
            *handle.inner.thread_running.lock().unwrap() = false;
            log::error!("ota: thread spawn failed: {e}");
            handle.fail(format!("Could not start the update thread ({e})."));
        }
    }

    fn run(variant: &'static str, handle: OtaHandle) {
        loop {
            let command = handle.inner.command.lock().unwrap().take();
            match command {
                Some(OtaCommand::Check { host }) => check(variant, &host, &handle),
                Some(OtaCommand::Install { host }) => install(variant, &host, &handle),
                None => {
                    // Queue drained: release the 16 KB stack. Clear
                    // `thread_running` under the command lock so a
                    // command queued concurrently either is seen
                    // here (loop continues) or spawns a fresh thread.
                    let command = handle.inner.command.lock().unwrap();
                    if command.is_none() {
                        *handle.inner.thread_running.lock().unwrap() = false;
                        return;
                    }
                }
            }
        }
    }

    /// HTTP GET with redirects refused: the daemon serves these paths
    /// directly, and a redirect would send the panel somewhere the
    /// user never configured. (The signature would still protect the
    /// image; refusing is simpler and more honest.)
    fn http_get(url: &str) -> Result<EspHttpConnection, String> {
        let conf = Configuration {
            buffer_size: Some(4096),
            timeout: Some(Duration::from_secs(15)),
            follow_redirects_policy: FollowRedirectsPolicy::FollowNone,
            ..Default::default()
        };
        let mut conn = EspHttpConnection::new(&conf)
            .map_err(|e| format!("Cannot reach the daemon ({e:?})."))?;
        conn.initiate_request(Method::Get, url, &[])
            .map_err(|e| format!("Cannot reach the daemon ({e:?})."))?;
        conn.initiate_response()
            .map_err(|e| format!("Daemon did not respond ({e:?})."))?;
        let status = conn.status();
        if status != 200 {
            return Err(format!(
                "Daemon answered HTTP {status} — no update offered for this panel."
            ));
        }
        Ok(conn)
    }

    fn check(variant: &'static str, host: &str, handle: &OtaHandle) {
        let url = manifest_url(host, variant);
        log::info!("ota: checking {url}");
        let mut conn = match http_get(&url) {
            Ok(c) => c,
            Err(reason) => return handle.fail(reason),
        };
        let mut body = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            match conn.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    body.extend_from_slice(&buf[..n]);
                    if body.len() > MAX_MANIFEST_BYTES {
                        return handle.fail(ManifestParseError::TooLarge.message());
                    }
                }
                Err(e) => {
                    return handle.fail(format!("Reading the update manifest failed ({e:?})."))
                }
            }
        }
        let manifest = match parse_manifest(&body) {
            Ok(m) => m,
            Err(e) => return handle.fail(e.message()),
        };
        let (state, offered) = check_decision(
            &manifest,
            variant,
            running_version(),
            OTA_RSA3072_PUBLIC_KEY_DER,
        );
        log::info!(
            "ota: daemon offers {} {} ({} bytes) -> {state:?}",
            manifest.variant,
            manifest.version,
            manifest.size
        );
        // Only a verified, installable manifest is kept for INSTALL.
        *handle.inner.manifest.lock().unwrap() = if state.can_install() {
            Some(manifest)
        } else {
            None
        };
        *handle.inner.available_version.lock().unwrap() = offered;
        handle.set_state(state);
    }

    fn install(variant: &'static str, host: &str, handle: &OtaHandle) {
        let manifest = handle.inner.manifest.lock().unwrap().take();
        let Some(manifest) = manifest else {
            return handle
                .fail("No verified update ready — tap CHECK FOR UPDATE first.".to_string());
        };
        // Re-validate + re-verify at install time: the stored manifest
        // is trusted only as far as this check, never on CHECK's say-so.
        handle.set_state(OtaState::Verifying);
        let (state, _) = check_decision(
            &manifest,
            variant,
            running_version(),
            OTA_RSA3072_PUBLIC_KEY_DER,
        );
        if !state.can_install() {
            if let OtaState::Available { version } = &state {
                *handle.inner.available_version.lock().unwrap() = Some(*version);
            }
            return handle.set_state(state);
        }
        match download_and_activate(variant, host, &manifest, handle) {
            Ok(()) => {
                handle.set_state(OtaState::ReadyToReboot);
                log::info!(
                    "ota: {} installed to the inactive slot — rebooting",
                    manifest.version
                );
                // Let the UI show the restarting state before we go.
                std::thread::sleep(Duration::from_millis(1500));
                esp_idf_hal::reset::restart();
            }
            Err(reason) => {
                log::warn!("ota: install failed: {reason}");
                handle.fail(reason);
            }
        }
    }

    /// Stream the image into the inactive slot while hashing, then
    /// validate + switch the boot partition. Every early return drops
    /// the `EspOtaUpdate`, which aborts the slot (`esp_ota_abort`):
    /// the running firmware and boot partition stay untouched.
    fn download_and_activate(
        variant: &'static str,
        host: &str,
        manifest: &Manifest,
        handle: &OtaHandle,
    ) -> Result<(), String> {
        let url = image_url(host, variant);
        log::info!("ota: downloading {url} ({} bytes)", manifest.size);
        let mut conn = http_get(&url)?;
        if let Some(len) = conn.header("Content-Length") {
            if len.parse::<u64>().ok() != Some(manifest.size) {
                return Err(format!(
                    "Daemon image size ({len}) does not match the signed manifest ({}) — refused.",
                    manifest.size
                ));
            }
        }
        let mut ota = esp_idf_svc::ota::EspOta::new()
            .map_err(|e| format!("OTA unavailable on this panel ({e:?})."))?;
        let mut update = ota
            .initiate_update_with_known_size(manifest.size as usize)
            .map_err(|e| format!("Cannot open the update slot ({e:?})."))?;
        handle.set_state(OtaState::Downloading { percent: 0 });
        let mut hasher = StreamingHasher::new();
        let mut buf = vec![0u8; 4096];
        let mut last_percent = 0u8;
        loop {
            let n = conn
                .read(&mut buf)
                .map_err(|e| format!("Download interrupted ({e:?}) — update aborted."))?;
            if n == 0 {
                break;
            }
            if hasher.len + n as u64 > manifest.size {
                return Err(
                    "Daemon sent more data than the signed manifest allows — update aborted."
                        .to_string(),
                );
            }
            update
                .write(&buf[..n])
                .map_err(|e| format!("Writing the update slot failed ({e:?}) — aborted."))?;
            hasher.update(&buf[..n]);
            let percent = hasher.percent_of(manifest.size);
            if percent != last_percent {
                last_percent = percent;
                handle.set_state(OtaState::Downloading { percent });
            }
        }
        handle.set_state(OtaState::Verifying);
        if hasher.len != manifest.size {
            return Err(format!(
                "Download incomplete ({} of {} bytes) — update aborted.",
                hasher.len, manifest.size
            ));
        }
        if !hasher.matches(manifest.size, &manifest.sha256) {
            return Err(
                "Downloaded image checksum does not match the signed manifest — update aborted."
                    .to_string(),
            );
        }
        // esp_ota_end validates the image itself; activate() is
        // esp_ota_set_boot_partition. Hash first, boot switch last.
        let finished = update
            .finish()
            .map_err(|e| format!("Update image failed validation ({e:?}) — aborted."))?;
        finished
            .activate()
            .map_err(|e| format!("Cannot switch the boot partition ({e:?})."))?;
        Ok(())
    }
}

#[cfg(target_os = "espidf")]
pub use transport::spawn;

#[cfg(test)]
mod tests {
    use super::*;
    use open_solar_esp32_model::ota::VARIANT_SLINT_P4;

    /// TEST ONLY RSA-3072 public key (SubjectPublicKeyInfo DER) and
    /// signature, generated with openssl for this test vector (regenerated
    /// Dec 12, 2026 when the variant id changed muse-p4 -> slint-p4):
    ///   openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072
    ///   canonical = "opensolarpi-firmware\nslint-p4\n0.2.0\n123456\n<sha256>"
    ///   openssl dgst -sha256 -sign test-priv.pem canonical
    /// The private key was never committed and this key must NEVER be
    /// used as the production key (OTA_RSA3072_PUBLIC_KEY_DER stays
    /// empty until Kiel embeds the real one).
    const TEST_PUBLIC_KEY_DER: &[u8] = &[
        0x30, 0x82, 0x01, 0xa2, 0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01,
        0x01, 0x01, 0x05, 0x00, 0x03, 0x82, 0x01, 0x8f, 0x00, 0x30, 0x82, 0x01, 0x8a, 0x02, 0x82,
        0x01, 0x81, 0x00, 0xc3, 0x99, 0x3c, 0x2c, 0xb0, 0x6f, 0x47, 0xd1, 0xbf, 0xfe, 0x64, 0x72,
        0xb8, 0xf9, 0x24, 0x6d, 0x5d, 0xf9, 0xb0, 0x10, 0xcb, 0x05, 0x5f, 0x19, 0xe6, 0xa8, 0x98,
        0x8a, 0x4f, 0x1d, 0x73, 0xfe, 0xbd, 0xf0, 0x81, 0x62, 0x38, 0x86, 0x3e, 0xc2, 0x93, 0x9d,
        0x21, 0x2e, 0xf8, 0xe2, 0xc6, 0x98, 0xf1, 0x32, 0x78, 0xdd, 0xa1, 0x3e, 0xf4, 0xa0, 0x40,
        0xd7, 0x0a, 0xb4, 0xaa, 0xb8, 0xbb, 0xdf, 0xa6, 0x5f, 0xce, 0x2a, 0xbe, 0x5b, 0x90, 0xc6,
        0x1e, 0xad, 0x8a, 0x7f, 0x7c, 0x31, 0x83, 0xa1, 0x41, 0x29, 0x0d, 0x70, 0x53, 0xaf, 0xb2,
        0xac, 0x19, 0x5f, 0x0c, 0x74, 0xef, 0xd7, 0x36, 0x1a, 0x66, 0xd0, 0x25, 0x80, 0xa6, 0x49,
        0x84, 0x18, 0x92, 0xd1, 0x07, 0x50, 0xa5, 0x4f, 0x59, 0x25, 0xd6, 0x83, 0xc2, 0xcc, 0xfa,
        0xbb, 0xbc, 0x84, 0x81, 0xda, 0x3d, 0x4d, 0xa1, 0x80, 0x32, 0xc3, 0xd6, 0xd3, 0x20, 0xfb,
        0xb0, 0xe6, 0x52, 0xe2, 0x44, 0x59, 0x53, 0xdc, 0x5e, 0x5d, 0xce, 0x76, 0x78, 0x32, 0xd7,
        0xc4, 0x36, 0xc5, 0x19, 0x7e, 0xfd, 0x84, 0x09, 0x83, 0x8a, 0x7b, 0x48, 0xda, 0x9d, 0x1b,
        0x34, 0x5d, 0xd3, 0xd8, 0x41, 0xeb, 0xa5, 0x7e, 0x2d, 0x7c, 0x0b, 0x1e, 0xed, 0x88, 0x61,
        0xd4, 0x1a, 0xe1, 0x6d, 0x28, 0xfa, 0x61, 0x2d, 0x5b, 0xa8, 0xf4, 0x2e, 0x30, 0xa7, 0xbc,
        0x54, 0xb4, 0x13, 0xb9, 0xc8, 0x65, 0xdc, 0x64, 0x73, 0xf7, 0xca, 0x99, 0x68, 0x1d, 0x6b,
        0x0b, 0x56, 0xb5, 0xa4, 0xab, 0x2f, 0x6f, 0x2b, 0xe9, 0xcd, 0x2d, 0x8f, 0x6b, 0xf2, 0xac,
        0x52, 0xd5, 0x1e, 0x61, 0x63, 0x84, 0xfe, 0x8a, 0xdf, 0x81, 0x58, 0x08, 0x25, 0x1a, 0xb3,
        0xb3, 0x9b, 0xb6, 0xd5, 0x51, 0xc6, 0x8c, 0x0f, 0x58, 0x39, 0x21, 0x85, 0x8b, 0x95, 0xd8,
        0x11, 0x86, 0x22, 0xfa, 0x34, 0x91, 0xf5, 0xa7, 0x73, 0x14, 0x84, 0xf0, 0xe6, 0x5d, 0x54,
        0x7b, 0x34, 0x28, 0x81, 0x6a, 0x36, 0x95, 0x14, 0x9c, 0x07, 0xc0, 0x4b, 0x2c, 0xa5, 0x5e,
        0x25, 0xbe, 0xfc, 0x26, 0x41, 0xe9, 0x57, 0xd0, 0x37, 0x82, 0x92, 0xae, 0xf6, 0xb7, 0x3e,
        0xcd, 0xc5, 0x66, 0x61, 0x0b, 0x14, 0x93, 0xa7, 0xdf, 0x95, 0xe1, 0xcb, 0xea, 0xcc, 0x04,
        0x26, 0x68, 0x7c, 0x83, 0x67, 0x07, 0x37, 0xa5, 0x58, 0x3b, 0x43, 0xa7, 0xdd, 0x29, 0x0b,
        0x0c, 0x8e, 0xc1, 0xd1, 0xe1, 0x56, 0x4d, 0x80, 0xf5, 0xff, 0xbd, 0x39, 0x21, 0x18, 0x6f,
        0xf0, 0x29, 0xd8, 0x20, 0x89, 0x23, 0xcb, 0x12, 0xff, 0xdc, 0xf0, 0x0c, 0xca, 0xd1, 0x62,
        0x97, 0x27, 0x8e, 0xa0, 0x83, 0x1c, 0x12, 0x3d, 0x8b, 0xb1, 0x90, 0xf5, 0xc4, 0xd4, 0x93,
        0xc2, 0x88, 0x5d, 0x81, 0xa8, 0xc4, 0x2f, 0x64, 0x75, 0x99, 0x16, 0x55, 0x02, 0x03, 0x01,
        0x00, 0x01,
    ];
    const TEST_SHA256_HEX: &str =
        "ba75cbb1862a9c652e5d3ebebad019f88d96373dbdb29a59480150119217a46b";
    const TEST_SIGNATURE_B64: &str = "Iu7M3NXkgbqoMg5QnGKgkqaNVQHBXFT3JyGn8Zif6Y7axgcPq9BwFNIWHAqadm5vtd3BXO6fy6G+0gVS/SQN7TN8Z46wqb9G3utNcv2GigMDswDRLBWmeP/uxL14XwSY7Z+kasWCpIe0KiyODBl81sCEUL2q9XaADyAJCNFuNWiIKUUgmnEREQhT5o1osSibaAklopr1PtlMrYggrAd6DgEWkqdYnWHxqRb44MPiZO3vTHvBPAJlEb8vy9Q6IcIF95mvoFe3RzEO428NFZ5KoiEGdK0fod8J7jEUwxxza+1pgkdqpSdAgg1S9CSfGMRqOtmEYWAUyzQ0YG8MYIHqePGHBWlS1XSczBJBEZEYWtn07UiYK4lcKashmuP/8r26QY1u9UsswRme1vn1QLk2ChWTuYxkaTfVDFmCIBEFUrH2Ue5kCKozayfiOZOaIYaHd72s0GUftG58BjpbVIY4P4KhyNW3RKCQoJg4BZTlmQKYK/d45H9QR6lZhPEu+3BK";

    fn test_manifest_json() -> String {
        format!(
            "{{\"variant\":\"slint-p4\",\"version\":\"0.2.0\",\"size\":123456,\"sha256\":\"{TEST_SHA256_HEX}\",\"signature\":\"{TEST_SIGNATURE_B64}\"}}"
        )
    }

    #[test]
    fn parse_and_verify_real_rsa3072_vector() {
        let m = parse_manifest(test_manifest_json().as_bytes()).unwrap();
        assert_eq!(m.variant, "slint-p4");
        assert_eq!(m.version, "0.2.0");
        assert_eq!(m.size, 123456);
        assert_eq!(m.signature.len(), SIGNATURE_LEN);
        assert_eq!(encode_hex(&m.sha256), TEST_SHA256_HEX);
        // The openssl signature verifies over the canonical payload.
        assert_eq!(verify_manifest_signature(&m, TEST_PUBLIC_KEY_DER), Ok(()));
        // Full CHECK decision: newer + verified = Available.
        let (state, offered) = check_decision(
            &m,
            VARIANT_SLINT_P4,
            Version::new(0, 1, 0),
            TEST_PUBLIC_KEY_DER,
        );
        assert_eq!(
            state,
            OtaState::Available {
                version: Version::new(0, 2, 0)
            }
        );
        assert_eq!(offered, Some(Version::new(0, 2, 0)));
        // Same manifest against a newer running version: up to date,
        // no downgrade (and no signature demand).
        let (state, _) = check_decision(
            &m,
            VARIANT_SLINT_P4,
            Version::new(0, 3, 0),
            TEST_PUBLIC_KEY_DER,
        );
        assert_eq!(state, OtaState::UpToDate);
    }

    #[test]
    fn tampered_manifest_fails_signature() {
        let base = parse_manifest(test_manifest_json().as_bytes()).unwrap();
        // Every signed field, tampered one at a time.
        for tampered in [
            Manifest {
                version: "0.2.1".into(),
                ..base.clone()
            },
            Manifest {
                size: 123457,
                ..base.clone()
            },
            Manifest {
                sha256_hex: "aa75cbb1862a9c652e5d3ebebad019f88d96373dbdb29a59480150119217a46b"
                    .into(),
                ..base.clone()
            },
            Manifest {
                variant: "agc-p4".into(),
                ..base.clone()
            },
        ] {
            assert_eq!(
                verify_manifest_signature(&tampered, TEST_PUBLIC_KEY_DER),
                Err(VerifyError::BadSignature),
                "{tampered:?}"
            );
        }
        // A flipped signature byte fails too.
        let mut bad_sig = base.clone();
        bad_sig.signature[100] ^= 0x01;
        assert_eq!(
            verify_manifest_signature(&bad_sig, TEST_PUBLIC_KEY_DER),
            Err(VerifyError::BadSignature)
        );
        // Wrong variant is refused before signature is even consulted.
        let (state, _) =
            check_decision(&base, "agc-p4", Version::new(0, 1, 0), TEST_PUBLIC_KEY_DER);
        assert!(matches!(state, OtaState::Failed { .. }));
    }

    #[test]
    fn empty_or_wrong_key_refuses_install_but_reports_version() {
        let m = parse_manifest(test_manifest_json().as_bytes()).unwrap();
        assert_eq!(
            verify_manifest_signature(&m, &[]),
            Err(VerifyError::NoKeyConfigured)
        );
        assert_eq!(
            verify_manifest_signature(&m, b"not a key"),
            Err(VerifyError::BadKey)
        );
        // Production placeholder is empty: CHECK reports the version,
        // INSTALL is refused.
        assert!(!key_configured());
        let (state, offered) = check_decision(
            &m,
            VARIANT_SLINT_P4,
            Version::new(0, 1, 0),
            OTA_RSA3072_PUBLIC_KEY_DER,
        );
        assert_eq!(state, OtaState::NoKeyConfigured);
        assert_eq!(offered, Some(Version::new(0, 2, 0)));
        assert!(!state.can_install());
    }

    #[test]
    fn manifest_parse_is_bounded_and_strict() {
        // Whitespace + field order do not matter.
        let pretty = format!(
            "{{ \"signature\" : \"{}\" , \"size\" : 123456 , \"sha256\" : \"{}\" , \"version\" : \"0.2.0\" , \"variant\" : \"slint-p4\" }}",
            TEST_SIGNATURE_B64, TEST_SHA256_HEX
        );
        assert!(parse_manifest(pretty.as_bytes()).is_ok());
        let good = test_manifest_json();
        for (json, why) in [
            ("".to_string(), "empty"),
            ("[]".to_string(), "not an object"),
            ("{}".to_string(), "missing fields"),
            (
                good.replace("\"size\":123456", "\"size\":\"123456\""),
                "size as string",
            ),
            (
                good.replace("\"size\":123456", "\"size\":-1"),
                "negative size",
            ),
            (
                good.replace("\"size\":123456", "\"size\":1.5"),
                "float size",
            ),
            (
                good.replace(
                    "\"variant\":\"slint-p4\"",
                    "\"variant\":\"slint-p4\",\"variant\":\"slint-p4\"",
                ),
                "duplicate",
            ),
            (
                good.replace("\"variant\"", "\"channel\":\"stable\",\"variant\""),
                "unknown field",
            ),
            (format!("{good} trailing"), "trailing junk"),
            (good.replace(TEST_SHA256_HEX, "xyz"), "bad sha hex"),
            (
                good.replace(TEST_SIGNATURE_B64, "!!!not-base64!!!"),
                "bad base64",
            ),
            (
                good.replace(TEST_SIGNATURE_B64, "aGVsbG8="),
                "short signature",
            ),
        ] {
            assert!(parse_manifest(json.as_bytes()).is_err(), "{why}: {json}");
        }
        let huge = vec![b' '; MAX_MANIFEST_BYTES + 1];
        assert_eq!(parse_manifest(&huge), Err(ManifestParseError::TooLarge));
        assert_eq!(
            parse_manifest(&[0xff, 0xfe]),
            Err(ManifestParseError::NotUtf8)
        );
    }

    #[test]
    fn base64_and_hex_decoders_are_strict() {
        assert_eq!(decode_base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(decode_base64("aGVsbG8h").unwrap(), b"hello!");
        assert_eq!(decode_base64("YQ==").unwrap(), b"a");
        for bad in [
            "",
            "YQ",
            "YQ=",
            "Y Q==",
            "YQ==YQ==",
            "====",
            "aGVsbG8",
            "aGVsbG8=\n",
        ] {
            assert_eq!(decode_base64(bad), None, "{bad:?}");
        }
        assert_eq!(
            decode_hex_32(TEST_SHA256_HEX)
                .map(|h| encode_hex(&h))
                .as_deref(),
            Some(TEST_SHA256_HEX)
        );
        assert_eq!(decode_hex_32("abc"), None);
        assert_eq!(decode_hex_32(&"z".repeat(64)), None);
    }

    #[test]
    fn streaming_hasher_counts_and_matches() {
        // sha256("opensolarpi test firmware image") == TEST_SHA256_HEX,
        // fed in awkward chunks like a socket would deliver.
        let data = b"opensolarpi test firmware image";
        let mut h = StreamingHasher::new();
        h.update(&data[..7]);
        h.update(&[]);
        h.update(&data[7..]);
        assert_eq!(h.len, data.len() as u64);
        assert_eq!(h.percent_of(data.len() as u64), 100);
        let expected = decode_hex_32(TEST_SHA256_HEX).unwrap();
        assert!(h.matches(data.len() as u64, &expected));
        // Short, long and wrong-content downloads all fail.
        let mut short = StreamingHasher::new();
        short.update(&data[..10]);
        assert!(!short.matches(data.len() as u64, &expected));
        let mut wrong = StreamingHasher::new();
        wrong.update(b"opensolarpi test firmware imagf");
        assert!(!wrong.matches(data.len() as u64, &expected));
        let mut h2 = StreamingHasher::new();
        h2.update(&[0u8; 50]);
        assert_eq!(h2.percent_of(200), 25);
        assert_eq!(h2.percent_of(0), 100);
    }

    #[test]
    fn handle_gates_check_and_install_taps() {
        let handle = OtaHandle::new();
        // No host: honest state, no command queued.
        assert_eq!(handle.request_check(""), OtaState::NoHostConfigured);
        assert!(handle.inner.command.lock().unwrap().is_none());
        // INSTALL from a non-Available state is ignored.
        assert_eq!(
            handle.request_install("192.168.1.10"),
            OtaState::NoHostConfigured
        );
        // CHECK with a host queues exactly one command; a second tap
        // while Checking is ignored.
        assert_eq!(handle.request_check("192.168.1.10"), OtaState::Checking);
        assert!(matches!(
            *handle.inner.command.lock().unwrap(),
            Some(OtaCommand::Check { .. })
        ));
        assert_eq!(handle.request_check("192.168.1.10"), OtaState::Checking);
        assert_eq!(handle.snapshot().0, OtaState::Checking);
        // Running version parses (Cargo.toml stays major.minor.patch).
        assert_eq!(running_version().to_string(), FIRMWARE_VERSION);
    }
}

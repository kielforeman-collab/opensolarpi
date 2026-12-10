//! OTA update & secure-boot signing policy (PLAN.md §3, §9).
//!
//! Policy ONLY — there is no OTA apply code in this crate yet. This module
//! exists so that whenever an update path is added, it must first pass
//! this gate.
//!
//! - Advisory AR2026-006: ECDSA secure boot is broken at the ROM level on
//!   shipping ESP32-P4 silicon (invalid signatures accepted, no software
//!   fix). This policy rejects ECDSA and requires RSA-3072 for secure boot
//!   and OTA image verification.
//! - Never update silently: an update needs an explicit operator action
//!   (USB `espflash`, or a manual trigger from Settings once PLAN.md §11
//!   item 5 is decided).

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
/// touching flash. Policy only — no download, verify, or apply happens here.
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
}

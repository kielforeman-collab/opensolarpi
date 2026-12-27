//! First-run (onboarding) screen — Phase 1 #2 + Phase 1b #3.
//!
//! Shown on first boot when no owner exists, and never again once the
//! site is claimed. Two QRs, both EcLevel H with the UFP centre emblem
//! (see `auth::qr_image_with_logo`):
//! - Left: the onboarding payload (plain link
//!   `http://<lan-ip>:<serving-port>/setup?v=1&host=…&ip=…&site=…&pub=…
//!   &claim=OSP-XXXX-XXXX&exp=…`, openable by any phone camera) +
//!   the 8-char claim code in
//!   large type as the no-camera fallback.
//! - Right: the Tailscale interactive-login URL, with states waiting /
//!   waiting-for-approval / connected / login-expired / no-internet.
//!
//! Daemon contract (landed in `edge/` on this branch —
//! `edge/crates/opensolar-api/src/setup.rs`,
//! `edge/crates/opensolar-core/src/onboarding.rs`,
//! `edge/crates/opensolar-core/src/providers.rs`):
//! - `GET /api/v1/setup/state` ->
//!   `{claimed, owner_exists, setup_required, site_id, site_name,
//!     claim_code?, onboarding_uri?}` — the URI is the canonical
//!   `http://<lan-ip>:<serving-port>/setup?v=1&host=…&site=…&pub=…&claim=…&exp=…&ip=…`
//!   (optional `&name=…`), fresh 15-minute expiry per call.
//! - `POST /api/v1/remote/tailscale/login/start` `{}` and
//!   `GET /api/v1/remote/tailscale/login/status` ->
//!   `{phase: "idle"|"starting"|"waiting_login"|"waiting_approval"|
//!     "connected"|"failed"|"expired"|"cancelled", login_url?,
//!     tailnet?, dns_name?, ip_addresses?, detail, error_kind?}`
//!   (`error_kind`: `tailnet_lock` / `needs_approval` / `permission` /
//!   `network` / `other`).
//!
//! Until a daemon with those endpoints answers, the poll falls back
//! to endpoints that exist today: `GET /api/v1/auth/status`
//! (`setup_required` = unclaimed) + `GET /api/v1/remote/status`
//! (`claim_code`, `site_id`, `device_public_key`, `lan_hint`), and
//! the setup-link payload is built client-side from those fields in the
//! same canonical shape. A missing Tailscale login endpoint degrades
//! to `TsState::Unavailable` instead of failing the screen. A daemon
//! that does not answer at all degrades to a waiting state — the

// Phase 2.2: split into submodules; re-exported so every
// existing path keeps working. No items were deleted.
mod poll;
mod ui;

pub use poll::*;
pub use ui::*;

#[cfg(test)]
mod tests;

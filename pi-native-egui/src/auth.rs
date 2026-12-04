//! Edge-admin sign-in + TOTP setup for the egui app.
//!
//! Same endpoints as the web app (`web/src/lib/api.ts`): POST
//! `/api/v1/auth/login` `{password, totp_code}`, POST
//! `/api/v1/auth/totp/setup` -> `{secret, otpauth_uri, qr_svg}`,
//! POST `/api/v1/auth/totp/enable` `{code}`, POST `/api/v1/auth/disable`
//! `{password}`. The token is persisted by `api::save_token` (0600).

use egui::{Color32, ColorImage};

/// Render a QR code (from the otpauth URI) as an egui image with a white
/// quiet zone, so a phone authenticator can scan it off the screen.
pub fn qr_image(otpauth_uri: &str, modules: usize) -> Option<ColorImage> {
    let code = qrcode::QrCode::new(otpauth_uri.as_bytes()).ok()?;
    let w = code.width();
    let colors = code.to_colors();
    // Quiet zone of 4 modules on each side.
    let qz = 4usize;
    let size = w + 2 * qz;
    let mut pixels = vec![Color32::WHITE; size * size];
    for y in 0..w {
        for x in 0..w {
            if colors[y * w + x] == qrcode::Color::Dark {
                pixels[(y + qz) * size + (x + qz)] = Color32::BLACK;
            }
        }
    }
    let _ = modules;
    Some(ColorImage { size: [size, size], source_size: egui::Vec2::new(size as f32, size as f32), pixels })
}

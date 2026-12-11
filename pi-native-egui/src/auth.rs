//! Edge-admin sign-in + TOTP setup for the egui app.
//!
//! Same endpoints as the web app (`web/src/lib/api.ts`): POST
//! `/api/v1/auth/login` `{password, totp_code}`, POST
//! `/api/v1/auth/totp/setup` -> `{secret, otpauth_uri, qr_svg}`,
//! POST `/api/v1/auth/totp/enable` `{code}`, POST `/api/v1/auth/disable`
//! `{password}`. The token is persisted by `api::save_token` (0600).
//!
//! This module also owns QR rendering for the app. Two flavours:
//! - Plain QRs (TOTP setup): `qr_image`, EcLevel M, no logo —
//!   authenticator apps scan these reliably, so they stay plain.
//! - Onboarding / pairing QRs (first-run screen): `qr_image_with_logo`,
//!   EcLevel H (~30% recoverable, per the Phase 1 plan) with the UFP
//!   emblem centred on a white backing at 20% of the symbol width,
//!   never covering a finder/timing pattern or the quiet zone.

use egui::{Color32, ColorImage};
use qrcode::{EcLevel, QrCode};

/// Quiet zone, in modules, on each side of the rendered symbol.
pub const QR_QUIET_ZONE: usize = 4;

/// Fraction of the symbol width the centre emblem may cover
/// (20% — inside the plan's ≤20–25% bound, and inside what EcLevel H
/// can recover).
pub const LOGO_FRACTION: f32 = 0.20;

/// Render a QR code as an egui image with a white quiet zone, at the
/// given error-correction level. One image pixel per module; the caller
/// scales it at draw time.
pub fn qr_image_with_level(payload: &str, level: EcLevel) -> Option<ColorImage> {
    let code = QrCode::with_error_correction_level(payload.as_bytes(), level).ok()?;
    let w = code.width();
    let colors = code.to_colors();
    let qz = QR_QUIET_ZONE;
    let size = w + 2 * qz;
    let mut pixels = vec![Color32::WHITE; size * size];
    for y in 0..w {
        for x in 0..w {
            if colors[y * w + x] == qrcode::Color::Dark {
                pixels[(y + qz) * size + (x + qz)] = Color32::BLACK;
            }
        }
    }
    Some(ColorImage {
        size: [size, size],
        source_size: egui::Vec2::new(size as f32, size as f32),
        pixels,
    })
}

/// Render a QR code (from the otpauth URI) as an egui image with a white
/// quiet zone, so a phone authenticator can scan it off the screen.
/// Plain EcLevel M — TOTP QRs stay plain, never logo-bearing.
pub fn qr_image(otpauth_uri: &str, modules: usize) -> Option<ColorImage> {
    let _ = modules;
    qr_image_with_level(otpauth_uri, EcLevel::M)
}

/// A decoded RGBA emblem, ready to overlay on a QR symbol.
#[derive(Clone, Debug)]
pub struct LogoImage {
    pub rgba: Vec<u8>,
    pub width: usize,
    pub height: usize,
}

/// Load the Starfleet / UFP emblem bundled in `assets/`
/// (light blue on black). The black background is keyed out at overlay
/// time, so only the light-blue delta and rim text show on the white
/// backing — see `overlay_logo`.
pub fn load_emblem() -> Option<LogoImage> {
    let bytes = include_bytes!("../assets/starfleet-emblem.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = (img.width() as usize, img.height() as usize);
    Some(LogoImage {
        rgba: img.into_raw(),
        width,
        height,
    })
}

/// Pixel rect (in image pixels; 1 px = 1 module) the emblem + white
/// backing occupies, centred on the symbol. The emblem side is
/// `LOGO_FRACTION` of the full symbol width (modules + quiet zone);
/// the backing adds one module of white on each side so no dark module
/// touches the emblem.
pub fn logo_rect(code_width: usize) -> (usize, usize, usize, usize) {
    let size = code_width + 2 * QR_QUIET_ZONE;
    let side = ((size as f32 * LOGO_FRACTION) as usize).max(1);
    let mut backing = side + 2; // +1 module of white on each side
                                // Never cover a finder separator: the safe central square is
                                // modules 8..w-8 (finders + separators occupy the outer 8 on each
                                // side). For tiny symbols (version 1) this shrinks the emblem
                                // below 20%; real onboarding payloads encode at version 8+ where
                                // the full 20% fits.
    let safe = code_width.saturating_sub(16);
    if safe > 0 {
        backing = backing.min(safe);
    }
    let off = (size - backing) / 2;
    (off, off, backing, backing)
}

/// True when the emblem rect would cover a finder pattern (the three
/// 7x7 corner squares, incl. their 1-module separators) or a timing
/// pattern (row/column 6). The rect is in image pixels (1 px = 1
/// module); finder/timing coordinates are in modules, offset by the
/// quiet zone.
pub fn logo_covers_finder(code_width: usize) -> bool {
    let (x0, y0, w, h) = logo_rect(code_width);
    let qz = QR_QUIET_ZONE;
    let x1 = x0 + w;
    let y1 = y0 + h;
    // Finder patterns + separators, in module coords.
    let finders = [
        (0usize, 0usize, 8usize, 8usize),   // top-left (+ separator)
        (code_width - 8, 0, code_width, 8), // top-right
        (0, code_width - 8, 8, code_width), // bottom-left
    ];
    for (fx0, fy0, fx1, fy1) in finders {
        let (fx0, fy0, fx1, fy1) = (fx0 + qz, fy0 + qz, fx1 + qz, fy1 + qz);
        if x0 < fx1 && x1 > fx0 && y0 < fy1 && y1 > fy0 {
            return true;
        }
    }
    // Timing patterns: module row 6 and column 6 (between the finders).
    let t = 6 + qz;
    if (y0 <= t && t < y1) || (x0 <= t && t < x1) {
        return true;
    }
    false
}

/// Overlay `logo` on `pixels` (a QR image from
/// `qr_image_with_level`, 1 px = 1 module): white backing rect, then
/// the emblem fitted inside it preserving aspect. Near-black emblem
/// pixels (the emblem's black background) are keyed out to transparent
/// so the white backing shows through — only the light-blue artwork
/// lands on the symbol.
pub fn overlay_logo(pixels: &mut [Color32], size: usize, logo: &LogoImage) {
    let (bx, by, bw, _bh) = logo_rect(size - 2 * QR_QUIET_ZONE);
    // White backing.
    for y in by..by + bw {
        for x in bx..bx + bw {
            pixels[y * size + x] = Color32::WHITE;
        }
    }
    // Emblem, fitted into the backing minus a 1 px white rim.
    // Area-averaged sampling: each destination pixel averages the
    // source block it covers, so the thin delta lines survive the
    // ~40x downscale instead of dissolving into speckles under
    // nearest-neighbour sampling. A block whose average is near-black
    // (the emblem's black background) is keyed out to transparent,
    // leaving the white backing; anything blueish paints.
    let inner = bw.saturating_sub(2);
    if inner == 0 || logo.width == 0 || logo.height == 0 {
        return;
    }
    let scale = (inner as f32 / logo.width as f32).min(inner as f32 / logo.height as f32);
    let dw = ((logo.width as f32 * scale) as usize).max(1);
    let dh = ((logo.height as f32 * scale) as usize).max(1);
    let ox = bx + (bw - dw) / 2;
    let oy = by + (bw - dh) / 2;
    for dy in 0..dh {
        for dx in 0..dw {
            let sx0 = (dx as f32 * logo.width as f32 / dw as f32) as usize;
            let sx1 = (((dx + 1) as f32 * logo.width as f32 / dw as f32) as usize)
                .max(sx0 + 1)
                .min(logo.width);
            let sy0 = (dy as f32 * logo.height as f32 / dh as f32) as usize;
            let sy1 = (((dy + 1) as f32 * logo.height as f32 / dh as f32) as usize)
                .max(sy0 + 1)
                .min(logo.height);
            let (mut sr, mut sg, mut sb, mut n) = (0u32, 0u32, 0u32, 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let i = (sy * logo.width + sx) * 4;
                    sr += logo.rgba[i] as u32;
                    sg += logo.rgba[i + 1] as u32;
                    sb += logo.rgba[i + 2] as u32;
                    n += 1;
                }
            }
            if n == 0 {
                continue;
            }
            let (r, g, b) = ((sr / n) as u8, (sg / n) as u8, (sb / n) as u8);
            // Key out the emblem's black background; keep anything
            // with real blue content (the delta + rim text).
            if r < 48 && g < 48 && b < 48 {
                continue;
            }
            pixels[(oy + dy) * size + (ox + dx)] = Color32::from_rgb(r, g, b);
        }
    }
}

/// Render an onboarding / pairing QR: EcLevel H with the UFP emblem
/// centred on a white backing. Returns None when the payload cannot
/// be encoded at level H, or when the emblem would cover a finder or
/// timing pattern (it never should at 20% — the check is a guard).
pub fn qr_image_with_logo(payload: &str, logo: &LogoImage) -> Option<ColorImage> {
    let mut img = qr_image_with_level(payload, EcLevel::H)?;
    let code_width = img.size[0] - 2 * QR_QUIET_ZONE;
    if logo_covers_finder(code_width) {
        return None;
    }
    let size = img.size[0];
    overlay_logo(&mut img.pixels, size, logo);
    Some(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONBOARD_PAYLOAD: &str = "http://192.168.1.42:8080/setup?v=1&host=opensolar.local&site=osp-home&pub=ed25519%3AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA%3D&claim=OSP-AB12-CD34&exp=1790000000&ip=192.168.1.42";

    #[test]
    fn ec_level_h_qr_renders_for_onboarding_payload() {
        let img = qr_image_with_level(ONBOARD_PAYLOAD, EcLevel::H)
            .expect("EcLevel H must encode the onboarding payload");
        // Version 10 (57 modules) or thereabouts for this payload
        // length at level H; the exact version is the encoder's
        // business, but it must be a real square symbol with a quiet
        // zone and both colours present.
        let w = img.size[0];
        assert!(w >= 21 + 2 * QR_QUIET_ZONE);
        assert_eq!(img.size[0], img.size[1]);
        assert!(img.pixels.iter().any(|p| *p == Color32::BLACK));
        assert!(img.pixels.iter().any(|p| *p == Color32::WHITE));
        // Quiet zone: the outer 4 rows/cols are all white.
        for y in 0..QR_QUIET_ZONE {
            for x in 0..w {
                assert_eq!(img.pixels[y * w + x], Color32::WHITE);
                assert_eq!(img.pixels[(w - 1 - y) * w + x], Color32::WHITE);
            }
        }
    }

    #[test]
    fn totp_qr_stays_plain_ec_level_m() {
        // Same payload at M encodes to a smaller-or-equal symbol and
        // must not carry a logo: qr_image never overlays one.
        let img = qr_image("otpauth://totp/OpenSolarPi?secret=JBSWY3DPEHPK3PXP", 0)
            .expect("TOTP QR must render");
        let img_h = qr_image_with_level(
            "otpauth://totp/OpenSolarPi?secret=JBSWY3DPEHPK3PXP",
            EcLevel::H,
        )
        .expect("H render must work");
        assert!(img.size[0] <= img_h.size[0]);
    }

    #[test]
    fn logo_rect_is_centred_and_within_25_percent() {
        for code_width in [21usize, 25, 29, 33, 41, 45, 57, 77, 97] {
            let (x, y, w, h) = logo_rect(code_width);
            let size = code_width + 2 * QR_QUIET_ZONE;
            assert_eq!(w, h);
            assert_eq!(x, y, "logo rect must be centred");
            // Centred to within one pixel (odd symbol, even backing).
            assert!(
                (x * 2 + w) as i64 - size as i64 == 0 || (x * 2 + w) as i64 - size as i64 == -1
            );
            assert!(
                (w as f32) <= 0.25 * size as f32 + 2.0,
                "backing {w} exceeds 25% of symbol {size}"
            );
            assert!(
                !logo_covers_finder(code_width),
                "logo covers a finder/timing pattern at width {code_width}"
            );
        }
    }

    #[test]
    fn logo_overlay_keeps_quiet_zone_and_finders() {
        let logo = load_emblem().expect("bundled emblem must decode");
        let img = qr_image_with_logo(ONBOARD_PAYLOAD, &logo).expect("logo QR must render");
        let w = img.size[0];
        // Quiet zone still all white after the overlay.
        for y in 0..QR_QUIET_ZONE {
            for x in 0..w {
                assert_eq!(img.pixels[y * w + x], Color32::WHITE);
            }
        }
        // Finder patterns intact: top-left 7x7 block still has its
        // dark border ring (row 0 and col 0 of the code area).
        let qz = QR_QUIET_ZONE;
        for i in 0..7 {
            assert_eq!(
                img.pixels[(qz) * w + (qz + i)],
                Color32::BLACK,
                "top finder row"
            );
            assert_eq!(
                img.pixels[(qz + i) * w + qz],
                Color32::BLACK,
                "left finder col"
            );
        }
        // The centre is no longer pure QR: the white backing + emblem
        // replaced the middle modules.
        let (bx, by, bw, _) = logo_rect(w - 2 * QR_QUIET_ZONE);
        let centre = img.pixels[(by + bw / 2) * w + (bx + bw / 2)];
        assert_ne!(
            centre,
            Color32::BLACK,
            "emblem centre must not be a dark module"
        );
    }

    /// Decode a rendered QR image (upscaled 4x, greyscale) back to
    /// its payload with rqrr. This is a decode check, not a phone
    /// scan — a real phone scan is still an open verification item.
    fn decode_qr(img: &ColorImage) -> Option<String> {
        let scale = 4usize;
        let w = img.size[0] * scale;
        let mut gray = image::GrayImage::new(w as u32, w as u32);
        for y in 0..w {
            for x in 0..w {
                let px = img.pixels[(y / scale) * img.size[0] + (x / scale)];
                gray.put_pixel(
                    x as u32,
                    y as u32,
                    image::Luma([if px == Color32::BLACK { 0 } else { 255 }]),
                );
            }
        }
        let mut prepared = rqrr::PreparedImage::prepare(gray);
        let grids = prepared.detect_grids();
        if grids.len() != 1 {
            return None;
        }
        grids[0].decode().ok().map(|(_, content)| content)
    }

    #[test]
    fn logo_qr_decodes_back_to_payload() {
        let logo = load_emblem().expect("bundled emblem must decode");
        let img = qr_image_with_logo(ONBOARD_PAYLOAD, &logo).expect("logo QR must render");
        let decoded = decode_qr(&img).expect("logo QR must decode");
        assert_eq!(decoded, ONBOARD_PAYLOAD);
        // The plain EcLevel H QR decodes too (baseline).
        let plain = qr_image_with_level(ONBOARD_PAYLOAD, EcLevel::H).expect("plain QR must render");
        assert_eq!(decode_qr(&plain).as_deref(), Some(ONBOARD_PAYLOAD));
        // And a short Tailscale-style login URL with logo.
        let ts = qr_image_with_logo("https://login.tailscale.com/a/DEMO-LOGIN-CODE", &logo)
            .expect("tailscale QR must render");
        assert_eq!(
            decode_qr(&ts).as_deref(),
            Some("https://login.tailscale.com/a/DEMO-LOGIN-CODE")
        );
    }

    #[test]
    fn emblem_decodes_and_has_light_blue_artwork() {
        let logo = load_emblem().expect("bundled emblem must decode");
        assert_eq!((logo.width, logo.height), (554, 568));
        let light_blue = logo
            .rgba
            .chunks_exact(4)
            .filter(|p| p[2] > 100 && p[2] as i16 > p[0] as i16 + 30)
            .count();
        assert!(
            light_blue > 10_000,
            "emblem must carry light-blue artwork, got {light_blue}"
        );
    }
}

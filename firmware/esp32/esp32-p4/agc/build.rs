// Build script for the AGC firmware.
//
// Two jobs:
// 1. ESP-IDF build environment (ESP targets only — see below).
// 2. Glyph atlas: pre-rasterizes the Inter subsets in `assets/` into
//    `atlas.bin` + `atlas.rs` in OUT_DIR, which the Crow UI blits.
//    No TTF parsing happens on the P4 at runtime (Kiel's direction):
//    the firmware only ever copies coverage bytes out of the atlas.
//    (The green wireframe UI keeps its 5x7 bitmap font — the atlas is
//    for the clean-room Crow UI only.)
//
// Atlas format:
// - `atlas.bin`: concatenated per-glyph coverage bitmaps, row-major,
//   one u8 (0..=255) per pixel. Empty glyphs (space) have no bytes.
// - `atlas.rs`: `GlyphMeta` per (scale, char) — byte offset, size,
//   bearing (dx from pen, dy from baseline, both in px), and advance.
//
// Kerning is deliberately NOT baked: Inter carries its kerning in
// GPOS, not in a `kern` table, so `kern_unscaled` reads zero for
// every pair in this charset. Unkerned Inter advances are what the
// atlas uses — all-caps UI text at these sizes reads fine without
// pair kerning, and the advance sums stay exact.
//
// Per-size atlases: the Crow UI runs at two physical sizes and each
// size's glyphs are rasterized at that size — the 1280x800 version is
// NOT the 800x480 bitmaps scaled 1.6x. At 1280x800 the native hi-res
// layout (`crow_hires.rs`) draws in physical coordinates, so its
// scales (2, 3, 4, 6, 8, 9, 14) are baked as-is; 5 and 13 stay for
// the scaled backport the host tests still render (logical scales map
// 2 -> 3, 3 -> 5, 4 -> 6, 5 -> 8, 8 -> 13 at 1.6x). The atlas covers
// the physical scales each size requests:
// - 800x480 (identity, `panel-800x480`): 2, 3, 4, 5, 8.
// - 1280x800 (default): 2, 3, 4, 5, 6, 8, 9, 13, 14.
// - Host builds (the renderer draws both sizes in one binary):
//   the union, 2, 3, 4, 5, 6, 8, 9, 13, 14.
// Weight: scale 2 renders Regular, scale >= 3 renders SemiBold.
// Charset: scales 2-5 additionally bake lowercase + the keyboard
// symbol layer (the Network screen edits case-sensitive MQTT
// credentials — same change the S3 CrowPanel made Dec 12); scales
// 6, 8 and 9 get the full UI set (A-Z, 0-9, space and the
// punctuation/markers the screens use); scales 13 and 14 only
// ever render a percentage, so they alone get digits + '%'. Scale 8
// must be full: at 1280x800 it is the 1.6x image of logical scale 5
// (hero values like "6.53 KW"), which are full strings. Scale 9 is
// the hi-res hero value scale, also full strings.
//
// Reproducibility: the subsets in `assets/` were made from Inter
// (SIL OFL 1.1) with fontTools — see `assets/README.md`.

use std::env;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont};

/// Charset: scales 2-6, 8 and 9 get the full UI set (A-Z, 0-9, space
/// and the punctuation/markers the screens use); scales 13 and 14
/// only ever render a percentage, so they get digits + '%'.
/// NOTE: scale 8 must be the FULL charset, not just digits — at
/// 1280x800 it is the 1.6x image of logical scale 5 (hero values like
/// "6.53 KW", "CHARGING +3.18 KW"), which are full strings. Only
/// scale 13 (the 1.6x image of logical scale 8, the battery SoC) is
/// percentage-only.
const CHARSET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 .:%/-+()<>=°·!▲▼✓—,;";
/// Scales 2-5 additionally bake lowercase + the keyboard symbol
/// layer: the Network screen's MQTT editor is case-sensitive, so
/// its labels, values and edit buffer must render truthfully.
/// (Scale 5 is the 1.6x image of logical scale 3, which the
/// scaled-backport host renders use for Network values/keys.)
const CHARSET_TEXT: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789 .:%/-+()<>=°·!▲▼✓—,;@#$^&*_[]{}'\"?\\`~|";
/// Scales 13/14 only ever render a percentage ("82%") — or "—%" when
/// no live SoC has been polled yet (live mode boots empty).
const CHARSET_BIG: &str = "0123456789%—";

/// Physical scales baked for the 800x480 panel (identity).
const SCALES_SMALL: [u8; 5] = [2, 3, 4, 5, 8];
/// Physical scales baked for the 1280x800 panel (1.6x-mapped).
const SCALES_LARGE: [u8; 9] = [2, 3, 4, 5, 6, 8, 9, 13, 14];
/// Host builds bake the union so one binary renders both sizes.
const SCALES_HOST: [u8; 9] = [2, 3, 4, 5, 6, 8, 9, 13, 14];

/// Inter cap height / units-per-em (2048): 1490/2048 = 0.7275.
/// em px = round(scale * 7 / 0.7275).
fn em_px(scale: u8) -> f32 {
    (scale as f32 * 7.0 / 0.7275).round()
}

fn charset_for(scale: u8) -> &'static str {
    match scale {
        13 | 14 => CHARSET_BIG,
        2..=5 => CHARSET_TEXT,
        _ => CHARSET,
    }
}

fn main() {
    // ESP-IDF build environment (sets up include paths, link args —
    // including the `--ldproxy-linker` arg ldproxy needs — and sdkconfig).
    // Without this call the link step fails: rustc invokes ldproxy with
    // no `--ldproxy-linker` argument and ldproxy panics.
    //
    // ESP targets only, decided at run time from TARGET: the host build
    // renders screens to PPM files and has no IDF to configure. (A `cfg`
    // would not work here — build scripts compile for the host, so
    // `cfg(target_os)` is always the host OS.)
    let is_esp = env::var("TARGET")
        .map(|t| t.contains("espidf"))
        .unwrap_or(false);
    if is_esp {
        embuild::espidf::sysenv::output();
    }

    // Which physical scales to bake: per panel size on ESP targets,
    // the union on host (one binary renders both sizes).
    let small_panel = env::var("CARGO_FEATURE_PANEL_800X480").is_ok();
    let scales: &[u8] = if !is_esp {
        &SCALES_HOST
    } else if small_panel {
        &SCALES_SMALL
    } else {
        &SCALES_LARGE
    };

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/Inter-Regular-subset.ttf");
    println!("cargo:rerun-if-changed=assets/Inter-SemiBold-subset.ttf");

    let regular = fs::read(manifest.join("assets/Inter-Regular-subset.ttf"))
        .expect("read Inter-Regular-subset.ttf");
    let semibold = fs::read(manifest.join("assets/Inter-SemiBold-subset.ttf"))
        .expect("read Inter-SemiBold-subset.ttf");
    let reg = FontRef::try_from_slice(&regular).expect("parse Inter-Regular subset");
    let semi = FontRef::try_from_slice(&semibold).expect("parse Inter-SemiBold subset");

    let mut blob: Vec<u8> = Vec::new();
    // One baked glyph: (scale, char) -> coverage offset, size,
    // bearing (dx from pen, dy from baseline), advance in px.
    struct Baked {
        scale: u8,
        ch: char,
        offset: u32,
        w: u8,
        h: u8,
        dx: i8,
        dy: i8,
        advance: f32,
    }
    let mut metas: Vec<Baked> = Vec::new();

    for &scale in scales {
        let em = em_px(scale);
        let font = if scale == 2 { &reg } else { &semi };
        let scaled = font.as_scaled(PxScale::from(em));
        let chars: Vec<char> = charset_for(scale).chars().collect();

        for ch in chars {
            let id: GlyphId = font.glyph_id(ch);
            let advance = scaled.h_advance(id);
            let glyph = id.with_scale_and_position(PxScale::from(em), ab_glyph::point(0.0, 0.0));
            let Some(outlined) = font.outline_glyph(glyph) else {
                // No outline (space): no bytes, advance only.
                metas.push(Baked {
                    scale,
                    ch,
                    offset: 0,
                    w: 0,
                    h: 0,
                    dx: 0,
                    dy: 0,
                    advance,
                });
                continue;
            };
            let bounds = outlined.px_bounds();
            let w = (bounds.max.x - bounds.min.x) as i32;
            let h = (bounds.max.y - bounds.min.y) as i32;
            assert!(
                (0..=255).contains(&w) && (0..=255).contains(&h),
                "glyph {ch:?} at scale {scale} too large: {w}x{h}"
            );
            assert!(
                (-128..=127).contains(&(bounds.min.x as i32))
                    && (-128..=127).contains(&(bounds.min.y as i32)),
                "glyph {ch:?} at scale {scale} bearing out of i8 range"
            );
            let mut px = vec![0u8; (w * h).max(0) as usize];
            outlined.draw(|dx, dy, cov| {
                let v = (cov.clamp(0.0, 1.0) * 255.0).round() as u8;
                px[dy as usize * w as usize + dx as usize] = v;
            });
            let offset = blob.len() as u32;
            blob.extend_from_slice(&px);
            metas.push(Baked {
                scale,
                ch,
                offset,
                w: w as u8,
                h: h as u8,
                dx: bounds.min.x as i8,
                dy: bounds.min.y as i8,
                advance,
            });
        }
    }

    fs::write(out_dir.join("atlas.bin"), &blob).expect("write atlas.bin");

    let mut rs = String::new();
    rs.push_str("// Generated by build.rs — do not edit. See build.rs for the format.\n\n");
    rs.push_str("/// One pre-rasterized glyph: byte offset into the atlas blob,\n");
    rs.push_str("/// size in px, bearing (dx from pen, dy from baseline), advance in px.\n");
    rs.push_str("#[derive(Clone, Copy, Debug)]\n");
    rs.push_str("pub struct GlyphMeta {\n");
    rs.push_str("    pub offset: u32,\n    pub w: u8,\n    pub h: u8,\n    pub dx: i8,\n    pub dy: i8,\n    pub advance: f32,\n}\n\n");
    rs.push_str("/// Look up a pre-rasterized glyph. `None` if the (scale, char)\n");
    rs.push_str("/// pair was not baked — the caller renders it blank (and\n");
    rs.push_str("/// debug-asserts, so the host tests catch a missing glyph).\n");
    rs.push_str("pub fn glyph_meta(scale: u8, ch: char) -> Option<GlyphMeta> {\n");
    rs.push_str("    Some(match (scale, ch) {\n");
    for m in &metas {
        let lit = match m.ch {
            '\'' => "'\\''".to_string(),
            '\\' => "'\\\\'".to_string(),
            c => format!("'{c}'"),
        };
        rs.push_str(&format!(
            "        ({}, {lit}) => GlyphMeta {{ offset: {}, w: {}, h: {}, dx: {}, dy: {}, advance: {:?} }},\n",
            m.scale, m.offset, m.w, m.h, m.dx, m.dy, m.advance
        ));
    }
    rs.push_str("        _ => return None,\n    })\n}\n");

    let mut f = fs::File::create(out_dir.join("atlas.rs")).expect("create atlas.rs");
    f.write_all(rs.as_bytes()).expect("write atlas.rs");

    println!(
        "cargo:warning=agc atlas: {} glyphs, {} bytes coverage (scales {:?})",
        metas.len(),
        blob.len(),
        scales
    );
}

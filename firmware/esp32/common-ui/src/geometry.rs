//! Panel/touch geometry shared by the direct-draw variants.

/// GT911 touch scaling for one panel: the coordinate range the touch
/// IC reports in, and the display size those coordinates scale to.
///
/// On every panel this project targets the GT911 is strapped for the
/// panel's native resolution, so both ranges are the panel size and
/// the mapping is identity. The AGC variant used to hardcode
/// 1280x800 for both ranges even in its 800x480 build, which scaled
/// every tap by 0.625 and made the right/bottom of the small panel
/// unreachable (audit §2.7). Deriving both from the actual panel
/// size is the fix; a future panel whose touch IC reports a
/// different range gets its own constructor here, with a test.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchScale {
    /// Coordinate range the GT911 reports in.
    pub touch_w: f32,
    pub touch_h: f32,
    /// Display size the coordinates scale to.
    pub display_w: f32,
    pub display_h: f32,
}

impl TouchScale {
    /// Identity scaling for a panel whose GT911 reports in panel
    /// pixels (all current panels: 1280x800, 800x480, 480x320).
    pub const fn for_panel(width: usize, height: usize) -> Self {
        Self {
            touch_w: width as f32,
            touch_h: height as f32,
            display_w: width as f32,
            display_h: height as f32,
        }
    }

    /// Map one raw touch point into display coordinates, clamped to
    /// the panel. Pure — the same arithmetic `common::touch` applies
    /// on device, kept here so it is host-tested.
    pub fn map(&self, raw_x: f32, raw_y: f32) -> (f32, f32) {
        let x = raw_x * self.display_w / self.touch_w;
        let y = raw_y * self.display_h / self.touch_h;
        (
            x.clamp(0.0, (self.display_w - 1.0).max(0.0)),
            y.clamp(0.0, (self.display_h - 1.0).max(0.0)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_scale_is_identity_at_every_panel_size() {
        for (w, h) in [(1280, 800), (800, 480), (480, 320)] {
            let s = TouchScale::for_panel(w, h);
            assert_eq!(s.touch_w, w as f32);
            assert_eq!(s.touch_h, h as f32);
            assert_eq!(s.display_w, w as f32);
            assert_eq!(s.display_h, h as f32);
            // Corners and centre map to themselves (clamped inside).
            assert_eq!(s.map(0.0, 0.0), (0.0, 0.0));
            assert_eq!(
                s.map(w as f32 / 2.0, h as f32 / 2.0),
                (w as f32 / 2.0, h as f32 / 2.0)
            );
            assert_eq!(
                s.map(w as f32 - 1.0, h as f32 - 1.0),
                (w as f32 - 1.0, h as f32 - 1.0)
            );
        }
    }

    #[test]
    fn small_panel_taps_are_not_scaled_down() {
        // Regression (audit §2.7): the 800x480 AGC build hardcoded a
        // 1280x800 touch range, so a tap at the panel's right edge
        // landed at x=500. The panel-derived scale keeps it at 799.
        let s = TouchScale::for_panel(800, 480);
        assert_eq!(s.map(799.0, 479.0), (799.0, 479.0));
    }
}

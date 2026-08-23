//! The one conversion chain between the three units text has to live in.
//!
//! A style names its size in *points*, because that is what every font UI and
//! Pepakura's `.pdo` records use. The document measures everything in
//! *centimeters*. cosmic-text lays out in *pixels*, and its glyph cache keys
//! include the pixel size a glyph was rasterized at.
//!
//! Rather than let a screen resolution leak into any of that, layout runs at a
//! fixed [`RASTER_DPI`]: a "pixel" here is always 1/300 inch, on any display, at
//! any zoom. The renderer scales the resulting glyph images by the camera, so
//! text stays sharp far past the point a screen-resolution raster gives up, and
//! a printed page is a 1:1 blit rather than a resample.

/// The resolution glyphs are laid out and rasterized at.
///
/// Deliberately equal to `pp_draw::print::DEFAULT_PRINT_DPI`; the constant lives
/// here rather than there because `pp_draw` depends on this crate and not the
/// other way around. [`crate::tests::the_raster_dpi_matches_print`] would be the
/// place to assert that if the dependency ever runs both ways.
pub const RASTER_DPI: f32 = 300.0;

/// Points per inch. Fixed by the definition of a typographic point.
const PT_PER_IN: f32 = 72.0;
/// Centimeters per inch. Fixed by the definition of the inch.
const CM_PER_IN: f32 = 2.54;

/// Layout pixels per point, i.e. what a `size_pt` becomes as a font size.
pub const PX_PER_PT: f32 = RASTER_DPI / PT_PER_IN;
/// Centimeters per layout pixel, i.e. what a laid-out extent becomes on paper.
pub const CM_PER_PX: f32 = CM_PER_IN / RASTER_DPI;

/// A point size as the pixel size to lay it out at.
#[inline]
pub fn pt_to_px(pt: f32) -> f32 {
    pt * PX_PER_PT
}

/// A laid-out length as its physical size on the page.
#[inline]
pub fn px_to_cm(px: f32) -> f32 {
    px * CM_PER_PX
}

/// A physical length on the page as a length in layout pixels.
#[inline]
pub fn cm_to_px(cm: f32) -> f32 {
    cm / CM_PER_PX
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unit_chain_round_trips() {
        for cm in [0.1_f32, 1.0, 2.54, 21.0] {
            assert!((px_to_cm(cm_to_px(cm)) - cm).abs() < 1e-4, "{cm} cm did not survive");
        }
    }

    /// The numbers the rest of the crate reasons about informally, pinned so a
    /// change to `RASTER_DPI` shows up as a failing test rather than as text
    /// that is quietly the wrong size.
    #[test]
    fn a_twelve_point_line_is_the_size_it_should_be() {
        // 12 pt is 1/6 inch, which is 0.4233 cm, and 50 px at 300 DPI.
        assert!((pt_to_px(12.0) - 50.0).abs() < 1e-3);
        assert!((px_to_cm(pt_to_px(12.0)) - 0.42333).abs() < 1e-4);
    }
}

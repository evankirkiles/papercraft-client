//! Shaping, laying out and measuring the text placed on the pages.
//!
//! The engine owns *what* the text says and how it looks; this crate owns
//! turning that into positioned glyphs. It sits between [`pp_core`], which must
//! stay free of any font machinery - it is the serialization model, it compiles
//! for native, and the server links it - and `pp_draw`, which needs the shaped
//! glyphs to fill its atlas.
//!
//! The split is deliberate and is the reason this is a crate rather than a
//! module. A [`pp_core::print::TextBox`] stores `bounds` in centimeters, which
//! the page-grid fitting reads; it cannot compute that itself without knowing
//! how wide a string of a given font is. So [`TextSystem::layout`] takes the
//! state mutably and writes measured bounds *back* into it, exactly as the
//! browser rasterizer used to. `pp_core` keeps `bounds` as the plain cached
//! field it has always been.
//!
//! A consumer with no `TextSystem` - a `.pdo` import, a save-file test, the
//! server - sees whatever bounds were last written or loaded. That is not an
//! error; it is the same position such a consumer was already in when the
//! glyphs could only be drawn by a browser.

pub mod fonts;
pub mod system;
pub mod units;

pub use system::{TextSystem, PLACEHOLDER};

pub use units::{cm_to_px, pt_to_px, px_to_cm, CM_PER_PX, PX_PER_PT, RASTER_DPI};

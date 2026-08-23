//! The faces that travel with the app.
//!
//! A document names its font by family, so a page authored here has to look the
//! same when it is reopened elsewhere - and that only holds for faces the app
//! carries. The default family is compiled in so text always renders
//! immediately, on a native build and a `.pdo` import as much as in a browser;
//! every other family is fetched by the client and handed to
//! [`TextSystem::register_font`](crate::TextSystem::register_font).
//!
//! Faces here must be TTF or OTF. The editor package's `fonts/files` are woff2,
//! which is a web transport wrapper that fontdb and skrifa cannot read; those
//! files stay where they are, used by the DOM font picker's previews only.

/// The family a box falls back to, and the one that is compiled in.
pub const FALLBACK_FAMILY: &str = pp_core::print::text_box::DEFAULT_FONT_FAMILY;

/// The faces compiled into the binary, as `(family, file bytes)`.
///
/// Only the default family. Compiling in all four would put most of a megabyte
/// of glyphs into the wasm binary to render text most documents never use;
/// the rest are fetched by the client and registered at runtime. What the
/// default buys is that *something* always renders: on a native build, on a
/// `.pdo` import, and on the first frame before any fetch has resolved.
///
/// This is Inter instanced to `wght=400 opsz=14` and subset to the Latin range,
/// which is 96 KB against the 877 KB of the variable original. Regenerate with
/// `fontTools.varLib.instancer` followed by `fontTools.subset`; the license it
/// ships under is beside it in `fonts/OFL.txt`.
pub const BUNDLED: &[(&str, &[u8])] =
    &[(FALLBACK_FAMILY, include_bytes!("../fonts/Inter-Regular.ttf"))];

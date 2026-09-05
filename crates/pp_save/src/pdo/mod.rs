//! Import of Pepakura Designer `.pdo` files.
//!
//! A PDO holds both a 3D model and the unfolded, page-arranged papercraft built
//! from it, which is the same pair of things this editor works with. The import
//! carries all of it across: geometry, textures, the cut lines that define the
//! pieces, the position each piece occupies on its printed sheet, and the images
//! and captions the author pinned to the pages.
//!
//! A caption names the font its author had installed, which is a bare Windows
//! family this app has no file for and no way to fetch. Those are substituted
//! for the bundled default on the way in - see
//! [`pp_core::print::resolve_font_family`] - and named in
//! [`ImportReport::substituted_fonts`], since it changes how the sheet looks.
//!
//! ```no_run
//! # fn main() -> anyhow::Result<()> {
//! let bytes = std::fs::read("model.pdo")?;
//! let (state, report) = pp_save::pdo::import(&bytes)?;
//! println!("{} of {} pieces placed", report.pieces_placed, report.pieces_total);
//! # Ok(())
//! # }
//! ```
//!
//! Files that Pepakura has password-locked are byte-shifted with a key derived
//! from the password and are rejected as [`PdoError::Encrypted`]; they have to
//! be unlocked in Pepakura first.

use thiserror::Error;

mod format;
mod import;

pub use format::{Document, PageSetup, PlacedImage, PlacedText};
pub use import::ImportReport;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PdoError {
    #[error("not a Pepakura file (bad magic)")]
    NotAPdo,
    #[error("file ends mid-record")]
    Truncated,
    #[error("file is password-locked; unlock it in Pepakura Designer first")]
    Encrypted,
    #[error("malformed Pepakura file: {0}")]
    Malformed(&'static str),
}

/// Which axis points up in the source model.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum UpAxis {
    /// Pepakura's usual convention.
    #[default]
    Y,
    /// For models authored Z-up, which would otherwise import lying down.
    Z,
}

#[derive(Debug, Clone, Copy)]
pub struct ImportOptions {
    pub up_axis: UpAxis,
    /// Extra multiplier on the model's physical size. The import is already
    /// scaled so the pieces come out at their printed dimensions.
    pub scale: f32,
    /// Page geometry to lay the pieces out on, overriding the file's own.
    ///
    /// Piece positions are absolute, so which sheet a piece lands on depends on
    /// the page size and margins. Set this to re-tile a layout onto different
    /// paper; note that a layout arranged for one size can overhang another,
    /// which [`ImportReport::overhanging_parts`] reports.
    pub page: Option<PageSetup>,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self { up_axis: UpAxis::default(), scale: 1.0, page: None }
    }
}

/// Imports a `.pdo`, using the page layout the file itself specifies.
pub fn import(data: &[u8]) -> Result<(pp_core::State, ImportReport), PdoError> {
    import_with(data, &ImportOptions::default())
}

/// Imports a `.pdo` with explicit options.
pub fn import_with(
    data: &[u8],
    opts: &ImportOptions,
) -> Result<(pp_core::State, ImportReport), PdoError> {
    let doc = Document::parse(data)?;
    import::import(&doc, opts)
}

//! Placing an uploaded image onto the pages.
//!
//! The picture is decoded and parked in `State` here rather than only inside
//! the command, so the drop pays for one decode and not two: by the time
//! [`AddImageBoxCommand::execute`] runs, its asset is already present and it
//! skips straight to placing the box. That the image outlives the command is the
//! point - undoing the drop deliberately keeps the pixels around, so redoing it
//! is instant.

use pp_core::{
    add_image_box::AddImageBoxCommand,
    material::Image,
    measures::Dimensions,
    print::{PrintLayout, CM_PER_INCH},
    CommandType, ImageAssetId, ImageBoxId,
};
use pp_editor::{
    viewport::{Viewport, ViewportContent},
    Editor,
};

/// The resolution a dropped image is assumed to be authored at, which is what
/// turns its pixel dimensions into a physical size on the page. Matches the
/// resolution printing rasterizes at, so an image dropped at its natural size
/// prints pixel-for-pixel.
const IMPORT_DPI: f32 = pp_draw::print::DEFAULT_PRINT_DPI;

/// Why an image couldn't be placed.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ImageDropError {
    /// The drop didn't land on a 2D view. Images live on the pages, and there
    /// is nowhere to put one in the folded 3D view.
    NotOverPages,
    /// The bytes weren't an image we can read.
    Undecodable,
}

impl std::error::Error for ImageDropError {}
impl core::fmt::Display for ImageDropError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NotOverPages => write!(f, "Images can only be dropped onto the 2D page view"),
            Self::Undecodable => write!(f, "That file isn't an image we can read"),
        }
    }
}

/// A fresh id for a layout image.
///
/// Random rather than sequential because two clients editing the same document
/// mint these independently, with no chance to agree on a counter.
fn next_image_box_id() -> ImageBoxId {
    let word = || (js_sys::Math::random() * f64::from(u32::MAX)) as u64;
    // Never zero: the select buffer reads a zero id as "nothing was drawn here".
    ImageBoxId((word() << 32 | word()) | 1)
}

/// The command that drops `bytes` at `pos`, in logical canvas pixels.
///
/// Decodes and registers the image as a side effect - see the module docs.
pub(crate) fn add_image_command(
    state: &mut pp_core::State,
    editor: &Editor,
    bytes: &[u8],
    pos: cgmath::Point2<f32>,
) -> Result<CommandType, ImageDropError> {
    let asset = ImageAssetId::of(bytes);
    if state.image_for_asset(asset).is_none() {
        let image = Image::decode(bytes, format!("Image {:016x}", asset.0))
            .ok_or(ImageDropError::Undecodable)?;
        state.insert_image_asset(asset, || image);
    }
    let image = state.image_for_asset(asset).ok_or(ImageDropError::Undecodable)?;
    let size = fit_to_page(&state.printing, image);

    let (viewport, cutting) = cutting_viewport_at(editor, pos)?;
    let center = cutting.world_pos(&viewport.bounds, pos * editor.layout.dpr);

    Ok(CommandType::AddImageBox(AddImageBoxCommand::new(
        next_image_box_id(),
        bytes,
        size,
        [center.x, center.y],
    )))
}

/// The cutting viewport under `pos` (in logical canvas pixels), if any.
fn cutting_viewport_at(
    editor: &Editor,
    pos: cgmath::Point2<f32>,
) -> Result<(&Viewport, &pp_editor::viewport::cutting::CuttingViewport), ImageDropError> {
    let pos = pos * editor.layout.dpr;
    editor
        .layout
        .viewports
        .values()
        .filter(|viewport| viewport.bounds.area.contains(&pos))
        .find_map(|viewport| match &viewport.content {
            ViewportContent::Cutting(cutting) => Some((viewport, cutting)),
            ViewportContent::Folding(_) => None,
        })
        .ok_or(ImageDropError::NotOverPages)
}

/// How big an image should land, in centimeters.
///
/// Its pixels are read at [`IMPORT_DPI`], which is what a photo or a scan is
/// implicitly sized at, and then shrunk to fit the printable area if that comes
/// out larger than a sheet - an image nobody can print isn't a useful default.
fn fit_to_page(printing: &PrintLayout, image: &Image) -> Dimensions<f32> {
    let cm = |px: u32| (px.max(1) as f32) / IMPORT_DPI * CM_PER_INCH;
    let (width, height) = (cm(image.width), cm(image.height));

    let page = printing.page_size.dimensions();
    let printable = Dimensions {
        width: (page.width - printing.page_margin_start.x - printing.page_margin_end.x).max(1.0),
        height: (page.height - printing.page_margin_start.y - printing.page_margin_end.y).max(1.0),
    };
    let scale = (printable.width / width).min(printable.height / height).min(1.0);
    Dimensions { width: width * scale, height: height * scale }
}

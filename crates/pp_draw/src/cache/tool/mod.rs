use pp_editor::{tool::Tool, ViewportId};
use rotate::RotateToolGPU;
use select_box::SelectBoxToolGPU;
use select_paint::SelectPaintToolGPU;
use translate::TranslateToolGPU;

use crate::gpu;

pub mod rotate;
pub mod select_box;
pub mod select_paint;
pub mod translate;

/// Represents the currently-bound tool in the viewport
#[derive(Debug)]
pub struct ActiveToolGPU {
    /// The viewport this tool is active in (it is only drawn in this viewport)
    pub viewport: ViewportId,
    /// The GPU resources for this tool
    pub tool: ToolGPU,
}

#[derive(Debug)]
pub enum ToolGPU {
    SelectBox(SelectBoxToolGPU),
    SelectPaint(SelectPaintToolGPU),
    Rotate(RotateToolGPU),
    /// Scale draws the same guide line as rotate, so it reuses those resources
    /// rather than carrying a duplicate uniform and shader of its own.
    Scale(RotateToolGPU),
    Translate(TranslateToolGPU),
}

impl ToolGPU {
    /// Creates a new GPU tool context
    pub fn new(ctx: &gpu::Context, tool: &Tool) -> Self {
        match tool {
            // Drawing out a text box shows the same dashed rectangle a box
            // select does, which is also the right affordance for it, so it
            // borrows those resources the way `Scale` borrows rotate's. The
            // uniform is just the two corners, which is all either tool has.
            Tool::SelectBox(_) | Tool::PlaceText(_) => Self::SelectBox(SelectBoxToolGPU::new(ctx)),
            Tool::SelectPaint(tool) => Self::SelectPaint(SelectPaintToolGPU::new(ctx, tool)),
            Tool::Rotate(_) => Self::Rotate(RotateToolGPU::new(ctx)),
            Tool::Scale(_) => Self::Scale(RotateToolGPU::new(ctx)),
            Tool::Translate(tool) => Self::Translate(TranslateToolGPU::new(ctx, tool)),
        }
    }
}

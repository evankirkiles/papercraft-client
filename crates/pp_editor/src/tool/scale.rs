use cgmath::{InnerSpace, Matrix4, MetricSpace};
use pp_core::{
    print::TextAlign,
    scale_boxes::{ScaleBoxesCommand, ScaledImage, ScaledText, TextSize},
    ImageBoxId, TextBoxId,
};

use crate::viewport::{cutting::CuttingViewport, ViewportBounds};

use super::ToolCreationError;

/// How close to the pivot the cursor may get before the scale factor stops
/// shrinking. Without a floor, dragging onto the center collapses the selection
/// to nothing - and past it, mirrors it - neither of which is recoverable by
/// dragging back out.
const MIN_FACTOR: f32 = 0.01;

/// The narrowest a text box may be dragged, in centimeters. A box with no width
/// at all would wrap every glyph onto a line of its own, which is neither useful
/// nor obviously recoverable.
const MIN_WIDTH_CM: f32 = 0.2;

/// Resizes the selected images and text.
///
/// Boxes only, deliberately. A papercraft piece's size is the size of the model
/// it folds into, so scaling one on its own would stop it meeting its
/// neighbours; changing the model's scale is what `App::scale_mesh` is for.
///
/// Each box is resized about **its own anchor** rather than about the
/// selection's shared center, and the anchor is on the box's top edge: at the
/// left, middle or right of it according to how the text is aligned, and at the
/// top-left for a picture, which has no alignment. So text flushed right grows
/// leftwards, off its right edge, and the edge the reader's eye is on is the one
/// that stays still.
///
/// Text and pictures then part ways. A picture is scaled, because making it
/// bigger is all "bigger" can mean for it. **Text is not**: the box gets wider
/// and the type stays the size it was, so the words rewrap into the new width
/// exactly as if it had been typed into the panel. Scaling text into a larger
/// face is what the size field is for, and conflating the two would make it
/// impossible to lay a paragraph out without also changing how it reads.
#[derive(Debug, Clone)]
pub struct ScaleTool {
    /// The screen position which we will measure the drag distance against.
    pub center_pos: cgmath::Point2<f32>,
    /// The beginning position of the tool
    pub start_pos: Option<cgmath::Point2<f32>>,
    /// The current position of the mouse
    pub curr_pos: Option<cgmath::Point2<f32>>,

    /// The images being resized, each with the placement it started with.
    ///
    /// Kept rather than recomputed because every frame of the drag re-derives
    /// the whole result from the factor: composing frame-to-frame deltas would
    /// drift, and would make a cancel dependent on inverting every step.
    pub image_boxes: Vec<(ImageBoxId, Matrix4<f32>)>,
    /// The text boxes being resized, each with the placement, alignment and
    /// width it started with. The width is `None` for a box that was sizing
    /// itself, which is the state an undo has to be able to return it to.
    pub text_boxes: Vec<(TextBoxId, TextStart)>,
    /// The factor currently applied, for the eventual command.
    pub factor: f32,
    /// Whether or not the tool's internal state has changed
    pub is_dirty: bool,
}

/// What a text box looked like when the scale began.
#[derive(Debug, Clone, Copy)]
pub struct TextStart {
    pub transform: Matrix4<f32>,
    /// The width it wraps at, or `None` if it sizes itself.
    pub wrap_width_cm: Option<f32>,
    /// The width it *measured*, which is what an auto-sized box is scaled from
    /// - a box with no width of its own still has one on the page.
    pub width_cm: f32,
    pub align: TextAlign,
}

impl CuttingViewport {
    pub fn create_tool_scale(
        &self,
        state: &pp_core::State,
        bounds: &ViewportBounds,
    ) -> Result<ScaleTool, ToolCreationError> {
        let image_ids = state.get_selected_image_boxes();
        let text_ids = state.get_selected_text_boxes();
        if image_ids.is_empty() && text_ids.is_empty() {
            return Err(ToolCreationError::NoSelection);
        };

        // The shared center is still what the drag is *measured* against, so
        // the gesture feels the same and the guide line has somewhere to start.
        // Only the point each box is resized about has moved to its own anchor.
        let (_, center_pos_screen) = self
            .get_center(state, bounds, &[], &image_ids, &text_ids)
            .map_err(|()| ToolCreationError::NoSelection)?;

        let image_boxes = image_ids
            .into_iter()
            .filter_map(|id| Some((id, state.image_boxes.get(&id)?.transform)))
            .collect();
        let text_boxes = text_ids
            .into_iter()
            .filter_map(|id| {
                let text_box = state.text_boxes.get(&id)?;
                Some((
                    id,
                    TextStart {
                        transform: text_box.transform,
                        wrap_width_cm: text_box.style.wrap_width_cm,
                        width_cm: text_box.bounds.width,
                        align: text_box.style.align,
                    },
                ))
            })
            .collect();

        Ok(ScaleTool {
            center_pos: center_pos_screen,
            start_pos: None,
            curr_pos: None,
            image_boxes,
            text_boxes,
            factor: 1.0,
            is_dirty: true,
        })
    }
}

impl ScaleTool {
    pub fn update(&mut self, state: &mut pp_core::State, pos: Option<cgmath::Point2<f32>>) {
        self.curr_pos = pos;
        self.is_dirty = true;
        // Ensure that curr_pos has a value
        let Some(pos) = self.curr_pos else {
            return;
        };

        // Ensure that start pos has also been set
        let Some(start_pos) = self.start_pos else {
            self.start_pos = Some(pos);
            return;
        };

        // The factor is how much further from the pivot the cursor is than
        // where the drag started, so grabbing near the center doesn't make the
        // very first pixel of movement a huge jump.
        let from = start_pos.distance(self.center_pos);
        let to = pos.distance(self.center_pos);
        let factor = if from > f32::EPSILON { (to / from).max(MIN_FACTOR) } else { 1.0 };
        self.apply(state, factor);
    }

    pub fn cancel(&mut self, state: &mut pp_core::State) {
        self.apply(state, 1.0);
    }

    /// Puts every box at `factor` times the size it started at.
    ///
    /// Always computed from the starting state rather than from the last frame,
    /// so dragging back to where the gesture began restores exactly what was
    /// there - including an auto-sized text box's absent width.
    fn apply(&mut self, state: &mut pp_core::State, factor: f32) {
        self.image_boxes.iter().for_each(|(id, start)| {
            if let Some(image_box) = state.image_boxes.get_mut(id) {
                image_box.transform = scaled_image(*start, factor);
                image_box.is_dirty = true;
            }
        });
        self.text_boxes.iter().for_each(|(id, start)| {
            if let Some(text_box) = state.text_boxes.get_mut(id) {
                let size = scaled_text(start, factor);
                text_box.transform = size.transform;
                text_box.style.wrap_width_cm = size.wrap_width_cm;
                text_box.needs_layout = true;
                text_box.is_dirty = true;
            }
        });
        self.factor = factor;
    }

    /// The distance from the pivot to the cursor, in screen pixels, which the
    /// overlay draws its guide line along.
    pub fn radius(&self) -> f32 {
        self.curr_pos.map(|pos| (pos - self.center_pos).magnitude()).unwrap_or(0.0)
    }
}

/// A picture's placement, scaled about its own top-left corner.
///
/// Right-multiplied, which *is* the anchoring: a box's local origin is its
/// top-left corner (see [`pp_core::print::anchored`]), so scaling in the box's
/// own space leaves that corner exactly where it was, and does the right thing
/// under rotation for free.
fn scaled_image(start: Matrix4<f32>, factor: f32) -> Matrix4<f32> {
    start * Matrix4::from_scale(factor)
}

/// A text box's width and placement, scaled about its alignment's anchor.
///
/// The width is scaled; the placement only shifts by enough to hold the anchor
/// still. Nothing here touches the type size - that is the whole point.
fn scaled_text(start: &TextStart, factor: f32) -> TextSize {
    let before = start.wrap_width_cm.unwrap_or(start.width_cm);
    let after = (before * factor).max(MIN_WIDTH_CM);

    // Where on the top edge the box is pinned, in its own local space. `x` runs
    // right from the top-left corner at the origin, so the shift below is what
    // keeps that point still as the width changes.
    let anchor = |width: f32| match start.align {
        TextAlign::Left => 0.0,
        TextAlign::Center => width / 2.0,
        TextAlign::Right => width,
    };
    let shift = anchor(before) - anchor(after);
    TextSize {
        transform: start.transform
            * Matrix4::from_translation(cgmath::Vector3::new(shift, 0.0, 0.0)),
        wrap_width_cm: Some(after),
    }
}

impl From<ScaleTool> for ScaleBoxesCommand {
    fn from(val: ScaleTool) -> Self {
        Self {
            image_boxes: val
                .image_boxes
                .iter()
                .map(|(id, start)| ScaledImage {
                    id: *id,
                    before: *start,
                    after: scaled_image(*start, val.factor),
                })
                .collect(),
            text_boxes: val
                .text_boxes
                .iter()
                .map(|(id, start)| ScaledText {
                    id: *id,
                    before: TextSize {
                        transform: start.transform,
                        wrap_width_cm: start.wrap_width_cm,
                    },
                    after: scaled_text(start, val.factor),
                })
                .collect(),
        }
    }
}

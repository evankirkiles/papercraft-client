use cgmath::{EuclideanSpace, InnerSpace, Matrix4, MetricSpace, SquareMatrix, Transform};
use pp_core::{transform_pieces::TransformPiecesCommand, ImageBoxId, TextBoxId};

use crate::viewport::{cutting::CuttingViewport, ViewportBounds};

use super::ToolCreationError;

/// How close to the pivot the cursor may get before the scale factor stops
/// shrinking. Without a floor, dragging onto the center collapses the selection
/// to nothing - and past it, mirrors it - neither of which is recoverable by
/// dragging back out.
const MIN_FACTOR: f32 = 0.01;

/// Uniformly scales the selected layout images around their shared center.
///
/// Images only, deliberately. A papercraft piece's size is the size of the
/// model it folds into, so scaling one on its own would stop it meeting its
/// neighbours; changing the model's scale is what `App::scale_mesh` is for.
#[derive(Debug, Clone)]
pub struct ScaleTool {
    /// The world position which the images will be scaled around.
    pub center_pos_world: cgmath::Point3<f32>,
    /// The screen position which we will measure the drag distance against.
    pub center_pos: cgmath::Point2<f32>,
    /// The beginning position of the tool
    pub start_pos: Option<cgmath::Point2<f32>>,
    /// The current position of the mouse
    pub curr_pos: Option<cgmath::Point2<f32>>,

    /// Which layout images are being affected by this scale
    pub image_boxes: Vec<ImageBoxId>,
    /// Which text boxes are being affected by this scaling
    pub text_boxes: Vec<TextBoxId>,
    /// The amount each image is scaled by
    pub transform: cgmath::Matrix4<f32>,
    /// Whether or not the tool's internal state has changed
    pub is_dirty: bool,
}

impl CuttingViewport {
    pub fn create_tool_scale(
        &self,
        state: &pp_core::State,
        bounds: &ViewportBounds,
    ) -> Result<ScaleTool, ToolCreationError> {
        let image_boxes = state.get_selected_image_boxes();
        let text_boxes = state.get_selected_text_boxes();
        if image_boxes.is_empty() && text_boxes.is_empty() {
            return Err(ToolCreationError::NoSelection);
        };

        let (center_pos_world, center_pos_screen) = self
            .get_center(state, bounds, &[], &image_boxes, &text_boxes)
            .map_err(|()| ToolCreationError::NoSelection)?;

        Ok(ScaleTool {
            center_pos_world,
            center_pos: center_pos_screen,
            start_pos: None,
            curr_pos: None,
            image_boxes,
            text_boxes,
            transform: cgmath::Matrix4::identity(),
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

        let scale = Matrix4::from_translation(self.center_pos_world.to_vec())
            * Matrix4::from_scale(factor)
            * Matrix4::from_translation(-self.center_pos_world.to_vec());
        self.apply(state, scale);
    }

    pub fn cancel(&mut self, state: &mut pp_core::State) {
        self.apply(state, Matrix4::identity());
    }

    fn apply(&mut self, state: &mut pp_core::State, transform: cgmath::Matrix4<f32>) {
        let diff = transform * self.transform.inverse_transform().unwrap();
        self.image_boxes.iter().for_each(|id| {
            if let Some(image_box) = state.image_boxes.get_mut(id) {
                image_box.transform_by(diff);
            }
        });
        self.text_boxes.iter().for_each(|id| {
            if let Some(text_box) = state.text_boxes.get_mut(id) {
                text_box.transform_by(diff);
            }
        });
        self.transform = transform;
    }

    /// The distance from the pivot to the cursor, in screen pixels, which the
    /// overlay draws its guide line along.
    pub fn radius(&self) -> f32 {
        self.curr_pos.map(|pos| (pos - self.center_pos).magnitude()).unwrap_or(0.0)
    }
}

impl From<ScaleTool> for TransformPiecesCommand {
    fn from(val: ScaleTool) -> Self {
        Self {
            pieces: Vec::new(),
            image_boxes: val.image_boxes,
            text_boxes: val.text_boxes,
            delta: val.transform,
        }
    }
}

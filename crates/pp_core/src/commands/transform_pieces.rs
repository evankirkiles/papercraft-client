use cgmath::Transform;
use serde::{Deserialize, Serialize};

use crate::{id, ImageBoxId, MeshId, TextBoxId};

use super::{Command, CommandError};

/// A rigid move applied to everything the user had selected on the pages:
/// unfolded pieces, layout images, or a mix of the two.
///
/// One command rather than one per kind, so a gesture over a mixed selection
/// stays a single undo step.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransformPiecesCommand {
    pub pieces: Vec<(MeshId, id::FaceId)>,
    /// Layout images moved by the same gesture. Defaulted so commands recorded
    /// before images existed still deserialize.
    #[serde(default)]
    pub image_boxes: Vec<ImageBoxId>,
    /// Text moved by the same gesture. Defaulted for the same reason.
    #[serde(default)]
    pub text_boxes: Vec<TextBoxId>,
    pub delta: cgmath::Matrix4<f32>,
}

impl TransformPiecesCommand {
    fn apply(&self, state: &mut crate::State, delta: cgmath::Matrix4<f32>) {
        self.pieces.iter().for_each(|(m_id, f_id)| {
            state.meshes.get_mut(*m_id).unwrap().transform_piece(f_id, delta);
        });
        self.image_boxes.iter().for_each(|id| {
            if let Some(image_box) = state.image_boxes.get_mut(id) {
                image_box.transform_by(delta);
            }
        });
        self.text_boxes.iter().for_each(|id| {
            if let Some(text_box) = state.text_boxes.get_mut(id) {
                text_box.transform_by(delta);
            }
        });
    }
}

impl Command for TransformPiecesCommand {
    fn execute(&self, state: &mut crate::State) -> Result<(), CommandError> {
        self.apply(state, self.delta);
        Ok(())
    }

    fn rollback(&self, state: &mut crate::State) -> Result<(), CommandError> {
        self.apply(state, self.delta.inverse_transform().unwrap());
        Ok(())
    }
}

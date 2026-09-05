use cgmath::Matrix4;
use serde::{Deserialize, Serialize};

use crate::{ImageBoxId, TextBoxId};

use super::{Command, CommandError};

/// Resizing the images and text the user had selected on the pages.
///
/// A command of its own rather than a
/// [`TransformPieces`](super::transform_pieces::TransformPiecesCommand) with a
/// scale in it, because resizing text is not a transform at all. Scaling a text
/// box makes the *box* bigger and leaves the type the size it was: the words
/// rewrap to the new width, exactly as they would if the width were typed into
/// the panel. There is no matrix that says that.
///
/// Snapshots rather than a factor, for the same reason an
/// [`EditTextBox`](super::edit_text_box::EditTextBoxCommand) is: each box is
/// resized about its own anchor, so there is no single delta to invert, and a
/// box whose width was `None` cannot get back to `None` from a ratio.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScaleBoxesCommand {
    pub image_boxes: Vec<ScaledImage>,
    pub text_boxes: Vec<ScaledText>,
}

/// An image box's placement before and after. A picture has no reflowing to do,
/// so it is resized the ordinary way, by scaling its placement.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScaledImage {
    pub id: ImageBoxId,
    pub before: Matrix4<f32>,
    pub after: Matrix4<f32>,
}

/// A text box's width and placement before and after.
///
/// Both, because the two move together: the width says how wide the box is and
/// the placement is what keeps the anchor - the corner the box grows from -
/// where the user left it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScaledText {
    pub id: TextBoxId,
    pub before: TextSize,
    pub after: TextSize,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct TextSize {
    pub transform: Matrix4<f32>,
    /// `None` for a box that sizes itself, which is the state a scale takes a
    /// box *out* of and an undo has to be able to put it back into.
    pub wrap_width_cm: Option<f32>,
}

impl ScaleBoxesCommand {
    /// Whether this command actually changes anything, which a scale that was
    /// started and released without moving does not.
    pub fn is_noop(&self) -> bool {
        self.image_boxes.iter().all(|image| image.before == image.after)
            && self.text_boxes.iter().all(|text| {
                text.before.transform == text.after.transform
                    && text.before.wrap_width_cm == text.after.wrap_width_cm
            })
    }

    fn apply(&self, state: &mut crate::State, forwards: bool) {
        self.image_boxes.iter().for_each(|image| {
            let Some(image_box) = state.image_boxes.get_mut(&image.id) else { return };
            image_box.transform = if forwards { image.after } else { image.before };
            image_box.is_dirty = true;
        });
        self.text_boxes.iter().for_each(|text| {
            let Some(text_box) = state.text_boxes.get_mut(&text.id) else { return };
            let size = if forwards { text.after } else { text.before };
            text_box.transform = size.transform;
            text_box.style.wrap_width_cm = size.wrap_width_cm;
            // The width is what the words wrap at, so changing it is a reshape.
            text_box.needs_layout = true;
            text_box.is_dirty = true;
        });
    }
}

impl Command for ScaleBoxesCommand {
    fn execute(&self, state: &mut crate::State) -> Result<(), CommandError> {
        self.apply(state, true);
        Ok(())
    }

    fn rollback(&self, state: &mut crate::State) -> Result<(), CommandError> {
        self.apply(state, false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{add_text_box::AddTextBoxCommand, measures::Dimensions, print::TextStyle, State};

    fn scaled_text(id: TextBoxId, before: Option<f32>, after: Option<f32>) -> ScaleBoxesCommand {
        ScaleBoxesCommand {
            image_boxes: Vec::new(),
            text_boxes: vec![ScaledText {
                id,
                before: TextSize {
                    transform: Matrix4::from_translation(cgmath::Vector3::new(0.0, 0.0, 0.0)),
                    wrap_width_cm: before,
                },
                after: TextSize {
                    transform: Matrix4::from_translation(cgmath::Vector3::new(1.0, 0.0, 0.0)),
                    wrap_width_cm: after,
                },
            }],
        }
    }

    /// The whole point of the command: a scaled text box gets a new width and
    /// keeps its type size, so the words rewrap instead of growing.
    #[test]
    fn scaling_text_changes_its_width_and_not_its_type() {
        let mut state = State::default();
        let id = TextBoxId(1);
        AddTextBoxCommand::new(id, [0.0, 0.0]).execute(&mut state).expect("add");
        let size_pt = state.text_boxes[&id].style.size_pt;

        let command = scaled_text(id, None, Some(4.0));
        command.execute(&mut state).expect("scale");

        let text_box = &state.text_boxes[&id];
        assert_eq!(text_box.style.wrap_width_cm, Some(4.0));
        assert_eq!(text_box.style.size_pt, size_pt, "the type must not change size");
        assert!(text_box.needs_layout, "a new width has to rewrap the words");
    }

    /// An auto-sized box that was scaled has to be able to go back to sizing
    /// itself, which a ratio could never express.
    #[test]
    fn undoing_a_scale_restores_an_auto_sized_box() {
        let mut state = State::default();
        let id = TextBoxId(1);
        AddTextBoxCommand::new(id, [0.0, 0.0]).execute(&mut state).expect("add");

        let command = scaled_text(id, None, Some(4.0));
        command.execute(&mut state).expect("scale");
        command.rollback(&mut state).expect("undo");

        assert_eq!(state.text_boxes[&id].style.wrap_width_cm, None);
    }

    #[test]
    fn scaling_an_image_replaces_its_placement_and_undo_puts_it_back() {
        let mut state = State::default();
        let id = crate::ImageBoxId(1);
        // Built directly rather than through `AddImageBox`, which decodes real
        // pixels; this command only ever touches the placement.
        state.image_boxes.insert(
            id,
            crate::print::ImageBox::new(
                crate::ImageAssetId(1),
                Dimensions { width: 2.0, height: 2.0 },
                [0.0, 0.0],
            ),
        );
        let before = state.image_boxes[&id].transform;
        let after = before * Matrix4::from_scale(2.0);

        let command = ScaleBoxesCommand {
            image_boxes: vec![ScaledImage { id, before, after }],
            text_boxes: Vec::new(),
        };
        command.execute(&mut state).expect("scale");
        assert_eq!(state.image_boxes[&id].transform, after);
        command.rollback(&mut state).expect("undo");
        assert_eq!(state.image_boxes[&id].transform, before);
    }

    #[test]
    fn a_scale_that_moved_nothing_is_a_noop() {
        let id = TextBoxId(1);
        let same = TextSize { transform: Matrix4::from_scale(1.0), wrap_width_cm: Some(3.0) };
        let command = ScaleBoxesCommand {
            image_boxes: Vec::new(),
            text_boxes: vec![ScaledText { id, before: same, after: same }],
        };
        assert!(command.is_noop());
        assert!(!scaled_text(id, None, Some(4.0)).is_noop());
    }

    /// A style knob the scale doesn't own must survive it.
    #[test]
    fn scaling_leaves_the_rest_of_the_style_alone() {
        let mut state = State::default();
        let id = TextBoxId(1);
        let style = TextStyle { size_pt: 32.0, line_spacing_cm: 0.4, ..TextStyle::default() };
        AddTextBoxCommand::styled(id, [0.0, 0.0], style.clone()).execute(&mut state).expect("add");

        scaled_text(id, None, Some(4.0)).execute(&mut state).expect("scale");
        let after = &state.text_boxes[&id].style;
        assert_eq!(after.size_pt, style.size_pt);
        assert_eq!(after.line_spacing_cm, style.line_spacing_cm);
    }
}

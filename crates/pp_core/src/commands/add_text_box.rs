use cgmath::Matrix4;
use serde::{Deserialize, Serialize};

use crate::{
    measures::Rect,
    print::{TextBox, TextStyle},
    TextBoxId,
};

use super::{Command, CommandError};

/// Places a new text box on the pages.
///
/// Unlike [`AddImageBoxCommand`](super::add_image_box::AddImageBoxCommand) this
/// carries no pixels: a box is born empty, and the raster only arrives once the
/// user has typed something and the client has rendered it, as an
/// [`EditTextBoxCommand`](super::edit_text_box::EditTextBoxCommand). So there is
/// nothing here a peer couldn't reconstruct from the fields themselves.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AddTextBoxCommand {
    pub id: TextBoxId,
    pub bounds: Rect<f32>,
    pub transform: Matrix4<f32>,
    pub style: TextStyle,
    pub content: String,
}

impl AddTextBoxCommand {
    /// The command for placing an empty, default-styled box whose top-left
    /// corner is `anchor` - the auto-sized box a click leaves behind.
    pub fn new(id: TextBoxId, anchor: [f32; 2]) -> Self {
        Self::styled(id, anchor, TextStyle::default())
    }

    /// The same, in a given style - which is how a box drawn to a width arrives,
    /// carrying its [`TextStyle::wrap_width_cm`].
    pub fn styled(id: TextBoxId, anchor: [f32; 2], style: TextStyle) -> Self {
        let text_box = TextBox::styled(anchor, style);
        Self {
            id,
            bounds: text_box.bounds,
            transform: text_box.transform,
            style: text_box.style,
            content: text_box.content,
        }
    }
}

impl Command for AddTextBoxCommand {
    fn execute(&self, state: &mut crate::State) -> Result<(), CommandError> {
        state.text_boxes.insert(
            self.id,
            TextBox {
                bounds: self.bounds,
                content: self.content.clone(),
                style: self.style.clone(),
                needs_layout: true,
                transform: self.transform,
                is_dirty: true,
            },
        );
        Ok(())
    }

    fn rollback(&self, state: &mut crate::State) -> Result<(), CommandError> {
        state.text_boxes.remove(&self.id);
        state.selection.text_boxes.remove(&self.id);
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::State;

    pub(crate) fn add_at(id: u64, center: [f32; 2]) -> AddTextBoxCommand {
        AddTextBoxCommand::new(TextBoxId(id), center)
    }

    #[test]
    fn a_new_box_is_empty_and_placed_where_asked() {
        let mut state = State::default();
        let command = add_at(1, [3.0, -4.0]);
        command.execute(&mut state).expect("execute");

        let text_box = &state.text_boxes[&command.id];
        assert_eq!(text_box.content, "");
        assert!(!text_box.is_drawable(), "an empty box has nothing to draw");
        // A box with nothing in it has no size, so its anchor is also its
        // center; the two part company as soon as something is typed.
        let center = text_box.center();
        assert!((center.x - 3.0).abs() < 1e-5 && (center.y + 4.0).abs() < 1e-5);

        command.rollback(&mut state).expect("rollback");
        assert!(state.text_boxes.is_empty());
    }

    /// Undo has to drop the box from the selection too, or a later transform
    /// command would still list an id that no longer resolves.
    #[test]
    fn undoing_a_placement_deselects_it() {
        use crate::select::SelectionActionType;
        let mut state = State::default();
        let command = add_at(1, [0.0, 0.0]);
        command.execute(&mut state).expect("execute");
        state.select_text_box(&command.id, SelectionActionType::Select);

        command.rollback(&mut state).expect("rollback");
        assert!(state.selection.text_boxes.is_empty());
        assert!(state.get_selected_text_boxes().is_empty());
    }
}

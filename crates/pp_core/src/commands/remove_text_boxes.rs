use serde::{Deserialize, Serialize};

use crate::{print::TextBox, State, TextBoxId};

use super::{Command, CommandError};

/// Deletes the selected text boxes.
///
/// Each box rides along whole so undo can put it back exactly as it was; the
/// rasters it referred to are left in the document, the same way
/// [`RemoveImageBoxesCommand`](super::remove_image_boxes::RemoveImageBoxesCommand)
/// leaves an image's pixels behind.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoveTextBoxesCommand {
    pub text_boxes: Vec<(TextBoxId, TextBox)>,
}

impl RemoveTextBoxesCommand {
    /// The command deleting whatever text is currently selected.
    pub fn from_select(state: &State) -> Self {
        Self {
            text_boxes: state
                .get_selected_text_boxes()
                .into_iter()
                .filter_map(|id| state.text_boxes.get(&id).map(|b| (id, b.clone())))
                .collect(),
        }
    }
}

impl Command for RemoveTextBoxesCommand {
    fn execute(&self, state: &mut State) -> Result<(), CommandError> {
        self.text_boxes.iter().for_each(|(id, _)| {
            state.text_boxes.remove(id);
            state.selection.text_boxes.remove(id);
        });
        Ok(())
    }

    fn rollback(&self, state: &mut State) -> Result<(), CommandError> {
        self.text_boxes.iter().for_each(|(id, text_box)| {
            state.text_boxes.insert(*id, TextBox { is_dirty: true, ..text_box.clone() });
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::add_text_box::tests::add_at, select::SelectionActionType, Command, State,
    };

    #[test]
    fn deleting_selected_text_is_undoable() {
        let mut state = State::default();
        let added = add_at(1, [2.0, -2.0]);
        added.execute(&mut state).expect("add");
        state.select_text_box(&added.id, SelectionActionType::Select);
        let placed = state.text_boxes[&added.id].transform;

        let command = RemoveTextBoxesCommand::from_select(&state);
        assert_eq!(command.text_boxes.len(), 1);

        command.execute(&mut state).expect("execute");
        assert!(state.text_boxes.is_empty());
        assert!(state.selection.text_boxes.is_empty(), "a deleted box can't stay selected");

        command.rollback(&mut state).expect("rollback");
        assert_eq!(state.text_boxes.len(), 1);
        assert_eq!(state.text_boxes[&added.id].transform, placed);
    }

    /// Nothing selected means nothing to do - the caller checks this to decide
    /// whether the keybind should fall through.
    #[test]
    fn an_empty_selection_deletes_nothing() {
        let mut state = State::default();
        add_at(1, [0.0, 0.0]).execute(&mut state).expect("add");
        assert!(RemoveTextBoxesCommand::from_select(&state).text_boxes.is_empty());
    }
}

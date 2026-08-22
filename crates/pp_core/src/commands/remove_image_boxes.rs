use serde::{Deserialize, Serialize};

use crate::{print::ImageBox, ImageBoxId, State};

use super::{Command, CommandError};

/// Deletes layout images from the pages.
///
/// Carries the whole box rather than just its id, since undo has to put back
/// exactly the placement that was there. The images themselves are untouched -
/// see [`super::add_image_box::AddImageBoxCommand::rollback`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoveImageBoxesCommand {
    pub image_boxes: Vec<(ImageBoxId, ImageBox)>,
}

impl RemoveImageBoxesCommand {
    /// The command deleting whichever images are currently selected.
    pub fn from_select(state: &State) -> Self {
        Self {
            image_boxes: state
                .get_selected_image_boxes()
                .into_iter()
                .filter_map(|id| state.image_boxes.get(&id).map(|b| (id, b.clone())))
                .collect(),
        }
    }
}

impl Command for RemoveImageBoxesCommand {
    fn execute(&self, state: &mut State) -> Result<(), CommandError> {
        self.image_boxes.iter().for_each(|(id, _)| {
            state.image_boxes.remove(id);
            state.selection.image_boxes.remove(id);
        });
        state.selection.is_dirty = true;
        Ok(())
    }

    fn rollback(&self, state: &mut State) -> Result<(), CommandError> {
        self.image_boxes.iter().for_each(|(id, image_box)| {
            state.image_boxes.insert(*id, ImageBox { is_dirty: true, ..image_box.clone() });
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{add_image_box::tests::*, select::SelectionActionType, Command};

    /// Deleting and undoing has to give back the same placement, not a
    /// default-placed box.
    #[test]
    fn undoing_a_delete_restores_the_placement() {
        let mut state = State::default();
        let added = drop_at(&png(4, 4), 7, [2.0, -3.0]);
        added.execute(&mut state).expect("add");
        state.select_image_box(&added.id, SelectionActionType::Select);
        let placed = state.image_boxes[&added.id].transform;

        let command = RemoveImageBoxesCommand::from_select(&state);
        assert_eq!(command.image_boxes.len(), 1);

        command.execute(&mut state).expect("delete");
        assert!(state.image_boxes.is_empty());
        assert!(state.selection.image_boxes.is_empty(), "a deleted image can't stay selected");
        // The pixels stay put, so undo has nothing to re-decode
        assert!(state.image_for_asset(added.asset).is_some());

        command.rollback(&mut state).expect("undo");
        assert_eq!(state.image_boxes[&added.id].transform, placed);
    }
}

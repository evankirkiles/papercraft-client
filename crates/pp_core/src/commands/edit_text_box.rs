use serde::{Deserialize, Serialize};

use cgmath::Matrix4;

use crate::{
    measures::Rect,
    print::{TextAlign, TextBox, TextStyle},
    TextBoxId,
};

use super::{Command, CommandError};

/// Everything about a text box that an edit can change: what it says, how it
/// looks, and the footprint those two imply.
///
/// Bundled into one snapshot because they move together - restyling text
/// reshapes it, which resizes the box - so splitting them would only let undo
/// put back an inconsistent pair.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TextContents {
    pub content: String,
    pub style: TextStyle,
    /// The footprint the words and style measured to when this snapshot was
    /// taken. Reshaping on the receiving side overwrites it; it is carried so
    /// that a peer or an undo has something sane to fit pages against before
    /// the next frame gets round to measuring.
    pub bounds: Rect<f32>,
}

impl TextContents {
    /// The current contents of `text_box`.
    pub fn of(text_box: &TextBox) -> Self {
        Self {
            content: text_box.content.clone(),
            style: text_box.style.clone(),
            bounds: text_box.bounds,
        }
    }
}

/// Rewrites a text box's content and / or style.
///
/// Like [`SetPrintLayoutCommand`](super::set_print_layout::SetPrintLayoutCommand)
/// this is a pair of snapshots rather than a delta, since neither direction is
/// analytically invertible.
///
/// Nothing but the words and the style crosses the wire. A peer replaying this
/// shapes the glyphs itself out of the same bundled faces, which is the payoff
/// of rendering natively: an edit costs a few dozen bytes where it used to
/// carry a base64 PNG of the rendered text.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EditTextBoxCommand {
    pub id: TextBoxId,
    pub before: TextContents,
    pub after: TextContents,
}

impl EditTextBoxCommand {
    /// The command taking `text_box` to `after`.
    pub fn new(id: TextBoxId, text_box: &TextBox, after: TextContents) -> Self {
        Self { id, before: TextContents::of(text_box), after }
    }

    /// The command restyling `text_box`.
    ///
    /// `bounds` is carried over unchanged and is briefly wrong - the old
    /// footprint for the new style - until the next frame reshapes the box and
    /// writes the real one back. That is one frame of a slightly wrong
    /// selection rectangle, against a whole second command to keep in step.
    pub fn restyle(id: TextBoxId, text_box: &TextBox, style: TextStyle) -> Self {
        let before = TextContents::of(text_box);
        Self { id, after: TextContents { style, ..before.clone() }, before }
    }

    /// Whether this command actually changes anything.
    pub fn is_noop(&self) -> bool {
        self.before.content == self.after.content && self.before.style == self.after.style
    }

    /// How far to slide the box along its own top edge so that changing the
    /// alignment doesn't also move the text.
    ///
    /// A box's local origin sits on the edge its alignment flushes to (see
    /// [`TextAlign::anchor_fraction`]), so re-aligning moves the origin from one
    /// point of the box to another. Left alone, the glyphs would jump by that
    /// distance the moment the next layout ran - switching a 4cm box to
    /// centered would slide it 2cm left. Shifting `transform` by the same
    /// amount in the opposite direction is what keeps it where the user left
    /// it, and re-aligning stays purely a question of where later text goes.
    ///
    /// Measured against `before.bounds.width` in both directions rather than
    /// each snapshot's own, so that undo retraces exactly the step redo took.
    /// The two agree anyway - alignment does not change how wide a box
    /// measures - and pinning it to one of them is what makes that a guarantee
    /// rather than an observation.
    fn align_shift(&self, from: TextAlign, to: TextAlign) -> Matrix4<f32> {
        let dx = (to.anchor_fraction() - from.anchor_fraction()) * self.before.bounds.width;
        Matrix4::from_translation(cgmath::Vector3::new(dx, 0.0, 0.0))
    }

    fn apply(&self, state: &mut crate::State, from: &TextContents, to: &TextContents) {
        let Some(text_box) = state.text_boxes.get_mut(&self.id) else { return };
        if from.style.align != to.style.align {
            // Post-multiplied: the shift is in the box's own space, which is
            // where the anchor moved. See `print::text_box::anchored_for`.
            text_box.transform =
                text_box.transform * self.align_shift(from.style.align, to.style.align);
        }
        text_box.content = to.content.clone();
        text_box.style = to.style.clone();
        text_box.bounds = to.bounds;
        // The words or the face may both have changed, and `bounds` above came
        // from whoever recorded this command, not from shaping it here.
        text_box.needs_layout = true;
        text_box.is_dirty = true;
    }
}

impl Command for EditTextBoxCommand {
    fn execute(&self, state: &mut crate::State) -> Result<(), CommandError> {
        self.apply(state, &self.before, &self.after);
        Ok(())
    }

    fn rollback(&self, state: &mut crate::State) -> Result<(), CommandError> {
        self.apply(state, &self.after, &self.before);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{commands::add_text_box::tests::add_at, measures::Dimensions, State};

    /// The contents an edit would carry for `text` measuring `size`.
    fn typed(text: &str, size: Dimensions<f32>) -> TextContents {
        TextContents {
            content: text.to_string(),
            style: TextStyle::default(),
            bounds: Rect {
                x: -size.width / 2.0,
                y: -size.height / 2.0,
                width: size.width,
                height: size.height,
            },
        }
    }

    fn placed() -> (State, TextBoxId) {
        let mut state = State::default();
        let add = add_at(1, [0.0, 0.0]);
        add.execute(&mut state).expect("execute");
        (state, add.id)
    }

    #[test]
    fn typing_gives_the_box_words_and_a_footprint() {
        let (mut state, id) = placed();
        let after = typed("Bulbasaur", Dimensions { width: 4.0, height: 1.0 });
        let command = EditTextBoxCommand::new(id, &state.text_boxes[&id], after);

        command.execute(&mut state).expect("execute");
        let text_box = &state.text_boxes[&id];
        assert_eq!(text_box.content, "Bulbasaur");
        assert!(text_box.is_drawable());
        assert!((text_box.bounds.width - 4.0).abs() < 1e-5);

        command.rollback(&mut state).expect("rollback");
        let text_box = &state.text_boxes[&id];
        assert_eq!(text_box.content, "");
        assert!(!text_box.is_drawable(), "undo goes back to an empty box");
    }

    /// Applying an edit in either direction leaves the box needing a reshape:
    /// the `bounds` it carried were measured by whoever recorded it, which is
    /// not necessarily this build, in this font, at this version of the shaper.
    #[test]
    fn applying_an_edit_asks_for_a_reshape() {
        let (mut state, id) = placed();
        let command = EditTextBoxCommand::new(
            id,
            &state.text_boxes[&id],
            typed("hi", Dimensions { width: 1.0, height: 0.5 }),
        );

        command.execute(&mut state).expect("execute");
        assert!(state.text_boxes[&id].needs_layout);
        state.text_boxes.get_mut(&id).unwrap().needs_layout = false;

        command.rollback(&mut state).expect("rollback");
        assert!(state.text_boxes[&id].needs_layout, "an undo reshapes too");
    }

    #[test]
    fn a_restyle_keeps_the_text() {
        let (mut state, id) = placed();
        EditTextBoxCommand::new(
            id,
            &state.text_boxes[&id],
            typed("hi", Dimensions { width: 1.0, height: 0.5 }),
        )
        .execute(&mut state)
        .expect("type");

        let style = TextStyle { size_pt: 32.0, ..TextStyle::default() };
        let command = EditTextBoxCommand::restyle(id, &state.text_boxes[&id], style);
        assert!(!command.is_noop());
        command.execute(&mut state).expect("restyle");

        let text_box = &state.text_boxes[&id];
        assert_eq!(text_box.style.size_pt, 32.0);
        assert_eq!(text_box.content, "hi", "restyling doesn't touch the text");
        assert!(text_box.is_drawable(), "and the words stay on the page throughout");

        command.rollback(&mut state).expect("rollback");
        assert_eq!(state.text_boxes[&id].style.size_pt, crate::print::DEFAULT_SIZE_PT);
    }

    /// Re-aligning a box moves its local origin from one edge to another, so
    /// the placement has to move the other way or the text would jump. What
    /// the user sees is the same glyphs in the same place, flushed differently
    /// as they type on.
    #[test]
    fn re_aligning_a_box_does_not_move_its_text() {
        let (mut state, id) = placed();
        // A 4cm box, anchored at its left edge and placed at x = 10.
        let mut after = typed("Bulbasaur", Dimensions { width: 4.0, height: 1.0 });
        after.bounds =
            crate::print::anchored_for(Dimensions { width: 4.0, height: 1.0 }, TextAlign::Left);
        EditTextBoxCommand::new(id, &state.text_boxes[&id], after)
            .execute(&mut state)
            .expect("type");
        state.text_boxes.get_mut(&id).unwrap().transform =
            Matrix4::from_translation(cgmath::Vector3::new(10.0, 0.0, 0.0));

        let style = TextStyle { align: TextAlign::Center, ..TextStyle::default() };
        let command = EditTextBoxCommand::restyle(id, &state.text_boxes[&id], style);
        command.execute(&mut state).expect("re-align");

        // The anchor moved 2cm right, to where the box's center now sits, so
        // the same glyphs still span 10..14 once the box is re-measured.
        let text_box = &state.text_boxes[&id];
        let placed_x = text_box.transform.w.x;
        assert!((placed_x - 12.0).abs() < 1e-5, "got {placed_x}");

        command.rollback(&mut state).expect("undo");
        let placed_x = state.text_boxes[&id].transform.w.x;
        assert!((placed_x - 10.0).abs() < 1e-5, "undo retraces the shift exactly: {placed_x}");
    }

    /// An edit that leaves the alignment alone must not touch the placement at
    /// all - restyling the size or the colour is not a move.
    #[test]
    fn an_edit_that_keeps_the_alignment_leaves_the_placement_alone() {
        let (mut state, id) = placed();
        let placement = Matrix4::from_translation(cgmath::Vector3::new(7.0, -3.0, 0.0));
        state.text_boxes.get_mut(&id).unwrap().transform = placement;

        let style = TextStyle { size_pt: 32.0, ..TextStyle::default() };
        let command = EditTextBoxCommand::restyle(id, &state.text_boxes[&id], style);
        command.execute(&mut state).expect("restyle");
        assert_eq!(state.text_boxes[&id].transform, placement);

        command.rollback(&mut state).expect("undo");
        assert_eq!(state.text_boxes[&id].transform, placement);
    }

    /// An edit that changes neither the words nor the style is not worth an
    /// undo entry - the panel fires one of these every time a field is
    /// committed without being touched.
    #[test]
    fn an_edit_that_changes_nothing_is_a_noop() {
        let (state, id) = placed();
        let before = &state.text_boxes[&id];
        let command = EditTextBoxCommand::new(id, before, TextContents::of(before));
        assert!(command.is_noop());
    }
}

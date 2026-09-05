use cgmath::{MetricSpace, Point2};
use pp_core::{print::TextStyle, select::SelectionActionType};

use crate::{
    event::{self, EventHandler, MouseButton, PointerEvent},
    keyboard,
};

/// Below this much travel, in logical pixels, a gesture is a click rather than a
/// drag - the same threshold a box select uses to tell the two apart.
const CLICK_TRAVEL: f32 = 10.0;

impl EventHandler for pp_editor::tool::PlaceTextTool {
    fn handle_event(
        &mut self,
        ctx: &crate::EventContext,
        editor_state: &mut pp_editor::state::EditorState,
        event: &crate::UserEvent,
    ) -> Option<Result<event::EventHandleSuccess, event::EventHandleError>> {
        match event {
            // Drag out the rectangle the text will be laid into.
            event::UserEvent::Pointer(PointerEvent::Move(pos)) => {
                self.update(*pos * ctx.surface_dpi);
                return Some(Ok(event::EventHandleSuccess::stop_internal_propagation()));
            }
            event::UserEvent::MouseInput(event::MouseInputEvent::Up(button)) => match button {
                MouseButton::Left => {
                    let placed = self.place(ctx, editor_state);
                    // Placing is a one-shot: whether or not it worked, the tool
                    // has had its click and stands down rather than leaving the
                    // cursor armed with no sign of it.
                    editor_state.placing_text = false;
                    let done = event::EventHandleSuccess::set_tool(None);
                    return Some(Ok(if placed.is_ok() { done.mark_dirty() } else { done }));
                }
                // RMB: Cancel
                MouseButton::Right => {
                    editor_state.placing_text = false;
                    return Some(Ok(event::EventHandleSuccess::set_tool(None)));
                }
                _ => {}
            },
            // ESC: Cancel
            event::UserEvent::KeyboardInput(event::KeyboardInputEvent::Down(
                keyboard::Key::Named(keyboard::NamedKey::Escape),
            )) => {
                editor_state.placing_text = false;
                return Some(Ok(event::EventHandleSuccess::set_tool(None)));
            }
            _ => {}
        };
        Some(Ok(event::EventHandleSuccess::stop_internal_propagation()))
    }
}

pub trait PlaceText {
    /// The rectangle drawn so far, and whether it counts as a drag at all.
    fn drawn(&self, ctx: &event::EventContext) -> (Point2<f32>, f32, bool);

    /// Adds the box the gesture just described, and starts typing in it.
    ///
    /// A drag gives the box its width: the rectangle's top-left corner is where
    /// the text starts, and its width is what the lines wrap at, so what was
    /// drawn is what gets filled. The rectangle's *height* is deliberately
    /// ignored - the box always grows to fit its lines, so there is no way to
    /// type into one and have the text come out clipped.
    ///
    /// A click gives no width at all, which is the auto-sized case: the box is
    /// as wide as its longest line and breaks only where a newline is typed.
    fn place(
        &self,
        ctx: &event::EventContext,
        editor_state: &mut pp_editor::state::EditorState,
    ) -> Result<(), ()> {
        let (anchor, width_cm, dragged) = self.drawn(ctx);
        let style =
            TextStyle { wrap_width_cm: dragged.then_some(width_cm), ..TextStyle::default() };

        let (id, command) = crate::text::add_text_command([anchor.x, anchor.y], style);
        let mut state = ctx.state.borrow_mut();
        ctx.history.borrow_mut().execute(&mut state, command).map_err(|_| ())?;

        // Select it as well, so committing the edit leaves the box ready to
        // move or restyle, and mark it as being edited so the panel's field
        // takes focus and the canvas keybinds stand down.
        state.select_all(SelectionActionType::Deselect);
        state.select_text_box(&id, SelectionActionType::Select);
        editor_state.editing_text = Some(id);
        Ok(())
    }
}

impl PlaceText for pp_editor::tool::PlaceTextTool {
    fn drawn(&self, ctx: &event::EventContext) -> (Point2<f32>, f32, bool) {
        let (anchor, width_cm) = pp_editor::tool::PlaceTextTool::drawn(self);
        let dragged = self.start_pos.distance(self.end_pos) >= CLICK_TRAVEL * ctx.surface_dpi;
        (anchor, width_cm, dragged)
    }
}

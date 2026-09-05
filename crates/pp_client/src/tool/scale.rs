use crate::{
    event::{self, EventHandler, MouseButton, PointerEvent},
    keyboard,
};

impl EventHandler for pp_editor::tool::ScaleTool {
    fn handle_event(
        &mut self,
        ctx: &event::EventContext,
        _editor_state: &mut pp_editor::state::EditorState,
        event: &event::UserEvent,
    ) -> Option<Result<event::EventHandleSuccess, event::EventHandleError>> {
        let state = &mut ctx.state.borrow_mut();
        match event {
            // On mouse move, scale the images accordingly
            event::UserEvent::Pointer(e) => match e {
                PointerEvent::Exit => self.update(state, None),
                PointerEvent::Move(pos) => self.update(state, Some(*pos * ctx.surface_dpi)),
                _ => (),
            },
            event::UserEvent::MouseInput(event::MouseInputEvent::Up(button)) => match button {
                // LMB "accepts" the tool changes, removing the scale tool and
                // adding an entry onto the history stack for undoing the changes
                MouseButton::Left => {
                    // A scale that was started and released without moving
                    // changes nothing, and is not worth an undo entry.
                    let command: pp_core::scale_boxes::ScaleBoxesCommand = self.clone().into();
                    if !command.is_noop() {
                        ctx.history.borrow_mut().add(pp_core::CommandType::ScaleBoxes(command));
                    }
                    return Some(Ok(event::EventHandleSuccess::set_tool(None)));
                }
                // RMB cancels the tool
                MouseButton::Right => {
                    self.cancel(state);
                    return Some(Ok(event::EventHandleSuccess::set_tool(None)));
                }
                _ => (),
            },
            // ESC also cancels the tool
            event::UserEvent::KeyboardInput(event::KeyboardInputEvent::Down(
                keyboard::Key::Named(keyboard::NamedKey::Escape),
            )) => {
                self.cancel(state);
                return Some(Ok(event::EventHandleSuccess::set_tool(None)));
            }
            _ => (),
        };
        Some(Ok(event::EventHandleSuccess::stop_propagation()))
    }
}

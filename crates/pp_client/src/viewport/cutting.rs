use pp_core::{remove_image_boxes::RemoveImageBoxesCommand, CommandType};
use pp_editor::tool::Tool;
use pp_editor::viewport::{cutting::CuttingViewport, ViewportBounds};

use crate::{
    event::{self, EventHandleError, EventHandleSuccess, UserEvent},
    keyboard,
};

use super::ViewportEventHandler;

impl ViewportEventHandler for CuttingViewport {
    fn handle_event(
        &mut self,
        ctx: &crate::EventContext,
        _editor_state: &mut pp_editor::state::EditorState,
        ev: &crate::UserEvent,
        bounds: &ViewportBounds,
    ) -> Option<Result<crate::event::EventHandleSuccess, crate::event::EventHandleError>> {
        match ev {
            UserEvent::KeyboardInput(event::KeyboardInputEvent::Down(
                keyboard::Key::Character(char),
            )) => match char.as_str() {
                // G: Translate
                "KeyG" => {
                    return Some(
                        self.create_tool_translate(&ctx.state.borrow(), bounds)
                            .map(|tool| EventHandleSuccess::set_tool(Some(Tool::Translate(tool))))
                            .map_err(|_| EventHandleError::default()),
                    );
                }
                // R: Rotate
                "KeyR" => {
                    return Some(
                        self.create_tool_rotate(&ctx.state.borrow(), bounds)
                            .map(|tool| EventHandleSuccess::set_tool(Some(Tool::Rotate(tool))))
                            .map_err(|_| EventHandleError::default()),
                    );
                }
                // S: Scale the selected images.
                //
                // Falls through to the editor's own `S` (mark edge as cut, or
                // CMD+S to save) whenever no image is selected, since a piece
                // has no size of its own to change - it is as big as the model
                // it folds into.
                "KeyS" => {
                    if ctx.modifiers.super_pressed() {
                        return None;
                    }
                    let tool = self.create_tool_scale(&ctx.state.borrow(), bounds).ok()?;
                    return Some(Ok(EventHandleSuccess::set_tool(Some(Tool::Scale(tool)))));
                }
                // X: Delete the selected images. Nothing else on the pages can
                // be deleted - a piece is geometry, and is removed by clearing
                // its cuts - so this falls through when none is selected.
                "KeyX" => {
                    let command = RemoveImageBoxesCommand::from_select(&ctx.state.borrow());
                    if command.image_boxes.is_empty() {
                        return None;
                    }
                    let mut state = ctx.state.borrow_mut();
                    return Some(
                        ctx.history
                            .borrow_mut()
                            .execute(&mut state, CommandType::RemoveImageBoxes(command))
                            .map(|()| EventHandleSuccess::stop_propagation())
                            .map_err(|_| EventHandleError::default()),
                    );
                }
                _ => {}
            },
            UserEvent::MouseWheel { delta } => {
                if ctx.modifiers.super_pressed() {
                    let fit_radius = ctx.state.borrow().world_bounds().bounding_radius();
                    self.camera.zoom(delta.y * 0.5, fit_radius);
                } else {
                    self.camera.pan(delta);
                };
            }
            _ => {}
        };
        None
    }
}

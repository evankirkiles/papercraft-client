use pp_core::select::SelectionActionType;
use pp_core::{
    remove_image_boxes::RemoveImageBoxesCommand, remove_text_boxes::RemoveTextBoxesCommand,
    CommandType,
};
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
        editor_state: &mut pp_editor::state::EditorState,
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
                // T: Place a text box under the cursor and start typing in it.
                //
                // The box goes in empty, which is a real document state rather
                // than a placeholder - it just has nothing to draw yet. The
                // typing itself happens in an HTML overlay; see `crate::text`.
                "KeyT" => {
                    if ctx.modifiers.super_pressed() {
                        return None;
                    }
                    let pos = ctx.last_mouse_pos? * ctx.surface_dpi;
                    let center = self.world_pos(bounds, pos);
                    let (id, command) = crate::text::add_text_command(center);
                    let mut state = ctx.state.borrow_mut();
                    return Some(
                        ctx.history
                            .borrow_mut()
                            .execute(&mut state, command)
                            .map(|()| {
                                // Select it as well, so committing the edit
                                // leaves the box ready to move or restyle.
                                state.select_all(SelectionActionType::Deselect);
                                state.select_text_box(&id, SelectionActionType::Select);
                                editor_state.editing_text = Some(id);
                                EventHandleSuccess::stop_propagation().mark_dirty()
                            })
                            .map_err(|_| EventHandleError::default()),
                    );
                }
                // X: Delete the selected images. Nothing else on the pages can
                // be deleted - a piece is geometry, and is removed by clearing
                // its cuts - so this falls through when none is selected.
                "KeyX" => {
                    let images = RemoveImageBoxesCommand::from_select(&ctx.state.borrow());
                    let text = RemoveTextBoxesCommand::from_select(&ctx.state.borrow());
                    if images.image_boxes.is_empty() && text.text_boxes.is_empty() {
                        return None;
                    }
                    let mut state = ctx.state.borrow_mut();
                    let mut history = ctx.history.borrow_mut();
                    // Two commands rather than one, so a mixed selection is two
                    // undo steps. Deleting both kinds at once is rare enough
                    // not to be worth a third command type for.
                    let mut result = Ok(());
                    if !images.image_boxes.is_empty() {
                        result = history.execute(&mut state, CommandType::RemoveImageBoxes(images));
                    }
                    if result.is_ok() && !text.text_boxes.is_empty() {
                        result = history.execute(&mut state, CommandType::RemoveTextBoxes(text));
                    }
                    return Some(
                        result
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

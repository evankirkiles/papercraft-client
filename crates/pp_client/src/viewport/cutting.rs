use pp_core::{
    remove_image_boxes::RemoveImageBoxesCommand, remove_text_boxes::RemoveTextBoxesCommand,
    CommandType,
};
use pp_editor::tool::{PlaceTextTool, Tool};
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
                // T: Arm the text tool. The next click or drag on the pages
                // places a box - a drag says how wide the text should be, a
                // click asks for a box that sizes itself. See
                // `crate::tool::place_text`, which does the placing, and
                // `PlaceTextTool`, which is what the drag actually is.
                //
                // Arming rather than placing outright is the whole point: a box
                // dropped under the cursor the moment `T` is pressed can only
                // ever be auto-sized, because nothing has been drawn yet.
                "KeyT" => {
                    if ctx.modifiers.super_pressed() {
                        return None;
                    }
                    editor_state.placing_text = true;
                    return Some(Ok(EventHandleSuccess::stop_propagation()));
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
            // An armed text tool takes the press, so it can draw out the box
            // rather than starting a box select. This is in the *cutting*
            // viewport's handler, which runs before the editor's own, and that
            // is also what confines text to the pages: press in the folded 3D
            // view and this never runs, so the editor disarms instead.
            UserEvent::MouseInput(event::MouseInputEvent::Down(event::MouseButton::Left))
                if editor_state.placing_text =>
            {
                let pos = ctx.last_mouse_pos? * ctx.surface_dpi;
                // The camera's scale, captured now: the tool is dispatched
                // ahead of any viewport when the button comes back up, and has
                // no camera to ask by then.
                let start_world = self.world_pos(bounds, pos);
                let cm_per_px = cgmath::Vector2::new(
                    self.world_pos(bounds, pos + cgmath::Vector2::new(1.0, 0.0)).x - start_world.x,
                    self.world_pos(bounds, pos + cgmath::Vector2::new(0.0, 1.0)).y - start_world.y,
                );
                return Some(Ok(EventHandleSuccess::set_tool(Some(Tool::PlaceText(
                    PlaceTextTool {
                        start_pos: pos,
                        end_pos: pos,
                        start_world,
                        cm_per_px,
                        is_dirty: true,
                    },
                )))));
            }
            // ESC: Disarm. Once the button is down the tool itself handles
            // this; before that there is no tool for it to reach.
            UserEvent::KeyboardInput(event::KeyboardInputEvent::Down(keyboard::Key::Named(
                keyboard::NamedKey::Escape,
            ))) if editor_state.placing_text => {
                editor_state.placing_text = false;
                return Some(Ok(EventHandleSuccess::stop_propagation()));
            }
            UserEvent::MouseWheel { delta } => {
                // Whether this scroll zooms depends on the navigation mode:
                // always in mouse mode, only with Cmd in trackpad mode.
                let is_zoom = match ctx.navigation_mode {
                    event::NavigationMode::Mouse => true,
                    event::NavigationMode::Trackpad => ctx.modifiers.super_pressed(),
                };
                if is_zoom {
                    let fit_radius = ctx.state.borrow().world_bounds().bounding_radius();
                    // Zoom toward the cursor so the world point under it stays
                    // put. Falls back to a plain center zoom if the pointer
                    // position isn't known yet.
                    match ctx.last_mouse_pos {
                        Some(cursor) => self.zoom_to_cursor(
                            delta.y * 0.5,
                            fit_radius,
                            bounds,
                            cursor * ctx.surface_dpi,
                        ),
                        None => self.camera.zoom(delta.y * 0.5, fit_radius),
                    }
                } else {
                    self.camera.pan(delta);
                }
            }
            // Mouse-mode middle-drag pans, with or without Shift: the 2D view is
            // an orthographic top-down, so there is no orbit to distinguish. The
            // raw screen delta grabs the view (drag right -> content follows the
            // cursor).
            UserEvent::MouseDrag { delta, button: event::MouseButton::Middle } => {
                self.camera.pan(delta);
            }
            _ => {}
        };
        None
    }
}

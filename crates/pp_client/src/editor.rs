use pp_core::{
    clear_cuts::ClearCutsCommand, make_cuts::MakeCutsCommand, select::SelectionActionType,
    select_elements::SelectCommand, update_flaps::UpdateFlapsCommand, CommandType,
};
use pp_editor::{
    state::SelectTool,
    tool::{select_paint::DEFAULT_RADIUS, SelectBoxTool, SelectPaintTool, Tool},
    Editor,
};
use pp_save::save::Saveable;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Blob, Url};

use crate::{
    event::{self, EventHandleSuccess},
    keyboard,
    tool::select_paint::capture_select_buffer,
};

/// Triggers a file download in the browser.
///
/// `mime` is set on the blob so the browser knows what it was handed: without it
/// a PDF downloads blind rather than opening in the built-in viewer.
pub(crate) fn trigger_download(data: &[u8], filename: &str, mime: &str) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("No window")?;
    let document = window.document().ok_or("No document")?;

    // Create a Blob from the data
    let array = js_sys::Uint8Array::from(data);
    let blob_parts = js_sys::Array::new();
    blob_parts.push(&array);
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let blob = Blob::new_with_u8_array_sequence_and_options(&blob_parts, &options)?;

    // Create an object URL for the blob
    let url = Url::create_object_url_with_blob(&blob)?;

    // Create a temporary anchor element and click it
    let anchor = document.create_element("a")?.dyn_into::<web_sys::HtmlAnchorElement>()?;
    anchor.set_href(&url);
    anchor.set_download(filename);

    document.body().ok_or("No body")?.append_child(&anchor)?;
    anchor.click();
    document.body().ok_or("No body")?.remove_child(&anchor)?;

    // Clean up the object URL
    Url::revoke_object_url(&url)?;

    Ok(())
}

/// A variant of `EventHandler` just for `Editor` itself. Unlike other
/// implementors, `Editor` already owns its own `EditorState` (`self.state`),
/// so it can't also receive it as a disjoint `&mut` parameter the way tools
/// and viewports (which live *inside* `Editor`) do.
pub(crate) trait EditorEventHandler {
    fn handle_event(
        &mut self,
        ctx: &crate::EventContext,
        ev: &crate::UserEvent,
    ) -> Option<Result<crate::event::EventHandleSuccess, crate::event::EventHandleError>>;
}

impl EditorEventHandler for Editor {
    fn handle_event(
        &mut self,
        ctx: &crate::EventContext,
        event: &crate::UserEvent,
    ) -> Option<Result<crate::event::EventHandleSuccess, crate::event::EventHandleError>> {
        match event {
            // Select / cut keybinds
            event::UserEvent::KeyboardInput(event::KeyboardInputEvent::Down(
                keyboard::Key::Character(char),
            )) => match char.as_str() {
                // A: Select all
                "KeyA" => ctx.history.borrow_mut().add(pp_core::CommandType::Select(
                    SelectCommand::select_all(
                        &mut ctx.state.borrow_mut(),
                        match ctx.modifiers.alt_pressed() {
                            true => pp_core::select::SelectionActionType::Deselect,
                            false => pp_core::select::SelectionActionType::Select,
                        },
                    ),
                )),
                // S: Mark edge as cut or Save (CMD+S)
                "KeyS" => {
                    if ctx.modifiers.super_pressed() {
                        // CMD+S: Save state as GLB file download
                        let _ = ctx
                            .state
                            .borrow()
                            .save()
                            .and_then(|save_file| save_file.to_binary())
                            .inspect_err(|e| log::error!("Failed to save state: {:?}", e))
                            .inspect(|glb_data| {
                                let _ = trigger_download(
                                    glb_data,
                                    "workspace.glb",
                                    "model/gltf-binary",
                                );
                            });
                        return Some(Ok(event::EventHandleSuccess::stop_propagation()));
                    } else {
                        // S: Mark edge as cut
                        let state = &mut ctx.state.borrow_mut();
                        ctx.history.borrow_mut().add(match ctx.modifiers.alt_pressed() {
                            false => CommandType::MakeCuts(MakeCutsCommand::from_select(state)),
                            true => CommandType::ClearCuts(ClearCutsCommand::from_select(state)),
                        })
                    };
                }
                // C: Enter paint select mode
                "KeyC" => {
                    self.state.select_tool = SelectTool::Paint;
                    let cursor_pos = ctx.last_mouse_pos.unwrap_or(cgmath::Point2::new(0.0, 0.0))
                        * ctx.surface_dpi;
                    let tool = SelectPaintTool::new(cursor_pos, DEFAULT_RADIUS * ctx.surface_dpi);
                    // Warm the select buffer now so the first stroke is instant
                    capture_select_buffer(ctx, &self.state);
                    return Some(Ok(
                        EventHandleSuccess::set_tool(Some(Tool::SelectPaint(tool))).mark_dirty()
                    ));
                }
                // K: Expand the selection outwards by one ring of edges
                "KeyK" => {
                    let command = SelectCommand::expand_selection(&mut ctx.state.borrow_mut());
                    if let Some(command) = command {
                        ctx.history.borrow_mut().add(pp_core::CommandType::Select(command));
                    }
                }
                // D: Swap edge flap side
                "KeyD" => ctx.history.borrow_mut().add(pp_core::CommandType::UpdateFlaps(
                    UpdateFlapsCommand::swap_flaps(&mut ctx.state.borrow_mut()),
                )),
                // .: Frame the selection in every viewport's camera
                "Period" | "NumpadDecimal" => {
                    // Tools capture camera-derived state when they're created
                    // (translate's pixel-to-world scale, paint's warmed select
                    // buffer), so don't slide the camera out from under a
                    // gesture that's already in progress.
                    if self.active_tool.is_some() {
                        return None;
                    }
                    self.frame_selection(&ctx.state.borrow());
                    return Some(Ok(event::EventHandleSuccess::stop_propagation()));
                }
                // CMD+Z: Undo / redo
                "KeyZ" => {
                    if ctx.modifiers.super_pressed() {
                        let mut state = ctx.state.borrow_mut();
                        let mut history = ctx.history.borrow_mut();
                        if ctx.modifiers.shift_pressed() {
                            let _ = history.redo(&mut state);
                        } else {
                            let _ = history.undo(&mut state);
                        }
                    }
                }
                _ => {}
            },
            // ESC: Drop the whole selection, which is what ALT+A does and the
            // one thing Escape has always meant here - back out of whatever is
            // in progress. It reaches the editor only once nothing nearer has
            // claimed it: an active tool cancels itself, an armed text tool
            // stands down (see `viewport::cutting`), and a text box being typed
            // into never forwards keys to the engine at all. So by the time it
            // gets here there is nothing left to back out of but the selection.
            event::UserEvent::KeyboardInput(event::KeyboardInputEvent::Down(
                keyboard::Key::Named(keyboard::NamedKey::Escape),
            )) => {
                // Nothing selected is not a change, and an undo entry that
                // restores an empty selection would only be a step the user has
                // to press CMD+Z through twice.
                if ctx.state.borrow().selection.is_empty() {
                    return None;
                }
                ctx.history.borrow_mut().add(pp_core::CommandType::Select(
                    SelectCommand::select_all(
                        &mut ctx.state.borrow_mut(),
                        SelectionActionType::Deselect,
                    ),
                ));
                return Some(Ok(event::EventHandleSuccess::stop_propagation()));
            }
            // Left clicks "submit" selection queries through the GPU. Every
            // frame, the GPU is polled for the completion of such queries in
            // `draw` - when a query is ready, its action is parsed, all the
            // requested items are selected, and the buffer remains mapped
            // until any change in the viewport occurs.
            event::UserEvent::MouseInput(event::MouseInputEvent::Down(
                event::MouseButton::Left,
            )) => {
                // Reaching the editor with the text tool still armed means the
                // press wasn't over the pages - the cutting viewport takes it
                // otherwise - so there is nowhere to put a box. Stand the tool
                // down rather than leaving the cursor armed with nothing to
                // show for it, and let the click select as usual.
                self.state.placing_text = false;
                if self.state.select_tool != SelectTool::Box {
                    return None;
                }
                return ctx.last_mouse_pos.map(|mouse_pos| {
                    Ok(EventHandleSuccess::set_tool(Some(Tool::SelectBox(SelectBoxTool {
                        start_pos: mouse_pos * ctx.surface_dpi,
                        end_pos: mouse_pos * ctx.surface_dpi,
                        action: match ctx.modifiers.shift_pressed() {
                            true => SelectionActionType::Invert,
                            false => SelectionActionType::Select,
                        },
                        is_dirty: true,
                    }))))
                });
            }
            _ => {}
        };
        None
    }
}

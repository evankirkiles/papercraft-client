use pp_core::mesh::MeshElementType;
use pp_editor::viewport::{folding::FoldingViewport, ViewportBounds};

use crate::{event, keyboard};

use super::ViewportEventHandler;

impl ViewportEventHandler for FoldingViewport {
    fn handle_event(
        &mut self,
        ctx: &crate::EventContext,
        editor_state: &mut pp_editor::state::EditorState,
        ev: &crate::UserEvent,
        bounds: &ViewportBounds,
    ) -> Option<Result<crate::event::EventHandleSuccess, crate::event::EventHandleError>> {
        use event::UserEvent;
        // Anything but another step of the same Shift+middle-drag lets go of the
        // point it was holding.
        let is_pan_drag =
            matches!(ev, UserEvent::MouseDrag { .. }) && ctx.modifiers.shift_pressed();
        if !is_pan_drag {
            self.end_pan_drag();
        }
        match ev {
            UserEvent::KeyboardInput(event::KeyboardInputEvent::Down(key)) => match key {
                keyboard::Key::Named(keyboard::NamedKey::Tab) => {
                    return Some(Ok(event::EventHandleSuccess {
                        toggle_xray: true,
                        ..event::EventHandleSuccess::stop_propagation()
                    }));
                }
                _ => (),
            },
            UserEvent::MouseWheel { delta } => {
                // Ctrl+scroll tweens the fold in either navigation mode - it's a
                // feature, not a camera move.
                if ctx.modifiers.ctrl_pressed() {
                    let mut state = ctx.state.borrow_mut();
                    let new_t = (editor_state.t + (delta.y * 0.01)).clamp(0.0, 1.0);
                    editor_state.t = new_t;
                    state.meshes.iter_mut().for_each(|(_, mesh)| {
                        mesh.elem_dirty |= MeshElementType::all();
                        mesh.pieces.iter_mut().for_each(|(_, piece)| {
                            piece.t = new_t;
                            piece.elem_dirty = true;
                        });
                    });
                    return Some(Ok(event::EventHandleSuccess::stop_propagation()));
                }
                match ctx.navigation_mode {
                    // Blender-style: scroll only ever dollies.
                    event::NavigationMode::Mouse => self.camera.dolly(delta.y * 0.5),
                    event::NavigationMode::Trackpad => {
                        if ctx.modifiers.shift_pressed() {
                            self.camera.pan(delta);
                        } else if ctx.modifiers.super_pressed() {
                            self.camera.dolly(delta.y * 0.5);
                        } else {
                            self.camera.orbit(delta);
                        }
                    }
                }
            }
            // Mouse-mode middle-drag: Shift pans, otherwise orbits, matching
            // Blender. Panning holds the grabbed point under the cursor.
            UserEvent::MouseDrag { from, to, button: event::MouseButton::Middle } => {
                if ctx.modifiers.shift_pressed() {
                    self.pan_drag(
                        &ctx.state.borrow(),
                        bounds,
                        *from * ctx.surface_dpi,
                        *to * ctx.surface_dpi,
                    );
                } else {
                    self.camera.orbit(&cgmath::Point2::new(to.x - from.x, to.y - from.y));
                }
            }
            _ => {}
        };
        None
    }
}

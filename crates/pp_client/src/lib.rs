use editor::EditorEventHandler;
use event::{
    EventContext, EventHandleSuccess, EventHandler, ExternalEventHandleError,
    ExternalEventHandleSuccess, PressedState, UserEvent,
};
use keyboard::ModifierKeys;
use pp_core::{measures::Dimensions, print::PrintLayoutSettings};
use pp_editor::SplitId;
use pp_save::{load::Loadable, SaveFile};
use serde::{Deserialize, Serialize};
use slotmap::KeyData;
use std::{cell::RefCell, io::Cursor, ops::DerefMut, rc::Rc};
use store::AppCallbacks;
use tsify::Tsify;
use wasm_bindgen::prelude::*;

use crate::command::sync::SyncConnectionConfig;

mod command;
mod editor;
mod event;
mod image;
mod keyboard;
mod print;
mod store;
mod text;
mod tool;
mod viewport;

#[wasm_bindgen(typescript_custom_section)]
const SLOTMAP_TYPES: &'static str = r#"
export type KeyData = { idx: number; version: number };
export type SlotMap<T, U> = { value: U, version: number }[];
"#;

/// The real-world dimensions of the document's bounding box, in centimeters.
#[derive(Debug, Default, Clone, Copy, Tsify, Serialize, Deserialize)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct MeshBoundsCm {
    pub width: f32,
    pub depth: f32,
    pub height: f32,
}

/// The largest frame delta time-based state will act on, so a tab that stops
/// rendering (backgrounded, or blocked on a long load) resumes smoothly instead
/// of jumping by however long it was away.
const MAX_FRAME_DELTA_MS: f32 = 100.0;

#[wasm_bindgen]
#[derive(Debug, Default)]
pub struct App {
    /// The core model of the app, synchronized with the server
    state: Rc<RefCell<pp_core::State>>,
    /// The command stack for undoing / redoing operations
    history: Rc<RefCell<command::MultiplayerCommandStack>>,
    /// The GPU resources of the App. Only created once a canvas is `attach`ed.
    renderer: Rc<RefCell<Option<pp_draw::Renderer<'static>>>>,
    /// The client-side state of the app
    editor: pp_editor::Editor,
    /// The box being edited and what it looked like when the edit began.
    ///
    /// The panel's `<textarea>` writes straight into the document on every
    /// keystroke, so this is the only record of the state an undo has to get
    /// back to. Paired with `editor.state.editing_text`, which is what the rest
    /// of the engine reads.
    editing_before: Option<(pp_core::TextBoxId, pp_core::edit_text_box::TextContents)>,
    /// The faces, the shaper and the shaped buffers behind every text box.
    ///
    /// Owned here rather than by the renderer because it is not a GPU resource:
    /// it survives a canvas being detached and reattached, and it is what
    /// writes measured bounds back into the document, which has to happen
    /// whether or not there is anything to draw on.
    text: pp_text::TextSystem,

    /// Callbacks for synchronizing internal state with React state
    callbacks: Rc<RefCell<AppCallbacks>>,

    /// A common event context used across all event handlers
    event_context: EventContext,

    /// The `requestAnimationFrame` timestamp of the last `update`, used to
    /// derive the frame delta that drives time-based state like camera moves.
    last_timestamp: Option<u32>,

    /// The print run in flight, advanced one page per `update`. At most one
    /// runs at a time - they share a readback buffer, and the archive they
    /// produce is per-run.
    print_job: Option<print::PrintJob>,
}

/// "App" holds the entirey of the Rust application state. You can think of it
/// as the controller owning the Model (`pp_core`) and the View (`pp_draw`).
#[wasm_bindgen]
impl App {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        let state = Rc::new(RefCell::new(pp_core::State::default()));
        let history = Rc::new(RefCell::new(command::MultiplayerCommandStack::default()));
        let renderer = Rc::new(RefCell::<Option<pp_draw::Renderer<'static>>>::new(None));
        Self {
            event_context: EventContext {
                state: state.clone(),
                history: history.clone(),
                renderer: renderer.clone(),
                ..Default::default()
            },
            state,
            history,
            renderer,
            callbacks: Rc::new(RefCell::new(AppCallbacks::default())),
            editor: pp_editor::Editor::default(),
            editing_before: None,
            text: pp_text::TextSystem::new(),
            last_timestamp: None,
            print_job: None,
        }
    }

    /// Reloads the app by connecting to a `pp_server` websocket, where we recieve
    /// the save file bytes and live-connect to the websocket server for additional changes.
    pub fn load_live(&mut self, config: SyncConnectionConfig) -> Result<(), JsValue> {
        // Reset history to default state
        self.history.take();
        self.editor.reset();
        // Correct state will be streamed in over websocket
        self.history.borrow_mut().subscribe(self.state.clone(), &config)?;
        Ok(())
    }

    /// Reloads the app from the uncompressed bytes of a save file. Note that
    /// the `renderer`'s resources are untouched - these will be automatically
    /// synchronized with the new `state`.
    pub fn load_save(&mut self, bytes: &[u8]) -> Result<(), JsError> {
        let save_file = SaveFile::from_reader(Cursor::new(bytes))
            .map_err(|_| JsError::new("Failed to load save file."))?;
        let state = pp_core::State::load(save_file)?;
        self.state.replace(state);
        self.history.take();
        self.editor.reset();
        Ok(())
    }

    /// Attaches the Rust app to a canvas in the DOM. This allocates all the
    /// GPU resources the app might need. Actually drawing frames in a loop
    /// can then be done with `requestAnimationFrame` and the `draw` method.
    ///
    /// This is not an `async fn`, as one would keep the app borrowed until the GPU
    /// is ready, and any other call made from JS in the meantime would throw.
    pub fn attach(&mut self, canvas: web_sys::HtmlCanvasElement) -> js_sys::Promise {
        let is_attached = self.renderer.borrow().is_some();
        if !is_attached {
            pp_draw::Renderer::mark_all_dirty(&mut self.state.borrow_mut(), &mut self.editor);
        }
        let renderer = self.renderer.clone();
        wasm_bindgen_futures::future_to_promise(async move {
            if !is_attached {
                let (width, height) = (canvas.width(), canvas.height());
                let target = wgpu::SurfaceTarget::Canvas(canvas);
                let new_renderer = pp_draw::Renderer::new(target, width, height).await;
                renderer.replace(Some(new_renderer));
            }
            Ok(JsValue::UNDEFINED)
        })
    }

    /// Whether the GPU device was lost, meaning the app has to be unattached and
    /// attached again before it can draw.
    pub fn is_device_lost(&self) -> bool {
        self.renderer.borrow().as_ref().is_some_and(|renderer| renderer.is_lost())
    }

    /// De-allocates all the GPU resources for the app
    pub fn unattach(&mut self) {
        // A print run lives on the GPU we're about to drop, so it can never
        // finish. Settle its promise rather than leaving the caller hanging.
        if let Some(job) = self.print_job.take() {
            job.abort("The canvas was detached before printing finished");
        }
        self.renderer.replace(None);
    }

    /// Renders every page of the print layout and downloads them as one PDF.
    ///
    /// Each page is the cutting viewport's own render of that sheet - textured
    /// surfaces, fold and cut lines, and tabs - rasterized at `dpi` (300 by
    /// default) and placed into the PDF as an image.
    ///
    /// Pages render one per frame, so the returned promise settles some frames
    /// later: with the number of pages written, or with the reason the run
    /// failed.
    pub fn print(&mut self, dpi: Option<f32>) -> js_sys::Promise {
        let mut callbacks = None;
        // `Promise::new` runs its executor synchronously, so the functions are
        // always there by the time we look.
        let promise = js_sys::Promise::new(&mut |resolve, reject| {
            callbacks = Some((resolve, reject));
        });
        let (resolve, reject) = callbacks.expect("Promise executor did not run");
        if let Err(err) = self.start_print(
            dpi.unwrap_or(pp_draw::print::DEFAULT_PRINT_DPI),
            resolve,
            reject.clone(),
        ) {
            let _ = reject.call1(&JsValue::NULL, &err);
        }
        promise
    }

    fn start_print(
        &mut self,
        dpi: f32,
        resolve: js_sys::Function,
        reject: js_sys::Function,
    ) -> Result<(), JsValue> {
        if self.print_job.is_some() {
            return Err(JsValue::from_str("A print run is already in progress"));
        }
        let renderer = self.renderer.borrow();
        let renderer = renderer.as_ref().ok_or(JsValue::from_str("No canvas is attached"))?;

        // The grid is normally fitted in `draw`, but printing before the first
        // frame after an edit would otherwise miss a page.
        let mut state = self.state.borrow_mut();
        state.fit_pages_to_pieces();
        let target = pp_draw::print::PrintTarget::new(
            &renderer.ctx,
            &state.printing.page_size,
            &self.editor.preferences.theme,
            dpi,
        )
        .map_err(|err| JsValue::from_str(&err.to_string()))?;

        let pages = print::pages_to_render(&state);
        self.print_job = Some(print::PrintJob::new(
            target,
            state.printing.page_size.dimensions(),
            pages,
            resolve,
            reject,
        ));
        Ok(())
    }

    /// Places an uploaded image onto the pages, at `(x, y)` in logical canvas
    /// pixels - i.e. where the user dropped it.
    ///
    /// `bytes` is the encoded file (PNG / JPEG) as it came off disk. It rides
    /// along inside the resulting command, which is how the server and any
    /// other clients get a copy; the image itself is then part of the document
    /// and is written into the save file.
    ///
    /// Errors if the drop didn't land on a 2D page view, or if the bytes aren't
    /// an image we can read.
    pub fn add_image(&mut self, bytes: &[u8], x: f32, y: f32) -> Result<(), JsError> {
        let command = {
            let mut state = self.state.borrow_mut();
            image::add_image_command(&mut state, &self.editor, bytes, cgmath::Point2::new(x, y))?
        };
        self.history
            .borrow_mut()
            .execute(&mut self.state.borrow_mut(), command)
            .map_err(|_| JsError::new("Failed to place the image."))
    }

    /// Returns a snapshot of the editor's state
    pub fn get_editor_snapshot(&self) -> Result<JsValue, JsValue> {
        Ok(serde_wasm_bindgen::to_value(&self.editor)?)
    }

    // ---- RENDER CYCLE -----
    // Functions called in a loop or in a global listener, relevant to the renderer.

    /// Updates the internal state of any time-based states in the canvas, e.g.
    /// scene changes which aren't caused directly by an interaction (like animations)
    pub fn update(&mut self, timestamp: u32) -> Result<(), JsError> {
        // Advance any camera animations before the renderer is needed, so they
        // keep running even in the frames before a canvas is attached. The
        // delta is capped so a backgrounded tab, which stops firing frames,
        // doesn't resume by teleporting the camera most of the way there.
        let dt_ms = self
            .last_timestamp
            .map(|last| (timestamp.wrapping_sub(last) as f32).clamp(0.0, MAX_FRAME_DELTA_MS))
            .unwrap_or(0.0);
        self.last_timestamp = Some(timestamp);
        self.editor.tick_cameras(dt_ms);

        let mut renderer = self.renderer.borrow_mut();
        let renderer = renderer.as_mut().ok_or(AppError::NoCanvasAttached)?;
        renderer.select_poll();
        if self.print_job.as_mut().is_some_and(|job| !job.tick(renderer)) {
            self.print_job = None;
        }
        if self.editor.is_dirty {
            self.editor.is_dirty = false;
            let snapshot = serde_wasm_bindgen::to_value(&self.editor)?;
            self.fire_editor_callbacks(&snapshot);
        }
        Ok(())
    }

    /// Draws a single frame of the app to the canvas.
    pub fn draw(&mut self, _timestamp: u32) -> Result<(), JsError> {
        let mut renderer = self.renderer.borrow_mut();
        let mut state = self.state.borrow_mut();
        let renderer = renderer.as_mut().ok_or(AppError::NoCanvasAttached)?;
        let state = state.deref_mut();
        // Shaping comes first: it is what fills in each box's footprint, and
        // both the page fitting above and the renderer below read that.
        self.text.layout(state);
        state.fit_pages_to_pieces();
        renderer.prepare(state, &mut self.editor, &mut self.text);
        renderer.render(state, &self.editor);
        Ok(())
    }

    /// Resizes the virtual dimensions of the canvas.
    pub fn resize(&mut self, width: f32, height: f32, dpr: f32) -> Result<(), JsError> {
        // Whole pixels, like the surface: at a fractional `dpr` the viewports would
        // otherwise overhang it, which WebGL rejects
        let dimensions =
            Dimensions { width: (width * dpr).floor(), height: (height * dpr).floor() };
        let mut renderer = self.renderer.borrow_mut();
        let renderer = renderer.as_mut().ok_or(AppError::NoCanvasAttached)?;
        self.editor.resize(&dimensions, dpr);
        renderer.resize(&dimensions.into(), &mut self.editor);
        // TODO: Remove this other PhysicalDimensions type
        self.event_context.surface_size = Dimensions { width, height };
        self.event_context.surface_dpi = dpr;
        Ok(())
    }

    // ---- HOOKS ----
    // Functions that can be invoked by JavaScript on user interaction with HTML.

    /// Updates the split ratio between two viewports
    pub fn update_split(&mut self, id: u64, ratio: f32) {
        let id: SplitId = KeyData::from_ffi(id).into();
        if let Some(split) = self.editor.layout.splits.get_mut(id) {
            split.ratio = ratio;
            split.is_dirty = true;
            self.editor.update();
        }
    }

    /// Sets the select mode of the application
    pub fn set_select_mode(&mut self, select_mode: pp_editor::state::SelectionMode) {
        self.editor.state.selection_mode = select_mode;
        self.editor.is_dirty = true;
        // A cached select buffer was rendered for the old mask, so the paint
        // tool has to re-capture before it can pick up the new element type.
        if matches!(self.editor.active_tool, Some(pp_editor::tool::Tool::SelectPaint(_))) {
            tool::select_paint::capture_select_buffer(&self.event_context, &self.editor.state);
        }
    }

    /// Switches between the box-drag and brush-paint selection gestures, the
    /// JS-side equivalent of the `C` / `Esc` keybinds.
    pub fn set_select_tool(&mut self, select_tool: pp_editor::state::SelectTool) {
        use pp_editor::{
            state::SelectTool,
            tool::{select_paint::DEFAULT_RADIUS, SelectPaintTool, Tool},
        };
        if self.editor.state.select_tool == select_tool {
            return;
        }
        self.editor.state.select_tool = select_tool;
        self.editor.is_dirty = true;
        match select_tool {
            SelectTool::Paint => {
                let cursor_pos =
                    self.event_context.last_mouse_pos.unwrap_or(cgmath::Point2::new(0.0, 0.0))
                        * self.event_context.surface_dpi;
                let tool = SelectPaintTool::new(
                    cursor_pos,
                    DEFAULT_RADIUS * self.event_context.surface_dpi,
                );
                tool::select_paint::capture_select_buffer(&self.event_context, &self.editor.state);
                self.editor.active_tool = Some(Tool::SelectPaint(tool));
            }
            SelectTool::Box => {
                if matches!(self.editor.active_tool, Some(Tool::SelectPaint(_))) {
                    self.editor.active_tool = None;
                }
            }
        }
    }

    /// Sets the x-ray mode of the application
    pub fn set_is_xray(&mut self, is_xray: bool) {
        self.editor.state.is_xray = is_xray;
        self.editor.is_dirty = true;
    }

    /// Toggles between lined and lineless mode: whether mountain / valley folds
    /// are stroked at all, or only the piece silhouette is.
    ///
    /// This is a display preference rather than document state, so - like x-ray
    /// mode - it is client-local and not undoable.
    pub fn set_fold_lines(&mut self, fold_lines: bool) {
        self.editor.preferences.theme.sizes.fold_lines = fold_lines;
        // The theme lives in a GPU uniform, so it needs a re-upload...
        self.editor.preferences.is_dirty = true;
        // ...and the snapshot needs to be re-pushed for the UI to follow it.
        self.editor.is_dirty = true;
    }

    /// Toggles overink: whether glue tabs bleed the piece's own ink out past the
    /// fold seam, so a joint that lands a hair off shows color rather than a
    /// white sliver.
    ///
    /// A display preference like `set_fold_lines`, not document state - but one
    /// the print pass honours, since it changes what belongs on the paper.
    pub fn set_overink(&mut self, overink: bool) {
        self.editor.preferences.theme.sizes.overink = overink;
        // The theme lives in a GPU uniform, so it needs a re-upload...
        self.editor.preferences.is_dirty = true;
        // ...and the snapshot needs to be re-pushed for the UI to follow it.
        self.editor.is_dirty = true;
    }

    /// Applies an incremental uniform scale factor to every mesh in the
    /// document, e.g. `new_scale / old_scale` computed by the caller.
    pub fn scale_mesh(&mut self, factor: f32) {
        let meshes = self.state.borrow().meshes.keys().collect();
        let cmd =
            pp_core::CommandType::ScaleMesh(pp_core::commands::scale_mesh::ScaleMeshCommand {
                meshes,
                factor,
            });
        self.history
            .borrow_mut()
            .execute(&mut self.state.borrow_mut(), cmd)
            .expect("scale_mesh command should never fail");
    }

    /// The user-configurable part of the print layout: page size and margins.
    ///
    /// This lives on `pp_core::State` rather than the editor, so it isn't part
    /// of the pushed editor snapshot - callers poll it, the same way they poll
    /// `get_mesh_bounds`. That also means it tracks undo / redo for free.
    pub fn get_print_layout(&self) -> PrintLayoutSettings {
        self.state.borrow().printing.settings()
    }

    /// Overwrites the page size and margins, as an undoable command.
    pub fn set_print_layout(&mut self, settings: PrintLayoutSettings) {
        let before = self.state.borrow().printing.settings();
        if before == settings {
            return;
        }
        let cmd = pp_core::CommandType::SetPrintLayout(
            pp_core::commands::set_print_layout::SetPrintLayoutCommand { before, after: settings },
        );
        self.history
            .borrow_mut()
            .execute(&mut self.state.borrow_mut(), cmd)
            .expect("set_print_layout command should never fail");
    }

    /// Arms the text tool, so the next click or drag on the pages places a box.
    ///
    /// The toolbar's way in, and exactly what the `T` keybind does. Neither
    /// places anything by itself: a drag says how wide the text should be and a
    /// click asks for a box that sizes itself to its content, and which of those
    /// happened isn't known until the button comes back up. See
    /// [`crate::tool::place_text`].
    pub fn arm_text_tool(&mut self) {
        self.editor.state.placing_text = true;
        self.editor.is_dirty = true;
    }

    /// Marks `id` as being edited and snapshots it for the eventual undo.
    ///
    /// Any edit already in flight is committed first, so switching boxes leaves
    /// one undo entry per box rather than merging them.
    fn begin_edit(&mut self, id: pp_core::TextBoxId) {
        if self.editing_before.is_some() {
            let _ = self.commit_text_edit();
        }
        let before =
            self.state.borrow().text_boxes.get(&id).map(pp_core::edit_text_box::TextContents::of);
        if let Some(before) = before {
            self.editing_before = Some((id, before));
            self.editor.state.editing_text = Some(id);
            self.editor.is_dirty = true;
        }
    }

    /// Adds a font face from file bytes, returning the families it provided.
    ///
    /// Only the default family is compiled in; everything else arrives this
    /// way, fetched by the client. Every box is reshaped afterwards, so text
    /// that has been standing in a fallback snaps to its real face as soon as
    /// the file lands - see [`pp_text::TextSystem::register_font`], which drops
    /// the shaped buffers to make that happen.
    ///
    /// The bytes must be TTF or OTF. woff2 is a web transport wrapper that the
    /// shaper cannot read.
    pub fn register_font(&mut self, bytes: &[u8]) -> Vec<String> {
        self.text.register_font(bytes.to_vec())
    }

    /// The font families some box asks for that aren't loaded yet, for the
    /// client to go and fetch.
    ///
    /// Empty in the ordinary case. A family lands here when a document is
    /// opened that names a face this session hasn't been given - which is most
    /// documents, since only the default travels in the binary.
    pub fn get_missing_fonts(&self) -> Vec<String> {
        self.text.missing_families()
    }

    /// The box with an uncommitted edit, as a decimal string, if there is one.
    ///
    /// A string because a `TextBoxId` is a full `u64` and JavaScript's `number`
    /// is not; see [`pp_editor::state::EditorState::editing_text`].
    pub fn get_editing_text_box(&self) -> Option<String> {
        self.editor.state.editing_text.map(|id| id.0.to_string())
    }

    /// Sets a text box's words, without recording a command.
    ///
    /// This is the live preview behind the panel's `<textarea>`: it runs on
    /// every keystroke, so it deliberately does *not* touch the undo stack or
    /// the multiplayer wire - a command per character would flood both. The
    /// single coalesced [`Self::commit_text_edit`] at the end of the edit is
    /// what makes it durable; see [`crate::text`].
    ///
    /// Reshaping is left to the next frame, which is what `needs_layout` is
    /// for: the engine redraws the box in its new shape without anything here
    /// having to know how wide the words are.
    pub fn set_text_box_content(&mut self, id: &str, content: &str) -> Result<(), JsError> {
        let id = pp_core::TextBoxId(id.parse()?);
        let mut state = self.state.borrow_mut();
        let text_box = state.text_boxes.get_mut(&id).ok_or(text::TextError::NoSuchBox)?;
        if text_box.content == content {
            return Ok(());
        }
        content.clone_into(&mut text_box.content);
        text_box.needs_layout = true;
        text_box.is_dirty = true;
        Ok(())
    }

    /// Starts editing an existing text box, named by its decimal-string id.
    pub fn begin_text_edit(&mut self, id: &str) -> Result<(), JsError> {
        let id = pp_core::TextBoxId(id.parse()?);
        if !self.state.borrow().text_boxes.contains_key(&id) {
            return Err(JsError::new("That text box no longer exists"));
        }
        self.begin_edit(id);
        Ok(())
    }

    /// Opens the double-clicked text box for typing, reporting whether one was.
    ///
    /// The gesture's first click has already run through the ordinary selection
    /// path, so "the box that was double-clicked" is simply the box that is now
    /// selected - no second hit test, and no way for the two to disagree about
    /// which box the pointer was over. A double click on anything else leaves a
    /// selection that is empty or is not a lone text box, and does nothing.
    ///
    /// Marking the box as being edited is all that happens here: the caret
    /// belongs to the panel's `<textarea>`, which follows
    /// [`Self::get_editing_text_box`] and focuses itself.
    pub fn begin_text_edit_at_selection(&mut self) -> bool {
        let id = {
            let state = self.state.borrow();
            match state.get_selected_text_boxes()[..] {
                [id] => id,
                _ => return false,
            }
        };
        self.begin_edit(id);
        true
    }

    /// Ends the edit in flight, recording everything it changed as one undo
    /// entry.
    ///
    /// Called when the field loses focus, the selection moves on, or the user
    /// undoes. Committing an empty box leaves it in the document with nothing
    /// to draw rather than deleting it - the user may be about to type into it
    /// again, and `X` is how things get removed.
    pub fn commit_text_edit(&mut self) -> Result<(), JsError> {
        let Some((id, before)) = self.editing_before.take() else { return Ok(()) };
        self.editor.state.editing_text = None;
        self.editor.is_dirty = true;
        let command = text::commit_text_command(&self.state.borrow(), id, before)?;
        let Some(command) = command else { return Ok(()) };
        self.history
            .borrow_mut()
            .execute(&mut self.state.borrow_mut(), command)
            .map_err(|e| JsError::new(&format!("{e:?}")))?;
        Ok(())
    }

    /// Abandons the edit in flight, putting the box back as it was.
    ///
    /// Unlike a commit this *reverts*: the live setters have already written
    /// every keystroke into the document, so there is something to undo even
    /// though nothing was ever recorded.
    pub fn cancel_text_edit(&mut self) {
        let Some((id, before)) = self.editing_before.take() else { return };
        self.editor.state.editing_text = None;
        self.editor.is_dirty = true;
        let mut state = self.state.borrow_mut();
        if let Some(text_box) = state.text_boxes.get_mut(&id) {
            text_box.content = before.content;
            text_box.style = before.style;
            text_box.bounds = before.bounds;
            text_box.needs_layout = true;
            text_box.is_dirty = true;
        }
    }

    /// The style of the selected text, if exactly one box is selected.
    ///
    /// `None` for a mixed or empty selection: the style panel has nothing
    /// coherent to show for two boxes in different fonts.
    pub fn get_selected_text_style(&self) -> Option<pp_core::print::TextStyle> {
        let state = self.state.borrow();
        let selected = state.get_selected_text_boxes();
        let [id] = selected[..] else { return None };
        state.text_boxes.get(&id).map(|text_box| text_box.style.clone())
    }

    /// The selected text box's id, words and style, if exactly one is selected.
    ///
    /// `None` for a mixed or empty selection: two boxes have no one string to
    /// put in the field, and nothing to edit.
    pub fn get_selected_text(&self) -> Option<text::SelectedText> {
        let state = self.state.borrow();
        let selected = state.get_selected_text_boxes();
        let [id] = selected[..] else { return None };
        state.text_boxes.get(&id).map(|text_box| text::SelectedText {
            id: id.0.to_string(),
            content: text_box.content.clone(),
            style: text_box.style.clone(),
            width_cm: text_box.bounds.width,
        })
    }

    /// Restyles every selected text box, as one undoable step.
    ///
    /// The boxes reshape on the next frame, which is what resizes them to fit
    /// the new face.
    pub fn set_selected_text_style(&mut self, style: pp_core::print::TextStyle) {
        let mut state = self.state.borrow_mut();
        let mut history = self.history.borrow_mut();
        for id in state.get_selected_text_boxes() {
            let Some(text_box) = state.text_boxes.get(&id) else { continue };
            let command =
                pp_core::edit_text_box::EditTextBoxCommand::restyle(id, text_box, style.clone());
            if command.is_noop() {
                continue;
            }
            let _ = history.execute(&mut state, pp_core::CommandType::EditTextBox(command));
        }
    }

    /// Returns the real-world dimensions of the document's world-space
    /// bounding box, in centimeters (1 world unit = 1 cm). All-zero if there
    /// are no meshes / vertices. Unit formatting (cm vs. m) is left to JS.
    pub fn get_mesh_bounds(&self) -> MeshBoundsCm {
        let aabb = self.state.borrow().world_bounds();
        if aabb.is_empty() {
            return MeshBoundsCm::default();
        }
        let size = aabb.size();
        MeshBoundsCm { width: size.x, depth: size.y, height: size.z }
    }

    /// Internal function used to route an event to the viewport a user is currently
    /// interacting with, e.g. where their mouse is hovered. If the event still
    /// propagated, then the controller can maybe do some last-minute processing.
    fn handle_event(
        &mut self,
        ev: &UserEvent,
    ) -> Result<ExternalEventHandleSuccess, ExternalEventHandleError> {
        // 0. While a text box is being edited, the HTML overlay owns the
        // keyboard. The client also declines to forward keystrokes aimed at a
        // focused input, but that guard lives in JS and this one is what makes
        // the invariant true regardless of who calls in: typing "grab" must not
        // start a grab, a rotate and a box-select.
        if self.editor.state.editing_text.is_some() && matches!(ev, UserEvent::KeyboardInput(_)) {
            return Ok(ExternalEventHandleSuccess::ContinuePropagation);
        }

        // 1. If a tool is active, it gets all input until canceled
        let res = match self.editor.active_tool.as_mut() {
            Some(t) => t.handle_event(&self.event_context, &mut self.editor.state, ev),
            None => None,
        };
        if let Some(result) = res.and_then(|res| self.process_event(res)) {
            return result;
        }

        // 2. Otherwise, pass input into the viewport
        let viewport =
            self.editor.active_viewport.and_then(|v| self.editor.layout.viewports.get_mut(v));
        let res = match viewport {
            Some(viewport) => {
                viewport.handle_event(&self.event_context, &mut self.editor.state, ev)
            }
            None => None,
        };
        if let Some(result) = res.and_then(|res| self.process_event(res)) {
            return result;
        }

        // 3. If no viewport-specific functionality, pass to the editor itself
        let res = self.editor.handle_event(&self.event_context, ev);
        if let Some(result) = res.and_then(|res| self.process_event(res)) {
            return result;
        }

        Ok(ExternalEventHandleSuccess::default())
    }

    /// Applies any side-effects from an internal event handler, mapping the
    /// result back into the top-level type.
    fn process_event(
        &mut self,
        res: Result<EventHandleSuccess, event::EventHandleError>,
    ) -> Option<Result<event::ExternalEventHandleSuccess, event::ExternalEventHandleError>> {
        match res {
            Ok(res) => {
                // Apply any active tool passed from the handler
                if let Some(active_tool) = res.set_tool {
                    self.editor.active_tool = active_tool;
                    self.editor.is_dirty = true;
                }
                // Push a snapshot for handlers which mutated the editor state
                if res.mark_dirty {
                    self.editor.is_dirty = true;
                }
                // Apply any x-ray toggle passed from the handler
                if res.toggle_xray {
                    self.editor.state.is_xray = !self.editor.state.is_xray;
                    self.editor.is_dirty = true;
                }
                res.stop_propagation.then_some(Ok(res.external))
            }
            Err(_) => Some(Err(ExternalEventHandleError::Unknown)),
        }
    }

    // ---- HANDLERS -----
    // Functions that are invoked directly by a JavaScript listener.

    pub fn handle_mouse_enter(
        &mut self,
        x: f32,
        y: f32,
    ) -> Result<event::ExternalEventHandleSuccess, event::ExternalEventHandleError> {
        let pos = cgmath::Point2::new(x, y);
        self.editor.active_viewport = self.editor.viewport_at(pos * self.editor.layout.dpr);
        self.event_context.last_mouse_pos = None;
        self.handle_event(&UserEvent::Pointer(event::PointerEvent::Enter))
    }

    pub fn handle_mouse_move(
        &mut self,
        x: f32,
        y: f32,
        buttons: u32,
    ) -> Result<event::ExternalEventHandleSuccess, event::ExternalEventHandleError> {
        let pos = cgmath::Point2::new(x, y);
        let curr_viewport = self.editor.viewport_at(pos * self.editor.layout.dpr);

        // In mouse navigation mode, a move made with the middle button held is a
        // camera drag rather than a hover: route the move to the viewport and
        // skip the enter/exit/hit-test path so orbiting never re-selects. The
        // drag must stay within the viewport it began in, hence the same-
        // viewport guard.
        const MIDDLE_BUTTON_MASK: u32 = 0b100;
        if self.event_context.navigation_mode == event::NavigationMode::Mouse
            && buttons & MIDDLE_BUTTON_MASK != 0
        {
            if let (Some(prev), true) =
                (self.event_context.last_mouse_pos, curr_viewport == self.editor.active_viewport)
            {
                self.event_context.last_mouse_pos = Some(pos);
                return self.handle_event(&UserEvent::MouseDrag {
                    from: prev,
                    to: pos,
                    button: event::MouseButton::Middle,
                });
            }
        }

        // If the user left an active viewport, notify the old viewport
        if let Some(active) = self.editor.active_viewport {
            if curr_viewport.is_none_or(|curr| curr != active) {
                self.handle_event(&UserEvent::Pointer(event::PointerEvent::Exit))?;
            }
        }

        // If the user entered a new viewport, notify the new viewport
        if let Some(curr) = curr_viewport {
            if self.editor.active_viewport.is_none_or(|active| curr != active) {
                self.editor.active_viewport = Some(curr);
                self.event_context.last_mouse_pos = None;
                self.handle_event(&UserEvent::Pointer(event::PointerEvent::Enter))?;
            }
        }

        // Always emit the mouse move event to the most-recent viewport
        let pos = cgmath::Point2::new(x, y);
        self.event_context.last_mouse_pos = Some(pos);
        self.handle_event(&UserEvent::Pointer(event::PointerEvent::Move(pos)))
    }

    pub fn handle_mouse_exit(
        &mut self,
    ) -> Result<event::ExternalEventHandleSuccess, event::ExternalEventHandleError> {
        let res = self.handle_event(&UserEvent::Pointer(event::PointerEvent::Exit));
        self.editor.active_viewport = None;
        res
    }

    pub fn handle_wheel(
        &mut self,
        dx: f32,
        dy: f32,
    ) -> Result<event::ExternalEventHandleSuccess, event::ExternalEventHandleError> {
        self.handle_event(&UserEvent::MouseWheel { delta: cgmath::Point2::new(-dx, -dy) })
    }

    pub fn handle_modifiers_changed(&mut self, modifiers: u32) {
        self.event_context.modifiers = ModifierKeys::from_bits_truncate(modifiers);
    }

    /// Selects the pointer-to-camera scheme. See [`event::NavigationMode`].
    /// Driven from JS, which owns the persisted (localStorage) preference.
    pub fn set_navigation_mode(&mut self, mode: event::NavigationMode) {
        self.event_context.navigation_mode = mode;
    }

    /// Handles named key input.
    pub fn handle_named_key(
        &mut self,
        key: keyboard::NamedKey,
        pressed: PressedState,
    ) -> Result<event::ExternalEventHandleSuccess, event::ExternalEventHandleError> {
        let key = keyboard::Key::Named(key);
        self.handle_event(&UserEvent::KeyboardInput(match pressed {
            PressedState::Pressed => event::KeyboardInputEvent::Down(key),
            PressedState::Unpressed => event::KeyboardInputEvent::Up(key),
        }))
    }

    /// Handles single-character keyboard input. This is so we can map to ASCII
    /// and not have to do string transformations across the WASM boundary.
    pub fn handle_key(
        &mut self,
        key: &str,
        pressed: PressedState,
    ) -> Result<event::ExternalEventHandleSuccess, event::ExternalEventHandleError> {
        let key = keyboard::Key::from_key_code(key);
        self.handle_event(&UserEvent::KeyboardInput(match pressed {
            PressedState::Pressed => event::KeyboardInputEvent::Down(key),
            PressedState::Unpressed => event::KeyboardInputEvent::Up(key),
        }))
    }

    /// Handles clicks of all mouse buttons
    pub fn handle_mouse_button(
        &mut self,
        button: event::MouseButton,
        pressed: PressedState,
    ) -> Result<event::ExternalEventHandleSuccess, event::ExternalEventHandleError> {
        self.handle_event(&UserEvent::MouseInput(match pressed {
            PressedState::Pressed => event::MouseInputEvent::Down(button),
            PressedState::Unpressed => event::MouseInputEvent::Up(button),
        }))
    }
}

#[derive(Debug, Clone)]
enum AppError {
    NoCanvasAttached,
}

impl std::error::Error for AppError {}
impl core::fmt::Display for AppError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:?}", self)
    }
}

/// Instruments Rust's logger with `console.log` capabilities on the web.
/// Call this once and only once at the start of the application.
#[wasm_bindgen]
pub fn install_logging() {
    // Set up console logging / console error
    // #[cfg(feature = "console_error_panic_hook")]
    console_error_panic_hook::set_once();
    console_log::init_with_level(log::Level::Info).expect("Failed to initialize logger");
}

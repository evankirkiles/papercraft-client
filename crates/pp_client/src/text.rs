//! Placing and editing text on the pages.
//!
//! The engine owns *what* the text says, how it looks, and - through
//! [`pp_text`] - how it is shaped and drawn. What it does not own is the act of
//! typing: that happens in an HTML `<textarea>` in the side panel, because the
//! browser already has a caret, a selection, a clipboard and an IME, and none
//! of that is worth rebuilding in wgpu.
//!
//! The panel pushes each keystroke straight into the document through
//! [`App::set_text_box_content`](crate::App::set_text_box_content), so the
//! canvas is a live preview and there is no second renderer to disagree with
//! it. Nothing reaches the undo stack or the wire until the edit ends: see
//! [`pp_editor::state::EditorState::editing_text`], which marks an edit as
//! uncommitted, and `App::commit_text_edit`, which turns the whole thing into
//! one [`EditTextBoxCommand`].

use pp_core::{
    add_text_box::AddTextBoxCommand,
    edit_text_box::{EditTextBoxCommand, TextContents},
    print::TextStyle,
    CommandType, TextBoxId,
};
use pp_editor::{
    viewport::{Viewport, ViewportContent},
    Editor,
};
use serde::{Deserialize, Serialize};
use tsify::Tsify;

/// Why a text box couldn't be placed or updated.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TextError {
    /// The cursor wasn't over a 2D view. Text lives on the pages, and there is
    /// nowhere to put it in the folded 3D view.
    NotOverPages,
    /// The named box isn't in the document (deleted, or undone away).
    NoSuchBox,
}

impl std::error::Error for TextError {}
impl core::fmt::Display for TextError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NotOverPages => write!(f, "Text can only be placed on the 2D page view"),
            Self::NoSuchBox => write!(f, "That text box no longer exists"),
        }
    }
}

/// A fresh id for a text box. Random for the same reason an image box's is:
/// two clients editing one document mint these with no chance to agree.
pub(crate) fn next_text_box_id() -> TextBoxId {
    let word = || (js_sys::Math::random() * f64::from(u32::MAX)) as u64;
    // Never zero: the select buffer reads a zero id as "nothing was drawn here".
    TextBoxId((word() << 32 | word()) | 1)
}

/// The cutting viewport under `pos` (in logical canvas pixels), if any.
///
/// Shared with the image drop, which needs exactly the same lookup.
pub(crate) fn cutting_viewport_at(
    editor: &Editor,
    pos: cgmath::Point2<f32>,
) -> Option<(&Viewport, &pp_editor::viewport::cutting::CuttingViewport)> {
    let pos = pos * editor.layout.dpr;
    editor
        .layout
        .viewports
        .values()
        .filter(|viewport| viewport.bounds.area.contains(&pos))
        .find_map(|viewport| match &viewport.content {
            ViewportContent::Cutting(cutting) => Some((viewport, cutting)),
            ViewportContent::Folding(_) => None,
        })
}

/// The command placing an empty text box centered at `center`, in world
/// (centimeter) space, plus the id it will have.
pub(crate) fn add_text_command(center: cgmath::Point2<f32>) -> (TextBoxId, CommandType) {
    let id = next_text_box_id();
    (id, CommandType::AddTextBox(AddTextBoxCommand::new(id, [center.x, center.y])))
}

/// The command placing an empty text box at the centre of the 2D view.
///
/// For a toolbar button, which has no cursor position to place against. Uses
/// the first cutting viewport, since with more than one there is no better
/// answer and the box is about to be dragged somewhere anyway.
pub(crate) fn add_text_command_centered(
    editor: &Editor,
) -> Result<(TextBoxId, CommandType), TextError> {
    let (viewport, cutting) = editor
        .layout
        .viewports
        .values()
        .find_map(|viewport| match &viewport.content {
            ViewportContent::Cutting(cutting) => Some((viewport, cutting)),
            ViewportContent::Folding(_) => None,
        })
        .ok_or(TextError::NotOverPages)?;
    let area = &viewport.bounds.area;
    let middle = cgmath::Point2::new(area.x + area.width / 2.0, area.y + area.height / 2.0);
    Ok(add_text_command(cutting.world_pos(&viewport.bounds, middle)))
}

/// The command placing an empty text box under `pos`, in logical canvas pixels.
///
/// Used by the WASM entry point, which has a cursor position but no viewport in
/// hand; the `T` keybind is already inside the viewport and calls
/// [`add_text_command`] directly.
pub(crate) fn add_text_command_at(
    editor: &Editor,
    pos: cgmath::Point2<f32>,
) -> Result<(TextBoxId, CommandType), TextError> {
    let (viewport, cutting) = cutting_viewport_at(editor, pos).ok_or(TextError::NotOverPages)?;
    let center = cutting.world_pos(&viewport.bounds, pos * editor.layout.dpr);
    Ok(add_text_command(center))
}

/// The command turning an in-flight edit into one undo entry.
///
/// `before` is the snapshot taken when the edit began; the box's current state
/// is the `after`. Coalescing this way is what keeps a sentence from becoming
/// forty undo steps and forty messages to every peer.
///
/// Returns `None` when nothing actually changed, which is the common case: the
/// panel commits on every blur and selection change, most of which follow no
/// typing at all.
pub(crate) fn commit_text_command(
    state: &pp_core::State,
    id: TextBoxId,
    before: TextContents,
) -> Result<Option<CommandType>, TextError> {
    let text_box = state.text_boxes.get(&id).ok_or(TextError::NoSuchBox)?;
    let command = EditTextBoxCommand { id, before, after: TextContents::of(text_box) };
    Ok((!command.is_noop()).then_some(CommandType::EditTextBox(command)))
}

/// The selected text box, as the side panel's editor needs it.
///
/// Polled rather than pushed, for the same reason the style panel already
/// polls: text lives on the Rust document, not in the editor snapshot, so this
/// is also what makes the field follow an undo, a redo, or a peer's change.
#[derive(Debug, Clone, Tsify, Serialize, Deserialize)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct SelectedText {
    /// The box's id, as a decimal string - a `u64` does not survive a round
    /// trip through JavaScript's `number`.
    pub id: String,
    pub content: String,
    pub style: TextStyle,
}

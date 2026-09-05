use cgmath::Matrix4;
use pp_core::{
    measures::Rect,
    print::{TextBox, TextStyle},
    State, TextBoxId,
};
use serde::{Deserialize, Serialize};

/// A text box's content, style and placement, stored in the save file's root
/// extras.
///
/// The words and the style are the whole payload - they are what the document
/// means, and any reader shapes the glyphs again from them out of the same
/// bundled faces. Nothing about the rendering is stored.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TextBoxExtra {
    /// The box's own stable id.
    pub id: u64,
    /// The text, with `\n` between lines.
    pub content: String,
    /// The font, size, color and leading it is drawn with.
    pub style: TextStyle,
    /// The box's local footprint, anchored at its top-left corner. Files
    /// written before that convention stored it centered on the origin
    /// instead; see [`anchor_top_left`].
    pub bounds: Rect<f32>,
    /// Where the box sits on the pages (column-major).
    pub transform: [[f32; 4]; 4],
    /// The rendered glyphs, from files written before text was shaped natively.
    ///
    /// Read and discarded. Kept as fields rather than dropped outright so an
    /// older `.pp` still deserializes; they are never written again, so a file
    /// loses its baked text rasters - and a good deal of its size - the first
    /// time it is saved.
    #[serde(default, skip_serializing)]
    pub asset: Option<u64>,
    #[serde(default, skip_serializing)]
    pub image: Option<usize>,
}

/// Reads the document's text boxes, for storing in the save file.
///
/// `image_ids` is the mapping from the document's images to the indices they
/// were written at, built by the caller as it emitted them.
pub fn save_text_boxes(state: &State) -> Vec<TextBoxExtra> {
    state
        .text_boxes
        .iter()
        .map(|(id, text_box)| TextBoxExtra {
            id: id.0,
            content: text_box.content.clone(),
            style: text_box.style.clone(),
            bounds: text_box.bounds,
            transform: text_box.transform.into(),
            asset: None,
            image: None,
        })
        .collect()
}

/// Restores the text boxes onto a freshly loaded document.
///
/// Any raster an older file baked in is ignored: the glyphs are shaped from
/// `content` and `style` on the next frame, which is both smaller and more
/// faithful than the pixels some other client's browser once drew.
pub fn load_text_boxes(state: &mut State, boxes: &[TextBoxExtra]) {
    boxes.iter().for_each(|extra| {
        let (bounds, transform) = anchor_top_left(extra.bounds, extra.transform.into());
        state.text_boxes.insert(
            TextBoxId(extra.id),
            TextBox {
                bounds,
                content: extra.content.clone(),
                style: extra.style.clone(),
                // The saved `bounds` came from wherever this file was written;
                // reshaping here is what makes them this build's own measure of
                // the same content, in the same face, and costs one layout.
                needs_layout: true,
                transform,
                is_dirty: true,
            },
        );
    });
}

/// A box's footprint and placement in the top-left-anchored convention,
/// converting it from the centered one if that is what the file holds.
///
/// Text boxes need this the most, because their `bounds` are recomputed on load
/// - `needs_layout` is always set - so a stale transform is not merely
/// mismatched, it moves the text half its own size across the page. Image boxes
/// keep whatever they were saved with and so stay self-consistent either way,
/// but are converted too, so that one rule holds for everything on the pages
/// and later code can rely on it.
///
/// The test for the old form is exact rather than a guess, and it is made on
/// `y`: an anchored rect's is written as a literal `-height` and a centered
/// one's as `-height / 2.0`, which agree only at zero height, where the
/// correction is zero anyway. `x` cannot answer it, because a centered or
/// right-flushed text box legitimately has a non-zero `x` of its own - that is
/// how it grows about its center or its right edge (see
/// [`pp_core::print::anchored_for`]) - and it would be indistinguishable from
/// the old convention.
pub fn anchor_top_left(bounds: Rect<f32>, transform: Matrix4<f32>) -> (Rect<f32>, Matrix4<f32>) {
    if bounds.y == -bounds.height {
        return (bounds, transform);
    }
    let anchored = pp_core::print::anchored(pp_core::measures::Dimensions {
        width: bounds.width,
        height: bounds.height,
    });
    // Move the local origin from the box's center to its top-left corner, and
    // push the placement out by the same amount so the box does not budge.
    let shift = Matrix4::from_translation(cgmath::Vector3::new(
        bounds.x - anchored.x,
        bounds.y - anchored.y,
        0.0,
    ));
    (anchored, transform * shift)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{load::Loadable, save::Saveable, SaveFile};
    use cgmath::Matrix4;
    use pp_core::{
        add_text_box::AddTextBoxCommand,
        edit_text_box::{EditTextBoxCommand, TextContents},
        Command,
    };

    fn png(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder;
        let mut bytes = Vec::new();
        let pixels = vec![32u8; (width * height * 4) as usize];
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&pixels, width, height, image::ExtendedColorType::Rgba8)
            .expect("encode");
        bytes
    }

    fn round_trip(state: &State) -> State {
        let bytes = state.save().expect("save").to_binary().expect("to_binary");
        let file = SaveFile::from_reader(std::io::Cursor::new(bytes)).expect("reopen");
        State::load(file).expect("load")
    }

    /// Types "Bulbasaur" into a new box, as the panel would.
    fn typed(state: &mut State, id: TextBoxId) -> TextStyle {
        AddTextBoxCommand::new(id, [5.0, -7.0]).execute(state).expect("add");
        let style = TextStyle { size_pt: 32.0, color: [0.0, 0.5, 0.0], ..TextStyle::default() };
        let after = TextContents {
            content: "Bulbasaur".to_string(),
            style: style.clone(),
            bounds: Rect { x: 0.0, y: -1.0, width: 4.0, height: 1.0 },
        };
        EditTextBoxCommand::new(id, &state.text_boxes[&id], after).execute(state).expect("type");
        style
    }

    #[test]
    fn a_text_box_survives_a_round_trip() {
        let mut state = State::with_cube();
        let id = TextBoxId(42);
        let style = typed(&mut state, id);
        let placed = state.text_boxes[&id].clone();

        let loaded = round_trip(&state);
        let restored = loaded.text_boxes.get(&id).expect("the box came back");
        assert_eq!(restored.content, "Bulbasaur");
        assert_eq!(restored.style, style);
        assert_eq!(restored.bounds, placed.bounds);
        assert_eq!(restored.transform, placed.transform);

        // The words are enough to draw it: nothing about the rendering was
        // saved, and nothing needed to be.
        assert!(restored.is_drawable());
        assert!(restored.needs_layout, "and it will be reshaped by this build's own faces");
    }

    /// The point of dropping the raster: a saved file no longer carries a
    /// bitmap of its own text.
    #[test]
    fn saving_embeds_no_pixels_for_text() {
        let baseline = round_trip(&State::default()).images.len();
        let mut state = State::default();
        typed(&mut state, TextBoxId(42));
        let loaded = round_trip(&state);
        assert_eq!(loaded.images.len(), baseline, "text should embed no images of its own");
    }

    /// A file written when text boxes still carried a raster must still open;
    /// the baked pixels are simply ignored.
    #[test]
    fn an_older_file_with_a_baked_raster_still_loads() {
        let extra: TextBoxExtra = serde_json::from_str(
            r#"{"id":7,"content":"hi","style":{"font_family":"Inter","size_pt":12.0,
                "color":[0.0,0.0,0.0],"line_spacing_cm":0.0},
                "bounds":{"x":-1.0,"y":-0.5,"width":2.0,"height":1.0},
                "transform":[[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]],
                "asset":123456,"image":0}"#,
        )
        .expect("an older extra still deserializes");
        assert_eq!(extra.asset, Some(123456));

        let mut state = State::default();
        load_text_boxes(&mut state, &[extra]);
        let restored = &state.text_boxes[&TextBoxId(7)];
        assert_eq!(restored.content, "hi");
        assert!(restored.is_drawable(), "and draws from the words, not the dead raster");
    }

    /// A box the user placed but never typed into is still part of the
    /// document, and must not be dropped just because it has no pixels.
    #[test]
    fn an_unrendered_text_box_still_saves() {
        let mut state = State::default();
        let id = TextBoxId(7);
        AddTextBoxCommand::new(id, [1.0, -1.0]).execute(&mut state).expect("add");

        let loaded = round_trip(&state);
        let restored = loaded.text_boxes.get(&id).expect("the box came back");
        assert_eq!(restored.content, "");
        assert!(!restored.is_drawable(), "an empty box has nothing to draw");
    }

    /// A file written when boxes were centered on the origin has to open with
    /// its text in the same place on the page, not half a box away from it.
    /// This matters more for text than for images: a text box's `bounds` are
    /// re-measured on load, so a transform left naming the center would place
    /// the freshly anchored footprint somewhere else entirely.
    #[test]
    fn a_centered_box_from_an_older_file_does_not_move() {
        let centered = TextBoxExtra {
            id: 9,
            content: "Bulbasaur".to_string(),
            style: TextStyle::default(),
            bounds: Rect { x: -2.0, y: -0.5, width: 4.0, height: 1.0 },
            transform: Matrix4::from_translation(cgmath::Vector3::new(5.0, -7.0, 0.0)).into(),
            asset: None,
            image: None,
        };

        let mut state = State::default();
        load_text_boxes(&mut state, &[centered.clone()]);
        let restored = &state.text_boxes[&TextBoxId(9)];

        // The footprint is in the new convention...
        assert_eq!(restored.bounds.x, 0.0);
        assert!((restored.bounds.y + restored.bounds.height).abs() < 1e-6);
        // ...and covers exactly the page it covered before, corner for corner.
        let was = TextBox {
            bounds: centered.bounds,
            transform: centered.transform.into(),
            ..TextBox::default()
        };
        for (before, after) in was.corners().iter().zip(restored.corners()) {
            assert!((before.x - after.x).abs() < 1e-5, "{before:?} vs {after:?}");
            assert!((before.y - after.y).abs() < 1e-5, "{before:?} vs {after:?}");
        }
    }

    /// A box saved by this build is already anchored, and must be left exactly
    /// as it is rather than shifted a second time.
    #[test]
    fn an_anchored_box_is_not_migrated_again() {
        let mut state = State::default();
        let id = TextBoxId(11);
        typed(&mut state, id);
        let placed = state.text_boxes[&id].clone();

        let loaded = round_trip(&state);
        let restored = &loaded.text_boxes[&id];
        assert_eq!(restored.bounds, placed.bounds);
        assert_eq!(restored.transform, placed.transform);
    }

    /// Files written before text boxes existed have no such extras, and must
    /// load rather than fail.
    #[test]
    fn a_file_without_text_extras_loads_fine() {
        let extras: crate::extra::RootExtras =
            serde_json::from_str(r#"{"papercraft":{}}"#).expect("no text_boxes key");
        assert!(extras.papercraft.expect("papercraft").text_boxes.is_none());
    }
}

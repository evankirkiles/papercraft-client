use std::collections::HashMap;

use pp_core::{measures::Rect, print::ImageBox, ImageAssetId, ImageBoxId, ImageId, State};
use serde::{Deserialize, Serialize};

/// A layout image's placement, stored in the save file's root extras.
///
/// The picture itself lives in the GLTF `images` array like any texture; this
/// only records where it sits and which of those entries it is. `asset` rides
/// along so a reopened document still recognizes a re-dropped file as one it
/// already has - see [`pp_core::ImageAssetId`].
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ImageBoxExtra {
    /// The box's own stable id.
    pub id: u64,
    /// The content id of the image it draws.
    pub asset: u64,
    /// Index into the GLTF `images` array.
    pub image: usize,
    /// The image's local footprint, anchored at its top-left corner. Files
    /// written before that convention stored it centered on the origin
    /// instead; see [`super::text_box::anchor_top_left`].
    pub bounds: Rect<f32>,
    /// Where the box sits on the pages (column-major).
    pub transform: [[f32; 4]; 4],
}

/// Reads the document's layout images, for storing in the save file.
///
/// `image_ids` is the mapping from the document's images to the indices they
/// were written at, built by the caller as it emitted them.
pub fn save_image_boxes(
    state: &State,
    image_ids: &HashMap<ImageId, gltf_json::Index<gltf_json::Image>>,
) -> Vec<ImageBoxExtra> {
    state
        .image_boxes
        .iter()
        .filter_map(|(id, image_box)| {
            // A box whose image didn't make it into the file has nothing to
            // point at, so it is dropped rather than written dangling.
            let image = image_ids.get(state.image_assets.get(&image_box.image)?)?;
            Some(ImageBoxExtra {
                id: id.0,
                asset: image_box.image.0,
                image: image.value(),
                bounds: image_box.bounds,
                transform: image_box.transform.into(),
            })
        })
        .collect()
}

/// Restores the layout images onto a freshly loaded document.
///
/// `image_ids` maps GLTF image indices to where they landed in the state, in
/// the order they were read.
pub fn load_image_boxes(state: &mut State, boxes: &[ImageBoxExtra], image_ids: &[ImageId]) {
    boxes.iter().for_each(|extra| {
        let Some(image_id) = image_ids.get(extra.image) else { return };
        let asset = ImageAssetId(extra.asset);
        // Re-register the asset, so dropping the same file into a reopened
        // document reuses this image instead of embedding a second copy.
        state.image_assets.insert(asset, *image_id);
        let (bounds, transform) =
            super::text_box::anchor_top_left(extra.bounds, extra.transform.into());
        state.image_boxes.insert(
            ImageBoxId(extra.id),
            ImageBox { bounds, image: asset, transform, is_dirty: true },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{load::Loadable, save::Saveable, SaveFile};
    use pp_core::{measures::Dimensions, Command};

    fn png(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder;
        let mut bytes = Vec::new();
        let pixels = vec![128u8; (width * height * 4) as usize];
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

    /// A document with an image in it has to come back with the picture
    /// embedded and the box still where the user left it.
    #[test]
    fn an_image_box_survives_a_round_trip() {
        let mut state = State::with_cube();
        let command = pp_core::add_image_box::AddImageBoxCommand::new(
            ImageBoxId(42),
            &png(6, 9),
            Dimensions { width: 3.0, height: 4.5 },
            [5.0, -7.0],
        );
        command.execute(&mut state).expect("add");
        let placed = state.image_boxes[&ImageBoxId(42)].clone();

        let loaded = round_trip(&state);
        let restored = loaded.image_boxes.get(&ImageBoxId(42)).expect("the box came back");
        assert_eq!(restored.bounds, placed.bounds);
        assert_eq!(restored.transform, placed.transform);
        assert_eq!(restored.image, command.asset, "the asset id has to survive too");

        // ...and it resolves to real pixels, not a placeholder
        let image = loaded.image_for_asset(command.asset).expect("the image is embedded");
        assert_eq!((image.width, image.height), (6, 9));
    }

    /// Undo deliberately keeps an image's pixels in memory for the session.
    /// Saving must not carry that leftover into the file.
    #[test]
    fn an_undone_image_is_not_written_to_the_file() {
        let mut state = State::default();
        let command = pp_core::add_image_box::AddImageBoxCommand::new(
            ImageBoxId(1),
            &png(4, 4),
            Dimensions { width: 1.0, height: 1.0 },
            [1.0, -1.0],
        );
        command.execute(&mut state).expect("add");
        command.rollback(&mut state).expect("undo");
        assert!(state.image_for_asset(command.asset).is_some(), "test premise: still in memory");

        let loaded = round_trip(&state);
        assert!(loaded.image_boxes.is_empty());
        assert!(loaded.image_for_asset(command.asset).is_none(), "the file shouldn't carry it");
    }

    /// Files written before layout images existed have no such extras at all,
    /// and must load rather than fail.
    #[test]
    fn a_file_without_image_extras_loads_fine() {
        let extras: crate::extra::RootExtras =
            serde_json::from_str(r#"{"papercraft":{}}"#).expect("no image_boxes key");
        assert!(extras.papercraft.expect("papercraft").image_boxes.is_none());
    }
}

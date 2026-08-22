use base64::Engine;
use cgmath::Matrix4;
use serde::{Deserialize, Serialize};

use crate::{material::Image, measures::Rect, print::ImageBox, ImageAssetId, ImageBoxId};

use super::{Command, CommandError};

/// Places an uploaded image onto the pages.
///
/// The encoded file rides along inside the command, because this is also how a
/// server or a peer first learns the picture exists - they replay commands
/// against their own `State` and have nowhere else to fetch it from. It is
/// base64 rather than a `Vec<u8>` because the wire format is JSON, where a byte
/// vector serializes as an array of decimal numbers and roughly quadruples.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AddImageBoxCommand {
    pub id: ImageBoxId,
    pub asset: ImageAssetId,
    /// The encoded image file (PNG / JPEG), base64-encoded.
    pub encoded: String,
    pub bounds: Rect<f32>,
    pub transform: Matrix4<f32>,
}

impl AddImageBoxCommand {
    /// Builds the command for dropping `bytes` with its center at `center`,
    /// sized `size` centimeters.
    pub fn new(
        id: ImageBoxId,
        bytes: &[u8],
        size: crate::measures::Dimensions<f32>,
        center: [f32; 2],
    ) -> Self {
        let asset = ImageAssetId::of(bytes);
        let image_box = ImageBox::new(asset, size, center);
        Self {
            id,
            asset,
            encoded: base64::engine::general_purpose::STANDARD.encode(bytes),
            bounds: image_box.bounds,
            transform: image_box.transform,
        }
    }

    fn decode(&self) -> Result<Image, CommandError> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&self.encoded)
            .map_err(|_| CommandError::Unknown)?;
        Image::decode(&bytes, format!("Image {:016x}", self.asset.0)).ok_or(CommandError::Unknown)
    }
}

impl Command for AddImageBoxCommand {
    fn execute(&self, state: &mut crate::State) -> Result<(), CommandError> {
        // Only pay for the decode the first time this picture shows up. A redo,
        // or a second box onto the same file, finds the pixels already there.
        if !state.image_assets.contains_key(&self.asset) {
            let image = self.decode()?;
            state.insert_image_asset(self.asset, || image);
        }
        state.image_boxes.insert(
            self.id,
            ImageBox {
                bounds: self.bounds,
                image: self.asset,
                transform: self.transform,
                is_dirty: true,
            },
        );
        Ok(())
    }

    fn rollback(&self, state: &mut crate::State) -> Result<(), CommandError> {
        // Only the box goes. The decoded pixels stay in `state.images` for the
        // rest of the session, so redoing this - or dropping the same file again
        // - never has to decode twice. They cost nothing on disk either: `save`
        // walks the image boxes, so an image no box refers to isn't written out.
        state.image_boxes.remove(&self.id);
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{measures::Dimensions, State};

    /// A `width` x `height` opaque white PNG, as a dropped file's bytes.
    pub(crate) fn png(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder;
        let mut bytes = Vec::new();
        let pixels = vec![255u8; (width * height * 4) as usize];
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&pixels, width, height, image::ExtendedColorType::Rgba8)
            .expect("encode");
        bytes
    }

    pub(crate) fn drop_at(bytes: &[u8], id: u64, center: [f32; 2]) -> AddImageBoxCommand {
        AddImageBoxCommand::new(
            ImageBoxId(id),
            bytes,
            Dimensions { width: 4.0, height: 6.0 },
            center,
        )
    }

    /// The promise that undo doesn't throw the pixels away. Redo has to work
    /// off what's already in memory - which is proved here by emptying the
    /// command's payload before replaying it.
    #[test]
    fn undoing_a_drop_keeps_the_image_in_memory() {
        let mut state = State::default();
        let images_before = state.images.len();
        let command = drop_at(&png(8, 12), 1, [3.0, -4.0]);

        command.execute(&mut state).expect("execute");
        assert_eq!(state.image_boxes.len(), 1);
        assert_eq!(state.images.len(), images_before + 1);

        command.rollback(&mut state).expect("rollback");
        assert!(state.image_boxes.is_empty(), "the box should be gone");
        assert_eq!(state.images.len(), images_before + 1, "...but not the pixels");
        assert!(state.image_for_asset(command.asset).is_some());

        // A redo that cannot possibly decode anything still restores the box
        let redo = AddImageBoxCommand { encoded: String::new(), ..command.clone() };
        redo.execute(&mut state).expect("redo");
        assert_eq!(state.image_boxes.len(), 1);
        let restored = &state.image_boxes[&command.id];
        assert_eq!(restored.image, command.asset);
        assert_eq!(restored.transform, command.transform);
    }

    #[test]
    fn dropping_the_same_file_twice_shares_one_image() {
        let mut state = State::default();
        let images_before = state.images.len();
        let bytes = png(4, 4);

        drop_at(&bytes, 1, [1.0, -1.0]).execute(&mut state).expect("first");
        drop_at(&bytes, 2, [5.0, -5.0]).execute(&mut state).expect("second");

        assert_eq!(state.image_boxes.len(), 2, "two boxes");
        assert_eq!(state.images.len(), images_before + 1, "sharing one image");
        assert_eq!(state.image_assets.len(), 1);
    }

    /// Bytes that aren't an image must fail rather than placing an empty box.
    #[test]
    fn a_file_that_isnt_an_image_is_refused() {
        let mut state = State::default();
        let command = drop_at(b"not a png", 1, [0.0, 0.0]);
        assert!(command.execute(&mut state).is_err());
        assert!(state.image_boxes.is_empty());
        assert!(state.image_assets.is_empty());
    }
}

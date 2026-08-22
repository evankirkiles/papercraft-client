#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Format {
    /// Red only.
    R8,
    /// Red, green.
    R8G8,
    /// Red, green, blue.
    R8G8B8,
    /// Red, green, blue, alpha.
    R8G8B8A8,
    /// Red only (16 bits).
    R16,
    /// Red, green (16 bits).
    R16G16,
    /// Red, green, blue (16 bits).
    R16G16B16,
    /// Red, green, blue, alpha (16 bits).
    R16G16B16A16,
    /// Red, green, blue (32 bits float)
    R32G32B32FLOAT,
    /// Red, green, blue, alpha (32 bits float)
    R32G32B32A32FLOAT,
}

#[derive(Debug)]
pub struct Image {
    pub label: String,
    /// The image pixel data (8 bits per channel).
    pub pixels: Vec<u8>,
    /// The image width in pixels.
    pub width: u32,
    /// The image height in pixels.
    pub height: u32,
    /// The image pixel data format.
    pub format: Format,
}

impl Image {
    /// Decodes an encoded image file (PNG / JPEG) into RGBA8 pixels.
    ///
    /// Everything upstream of the GPU works in one format, so this normalizes
    /// rather than preserving the source's channel layout. Returns `None` if the
    /// bytes aren't an image we can read.
    pub fn decode(bytes: &[u8], label: String) -> Option<Self> {
        let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
        let (width, height) = rgba.dimensions();
        Some(Self { label, pixels: rgba.into_raw(), width, height, format: Format::R8G8B8A8 })
    }
}

impl Default for Image {
    fn default() -> Self {
        Self {
            label: "default".to_string(),
            pixels: vec![255u8, 255u8, 255u8, 255u8],
            format: Format::R8G8B8A8,
            width: 1,
            height: 1,
        }
    }
}

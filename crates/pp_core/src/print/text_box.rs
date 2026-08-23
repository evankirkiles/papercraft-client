use cgmath::{EuclideanSpace, Matrix4, SquareMatrix, Transform};
use serde::{Deserialize, Serialize};
use tsify::Tsify;

use crate::{bounds::Aabb3, measures::Rect};

/// How a [`TextBox`]'s glyphs are drawn.
///
/// Deliberately the same small set of knobs Pepakura exposes - a font, a size,
/// a color, and the leading between lines. Its `.pdo` text records carry
/// nothing else: no bold, italic, alignment, or per-line styling, so there is
/// nothing here for an import to drop on the floor.
#[derive(Debug, Clone, PartialEq, Tsify, Serialize, Deserialize)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct TextStyle {
    /// The family name, which must be one the client has a face for. Matching
    /// is by name so a document opened elsewhere asks for the same font rather
    /// than carrying it.
    pub font_family: String,
    /// The em size in points, the unit Pepakura and every font UI uses.
    pub size_pt: f32,
    /// sRGB, the space a color picker hands back, and what the renderer decodes
    /// on its way to the GPU.
    pub color: [f32; 3],
    /// Extra leading between lines, in centimeters, on top of the font's own
    /// line height.
    pub line_spacing_cm: f32,
}

/// The face a new text box is drawn in. Must name one of the bundled fonts.
pub const DEFAULT_FONT_FAMILY: &str = "Inter";
/// The size a new text box is drawn at, matching Pepakura's own default.
pub const DEFAULT_SIZE_PT: f32 = 12.0;

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_family: DEFAULT_FONT_FAMILY.to_string(),
            size_pt: DEFAULT_SIZE_PT,
            color: [0.0, 0.0, 0.0],
            line_spacing_cm: 0.0,
        }
    }
}

/// A run of text the user placed on the pages, drawn over the unfolded pieces
/// and printed along with them.
///
/// Geometry follows [`ImageBox`](super::ImageBox) exactly: `bounds` is the
/// footprint centered on the origin and `transform` is where it ended up, so
/// translate / rotate / scale are one delta multiplied in and all pivot about
/// the box's center.
///
/// `content` and `style` are the source of truth, and the only things stored:
/// the glyphs are shaped by `pp_text` and drawn out of the renderer's shared
/// glyph atlas, so there are no pixels to keep here, to save, or to send to a
/// peer. `bounds` is the one derived value that is stored, because the page
/// grid is fitted against it and nothing in this crate can measure a string.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextBox {
    /// The text's footprint in centimeters *before* `transform`, centered on
    /// the origin. Measured from the rendered glyphs, so it follows the content
    /// rather than clipping it - the box is auto-sized, exactly as Pepakura's is.
    pub bounds: Rect<f32>,
    /// The text itself. Lines are separated by `\n`; there is no soft wrapping,
    /// matching Pepakura, where a text record stores an explicit array of lines.
    pub content: String,
    /// How the glyphs are drawn.
    pub style: TextStyle,
    /// Whether this box's glyphs need reshaping, because its content or style
    /// changed - or because the face its family names has only just been
    /// loaded, and it was laid out against a fallback until now.
    ///
    /// Not serialized: a box arriving from a save file or a peer has never been
    /// shaped *here*, whatever was true where it was written, so it starts out
    /// needing layout. See [`pp_text::TextSystem::layout`], which clears it.
    #[serde(skip, default = "crate::print::image_box::dirty")]
    pub needs_layout: bool,

    /// Where this box sits on the pages.
    pub transform: Matrix4<f32>,

    /// Whether this box's GPU uniform is out of date. Also drives select-buffer
    /// invalidation, since moving text changes what a click would hit.
    #[serde(skip, default = "crate::print::image_box::dirty")]
    pub is_dirty: bool,
}

impl TextBox {
    /// An empty box in the default style, with its center at `center`.
    ///
    /// It has no footprint and no raster yet: both arrive from
    /// [`Self::set_rendered`] once the client has measured and drawn the text.
    pub fn new(center: [f32; 2]) -> Self {
        Self {
            bounds: Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 },
            content: String::new(),
            style: TextStyle::default(),
            needs_layout: true,
            transform: Matrix4::from_translation(cgmath::Vector3::new(center[0], center[1], 0.0)),
            is_dirty: true,
        }
    }

    /// Applies a delta on top of this box's placement.
    pub fn transform_by(&mut self, delta: Matrix4<f32>) {
        self.transform = delta * self.transform;
        self.is_dirty = true;
    }

    /// The box's four corners in world space, in the winding
    /// top-left, bottom-left, top-right, bottom-right.
    pub fn corners(&self) -> [cgmath::Point3<f32>; 4] {
        let Rect { x, y, width, height } = self.bounds;
        [[x, y], [x, y + height], [x + width, y], [x + width, y + height]]
            .map(|[x, y]| self.transform.transform_point(cgmath::Point3::new(x, y, 0.0)))
    }

    /// The box's world-space bounding box, which is what the page grid is
    /// fitted against.
    pub fn world_aabb(&self) -> Aabb3 {
        let mut aabb = Aabb3::EMPTY;
        self.corners().iter().for_each(|corner| aabb.extend(corner.to_vec()));
        aabb
    }

    /// The center of the box in world space, i.e. the point rotation and
    /// scaling turn about.
    pub fn center(&self) -> cgmath::Point3<f32> {
        self.transform.transform_point(cgmath::Point3::new(
            self.bounds.x + self.bounds.width / 2.0,
            self.bounds.y + self.bounds.height / 2.0,
            0.0,
        ))
    }

    /// Whether this box has anything to draw.
    ///
    /// A box with no words has no glyphs; one that has never been shaped has no
    /// footprint yet, and is skipped this frame rather than drawn as a
    /// zero-area quad. Both are ordinary states, not errors - a box is created
    /// empty and stays that way until something is typed into it.
    pub fn is_drawable(&self) -> bool {
        !self.content.trim().is_empty() && self.bounds.width > 0.0 && self.bounds.height > 0.0
    }
}

impl Default for TextBox {
    fn default() -> Self {
        Self {
            bounds: Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 },
            content: String::new(),
            style: TextStyle::default(),
            needs_layout: true,
            transform: Matrix4::identity(),
            is_dirty: true,
        }
    }
}

use cgmath::{EuclideanSpace, Matrix4, SquareMatrix, Transform};
use serde::{Deserialize, Serialize};
use tsify::Tsify;

use crate::{bounds::Aabb3, measures::Rect};

/// Which edge of its box a line of text is flushed to.
///
/// No `Justified`: cosmic-text can do it, but it has no `.pdo` equivalent and it
/// stretches a line to the box width, which an auto-sized box does not have
/// until it has been measured.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Tsify, Serialize, Deserialize)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TextAlign {
    /// How far along its own width a box's local origin sits: at the left edge,
    /// halfway across, or at the right edge.
    ///
    /// This is what makes a box grow the way its alignment implies. `bounds` is
    /// re-measured on every keystroke while `transform` stays put, so whichever
    /// point of the box the local origin sits on is the point that does not
    /// move as text is typed. Left-flushed text should keep its left edge, so
    /// the origin is that edge; centered text should keep its center, and
    /// right-flushed text its right edge. See [`anchored_for`].
    pub fn anchor_fraction(self) -> f32 {
        match self {
            Self::Left => 0.0,
            Self::Center => 0.5,
            Self::Right => 1.0,
        }
    }
}

/// A footprint of `size` anchored at the top of the edge `align` flushes to.
///
/// The text counterpart of [`super::image_box::anchored`], which every placed
/// box's `bounds` follows: the local origin is a point on the box's top edge,
/// `transform` names where that point sits on the pages, and the box hangs
/// below it. Which point along that edge is what differs, and it is
/// [`TextAlign::anchor_fraction`]'s answer - so a centered box widens equally
/// either side of its center, and a right-flushed one grows leftward from its
/// right edge, instead of both spilling rightward off a fixed left corner.
pub fn anchored_for(size: crate::measures::Dimensions<f32>, align: TextAlign) -> Rect<f32> {
    Rect {
        x: -size.width * align.anchor_fraction(),
        y: -size.height,
        width: size.width,
        height: size.height,
    }
}

/// How a [`TextBox`]'s glyphs are drawn, and how they are arranged in the box.
///
/// Mostly the small set of knobs Pepakura exposes - a font, a size, a color, and
/// the leading between lines - since its `.pdo` text records carry nothing else,
/// and so there is nothing there for an import to drop on the floor. The last
/// two, [`Self::align`] and [`Self::wrap_width_cm`], have no `.pdo` counterpart
/// and are simply lost on export, the way any editor's own layout would be.
///
/// Layout, not just paint: these are the fields
/// [`pp_text::TextSystem::layout`] shapes against, so changing any of them
/// re-measures the box.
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
    /// Which edge of the box the lines are flushed to.
    ///
    /// Defaulted for deserialization, so a `.pp` written before alignment
    /// existed still opens - and opens looking the way it did.
    #[serde(default)]
    pub align: TextAlign,
    /// The width lines wrap at, in centimeters, or `None` for a box that sizes
    /// itself.
    ///
    /// `None` is the box you get from a click: it is exactly as wide as its
    /// longest line and breaks only where a `\n` was typed. `Some(w)` is the box
    /// you get from a drag: it stays `w` wide however much is typed into it, and
    /// soft-wraps between words to fit. Either way the height follows the text,
    /// so nothing is ever clipped.
    #[serde(default)]
    pub wrap_width_cm: Option<f32>,
}

/// The face a new text box is drawn in. Must name one of the bundled fonts.
pub const DEFAULT_FONT_FAMILY: &str = "Inter";

/// The size a new text box is drawn at, matching Pepakura's own default.
pub const DEFAULT_SIZE_PT: f32 = 12.0;

/// Every family the app ships a face for, as [`TextStyle::font_family`] spells
/// it, with [`DEFAULT_FONT_FAMILY`] first.
///
/// Mirrors `FONTS` in `packages/editor/src/fonts/index.ts`, which is where the
/// files themselves are declared; a family added there has to be added here for
/// an import to keep it. Kept in this crate rather than `pp_text` because it is
/// a fact about the *document* - which names its font by family and so may only
/// name one that travels with the app - and because the importer needs it
/// without linking a shaper.
pub const FONT_FAMILIES: &[&str] = &["Inter", "Lora", "JetBrains Mono", "Bebas Neue"];

/// The family to store for a font named somewhere else, which is
/// [`DEFAULT_FONT_FAMILY`] unless we ship the face.
///
/// A `.pdo` names a bare Windows family - `Berlin Sans FB`, say - that this app
/// has no file for and no way to fetch. Keeping the name would leave the box
/// asking forever for a face that never arrives, drawn in the fallback while
/// the style menu shows a font that is not the one on screen. Substituting up
/// front makes the stored style honest about what is actually being drawn.
/// Matching ignores case, since that is the only way the same family gets
/// spelled differently across platforms.
pub fn resolve_font_family(name: &str) -> &'static str {
    FONT_FAMILIES
        .iter()
        .find(|family| family.eq_ignore_ascii_case(name))
        .copied()
        .unwrap_or(DEFAULT_FONT_FAMILY)
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_family: DEFAULT_FONT_FAMILY.to_string(),
            size_pt: DEFAULT_SIZE_PT,
            color: [0.0, 0.0, 0.0],
            line_spacing_cm: 0.0,
            align: TextAlign::default(),
            wrap_width_cm: None,
        }
    }
}

/// A run of text the user placed on the pages, drawn over the unfolded pieces
/// and printed along with them.
///
/// Geometry follows [`ImageBox`](super::ImageBox) exactly: `bounds` is the
/// footprint, anchored at its top-left, and `transform` is where it ended up, so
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
    /// The text's footprint in centimeters *before* `transform`, anchored at
    /// its top-left corner (see [`super::image_box::anchored`]). Measured from
    /// the rendered glyphs, so it follows the content rather than clipping it.
    ///
    /// The anchoring is what makes a box reflow sanely: `transform` names the
    /// top-left corner, so a box that gains a line grows *downward* from where
    /// it was drawn, instead of expanding in both directions about a center
    /// that moves as you type. The width behaves the same way against
    /// [`TextStyle::align`].
    pub bounds: Rect<f32>,
    /// The text itself. Lines are separated by `\n`. Whether it *also* soft-wraps
    /// is [`TextStyle::wrap_width_cm`]'s business; the content stores only the
    /// breaks the user typed, so rewrapping is never destructive.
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
    /// An empty box in the default style, with its top-left corner at `anchor`.
    ///
    /// An anchor rather than a center because a new box has no size to be
    /// centered *about*: it is a corner the user clicked, and the first thing
    /// typed into it grows right and down from there. Its footprint arrives
    /// from [`pp_text::TextSystem::layout`], which measures the shaped glyphs.
    pub fn new(anchor: [f32; 2]) -> Self {
        Self::styled(anchor, TextStyle::default())
    }

    /// An empty box at `anchor` in `style`, which is how a box drawn to a width
    /// is born - the drawn width rides in on
    /// [`TextStyle::wrap_width_cm`].
    pub fn styled(anchor: [f32; 2], style: TextStyle) -> Self {
        Self {
            bounds: Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 },
            content: String::new(),
            style,
            needs_layout: true,
            transform: Matrix4::from_translation(cgmath::Vector3::new(anchor[0], anchor[1], 0.0)),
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
    /// Only a box that has never been shaped is skipped, because it has no
    /// footprint yet and would be a zero-area quad. An *empty* box still draws:
    /// it shows its placeholder (see [`Self::is_placeholder`]), which is what
    /// gives a box that has been placed but not yet typed into something to
    /// see, click and drag. That is an ordinary state, not an error - a box is
    /// created empty and stays that way until something is typed into it.
    pub fn is_drawable(&self) -> bool {
        self.bounds.width > 0.0 && self.bounds.height > 0.0
    }

    /// Whether this box is standing in for text that hasn't been typed yet.
    ///
    /// Such a box is laid out from placeholder words rather than its own - see
    /// `pp_text::PLACEHOLDER` - so it has a footprint and can be selected and
    /// moved like any other. The renderer draws that greyed out and inside a
    /// dashed frame, and leaves both off the printed page, so a box waiting for
    /// words never becomes ink.
    pub fn is_placeholder(&self) -> bool {
        self.content.trim().is_empty()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measures::Dimensions;

    /// The point that stays put as a box is typed into is the one its
    /// alignment flushes to. Left keeps its left edge, which is the top-left
    /// corner every other placed box is anchored at; the other two do not.
    #[test]
    fn a_box_is_anchored_on_the_edge_it_is_flushed_to() {
        let size = Dimensions { width: 4.0, height: 1.0 };
        let anchor_x = |align| anchored_for(size, align).x;

        assert_eq!(anchor_x(TextAlign::Left), 0.0, "the left edge sits on the anchor");
        assert_eq!(anchor_x(TextAlign::Center), -2.0, "the center does");
        assert_eq!(anchor_x(TextAlign::Right), -4.0, "the right edge does");
        // ...and every one of them hangs below the anchor, never above it.
        for align in [TextAlign::Left, TextAlign::Center, TextAlign::Right] {
            assert_eq!(anchored_for(size, align).y, -1.0);
        }
    }

    /// The property the anchoring exists for: growing a box leaves the point
    /// its alignment names exactly where it was. Typing into a centered box
    /// widens it equally either side of its center, and into a right-flushed
    /// one leftward from its right edge.
    #[test]
    fn growing_a_box_keeps_the_point_its_alignment_names() {
        let narrow = Dimensions { width: 2.0, height: 1.0 };
        let wide = Dimensions { width: 6.0, height: 1.0 };

        let center = |size, align| {
            let b: Rect<f32> = anchored_for(size, align);
            b.x + b.width / 2.0
        };
        assert_eq!(
            center(narrow, TextAlign::Center),
            center(wide, TextAlign::Center),
            "a centered box grows about its center"
        );
        let right = |size, align| {
            let b: Rect<f32> = anchored_for(size, align);
            b.x + b.width
        };
        assert_eq!(
            right(narrow, TextAlign::Right),
            right(wide, TextAlign::Right),
            "a right-flushed box keeps its right edge"
        );
        assert_eq!(
            anchored_for(narrow, TextAlign::Left).x,
            anchored_for(wide, TextAlign::Left).x,
            "and a left-flushed one keeps its left"
        );
    }

    /// An empty box is still drawn - as its placeholder - so that a box which
    /// has been placed but not typed into can be seen and clicked. What it is
    /// not is *measured*, until something lays it out.
    #[test]
    fn an_empty_box_shows_a_placeholder_once_it_has_been_measured() {
        let mut text_box = TextBox::new([0.0, 0.0]);
        assert!(text_box.is_placeholder());
        assert!(!text_box.is_drawable(), "nothing has measured it yet");

        text_box.bounds = anchored_for(Dimensions { width: 1.0, height: 0.4 }, TextAlign::Left);
        assert!(text_box.is_drawable(), "a measured empty box draws its placeholder");

        text_box.content = "hi".to_string();
        assert!(!text_box.is_placeholder(), "and gives way to real words");
    }

    /// Whitespace is not content: a box holding only spaces or newlines has
    /// nothing to show, and would otherwise be an invisible, unclickable box.
    #[test]
    fn whitespace_alone_still_counts_as_empty() {
        let mut text_box = TextBox::new([0.0, 0.0]);
        text_box.content = " \n\t".to_string();
        assert!(text_box.is_placeholder());
    }
}

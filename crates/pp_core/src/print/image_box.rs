use cgmath::{EuclideanSpace, Matrix4, SquareMatrix, Transform};
use serde::{Deserialize, Serialize};

use crate::{bounds::Aabb3, measures::Rect, ImageAssetId};

/// An image the user dropped onto the pages, drawn over the unfolded pieces and
/// printed along with them.
///
/// Geometry is split the same way a [`Piece`](crate::mesh::piece::Piece)'s is:
/// `bounds` is the picture's own footprint and `transform` is where it ended up.
/// Keeping placement entirely in the affine means translate / rotate / scale are
/// all just another delta multiplied in, and rotation and scaling happen about
/// the image's center for free - [`Self::center`] derives that from `bounds`,
/// so it costs nothing that the rect is not centered on the origin itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageBox {
    /// The image's footprint in centimeters *before* `transform`, anchored at
    /// its own top-left corner: `x` is 0 and `y` is `-height`, so the local
    /// origin is the corner `transform` places. Its aspect ratio is the source
    /// image's. See [`crate::print::TextBox::bounds`], which shares the
    /// convention and is where it earns its keep.
    pub bounds: Rect<f32>,
    /// The image being drawn, by content id. Resolved through
    /// [`State::image_for_asset`](crate::State::image_for_asset).
    pub image: ImageAssetId,
    /// Where this box sits on the pages.
    pub transform: Matrix4<f32>,

    /// Whether this box's GPU uniform is out of date. Also drives select-buffer
    /// invalidation, since moving an image changes what a click would hit.
    #[serde(skip, default = "crate::print::image_box::dirty")]
    pub is_dirty: bool,
}

pub(crate) fn dirty() -> bool {
    true
}

/// A footprint of `size` anchored at its own top-left corner.
///
/// The convention every placed box's `bounds` follows: the local origin is the
/// box's top-left, so `transform` names that corner and the box grows right and
/// down from it. Text is why it exists - a box that reflows has to keep the
/// corner the user drew put, rather than expanding in every direction at once -
/// and images share it so there is one rule rather than two.
pub fn anchored(size: crate::measures::Dimensions<f32>) -> Rect<f32> {
    Rect { x: 0.0, y: -size.height, width: size.width, height: size.height }
}

impl ImageBox {
    /// A box holding `image` at its natural `size` (in centimeters), placed with
    /// its center at `center`.
    ///
    /// Still stated as a center, because an image dropped on the page belongs
    /// under the cursor rather than hanging off it; the top-left anchoring is
    /// internal, and the translation carries the half-size that reconciles the
    /// two.
    pub fn new(
        image: ImageAssetId,
        size: crate::measures::Dimensions<f32>,
        center: [f32; 2],
    ) -> Self {
        Self {
            bounds: anchored(size),
            image,
            transform: Matrix4::from_translation(cgmath::Vector3::new(
                center[0] - size.width / 2.0,
                center[1] + size.height / 2.0,
                0.0,
            )),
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
    ///
    /// Rotation is why this exists rather than a transformed `Rect`: once a box
    /// is turned, no axis-aligned rect describes it any more.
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
}

impl Default for ImageBox {
    fn default() -> Self {
        Self {
            bounds: Rect { x: 0.0, y: -1.0, width: 1.0, height: 1.0 },
            image: ImageAssetId(0),
            transform: Matrix4::identity(),
            is_dirty: true,
        }
    }
}

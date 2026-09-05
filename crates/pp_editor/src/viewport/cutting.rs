use cgmath::{ElementWise, EuclideanSpace, Transform};
use pp_core::{id::FaceId, ImageBoxId, MeshId, TextBoxId};
use serde::{Deserialize, Serialize};

use super::{
    camera::{orthographic::OrthographicCamera, Camera},
    ViewportBounds,
};

/// A viewport for "cutting", meaning a 2D orthographic view of pieces, layout
/// elements like images / text, and pages.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct CuttingViewport {
    pub camera: OrthographicCamera,
}

impl CuttingViewport {
    /// Gets the center position of everything a transform gesture will move:
    /// the selected faces of the provided pieces, plus the provided images.
    ///
    /// Returns the center in world space and again in screen space, since
    /// rotating and scaling need both - one to pivot around, one to measure the
    /// mouse against.
    pub fn get_center(
        &self,
        state: &pp_core::State,
        bounds: &ViewportBounds,
        pieces: &[(MeshId, FaceId)],
        image_boxes: &[ImageBoxId],
        text_boxes: &[TextBoxId],
    ) -> Result<(cgmath::Point3<f32>, cgmath::Point2<f32>), ()> {
        let vert_pos: Vec<_> = pieces
            .iter()
            .copied()
            .filter_map(|(m_id, f_id)| {
                let mesh = &state.meshes[m_id];
                mesh.pieces.get(&f_id).map(|piece| {
                    mesh.iter_piece_faces_unfolded(f_id)
                        .map(move |face| ((m_id, face.f), piece.transform, face))
                })
            })
            .flatten()
            .filter(|(id, _, _)| state.selection.faces.contains(id))
            .flat_map(|((m_id, _), piece_affine, item)| {
                let mesh = &state.meshes[m_id];
                mesh.iter_face_loops(item.f).map(move |l| {
                    piece_affine.transform_point(
                        item.affine
                            .transform_point(cgmath::Point3::from_vec(mesh.vert_pos(mesh[l].v))),
                    )
                })
            })
            // An image is one object rather than a mesh of verts, so it weighs
            // in at its center - four corners would pull a mixed selection's
            // center towards whichever image happens to be biggest.
            .chain(
                image_boxes
                    .iter()
                    .filter_map(|id| state.image_boxes.get(id))
                    .map(|image_box| image_box.center()),
            )
            .chain(
                text_boxes
                    .iter()
                    .filter_map(|id| state.text_boxes.get(id))
                    .map(|text_box| text_box.center()),
            )
            .collect();
        let count = vert_pos.len();
        let vert_sum = vert_pos.into_iter().reduce(move |p_a, p_b| p_a.add_element_wise(p_b));
        let Some(vert_sum) = vert_sum else { return Err(()) };
        let center_pos_world = vert_sum / count as f32;

        // Now, get the screen coordinates  of the center to determine our rotation axis
        let view_proj = self.camera.view_proj(bounds.area.into());
        let center_pos_ndc = view_proj.transform_point(center_pos_world);
        let center_pos_screen =
            bounds.area.ndc(cgmath::Point2::new(center_pos_ndc.x, center_pos_ndc.y));
        Ok((center_pos_world, center_pos_screen))
    }

    /// Where a point on the screen lands on the Z=0 plane the pieces lie in.
    ///
    /// `pos` is in physical pixels within the whole canvas, matching
    /// `bounds.area`. This is the inverse of what [`Camera::view_proj`] does to
    /// a world point, spelled out rather than inverted numerically: the
    /// orthographic view is just a pan and a scale, so the mapping is exact.
    pub fn world_pos(
        &self,
        bounds: &ViewportBounds,
        pos: cgmath::Point2<f32>,
    ) -> cgmath::Point2<f32> {
        let ndc = bounds.area.to_ndc(pos);
        let aspect = bounds.area.width.max(1.0) / bounds.area.height.max(1.0);
        cgmath::Point2::new(
            self.camera.eye.x + ndc.x * aspect / self.camera.zoom,
            self.camera.eye.y + ndc.y / self.camera.zoom,
        )
    }

    /// Zooms while keeping the world point under `cursor_px` (physical pixels
    /// within the canvas, matching [`Self::world_pos`]) pinned to the cursor, so
    /// scrolling zooms toward wherever the cursor sits rather than the center.
    /// The world point under the cursor is captured, the zoom applied, then the
    /// camera panned by however far that point drifted.
    pub fn zoom_to_cursor(
        &mut self,
        delta: f32,
        fit_radius: f32,
        bounds: &ViewportBounds,
        cursor_px: cgmath::Point2<f32>,
    ) {
        let before = self.world_pos(bounds, cursor_px);
        self.camera.zoom(delta, fit_radius);
        let after = self.world_pos(bounds, cursor_px);
        self.camera.eye += before - after;
        self.camera.is_dirty = true;
    }
}

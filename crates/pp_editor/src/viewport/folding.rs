use cgmath::MetricSpace;
use serde::{Deserialize, Serialize};

use super::{camera::perspective::PerspectiveCamera, ViewportBounds};

/// A viewport for "folding", meaning a 3D perspective view of the finalized model.
/// Note that this view also supports rendering the 2D pieces from the "cutting" view
/// so we can tween between the folded / unfolded state.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct FoldingViewport {
    pub camera: PerspectiveCamera,
    /// View depth of the point grabbed by the pan drag in flight, if any. Held
    /// for the whole drag so the pan can't jump to another surface when the
    /// grabbed one passes behind something.
    #[serde(skip)]
    grab_depth: Option<f32>,
}

impl FoldingViewport {
    /// Pans by a cursor drag, keeping the point of the model that was under the
    /// cursor when the drag began pinned to it. A drag that began off the model
    /// tracks the plane of the orbit target instead.
    ///
    /// `from` and `to` are in physical pixels within the whole canvas, matching
    /// `bounds.area`.
    pub fn pan_drag(
        &mut self,
        state: &pp_core::State,
        bounds: &ViewportBounds,
        from: cgmath::Point2<f32>,
        to: cgmath::Point2<f32>,
    ) {
        let camera = &mut self.camera;
        let depth = *self.grab_depth.get_or_insert_with(|| {
            let aspect = bounds.area.width.max(1.0) / bounds.area.height.max(1.0);
            let (eye, dir) = camera.ray_through(bounds.area.to_ndc(from), aspect);
            state
                .raycast(eye, dir, camera.znear)
                .unwrap_or_else(|| camera.eye.distance(camera.target))
        });
        let delta = cgmath::Point2::new(to.x - from.x, to.y - from.y);
        camera.pan_grabbed(&delta, depth, bounds.area.height);
    }

    /// Lets go of the point held by [`Self::pan_drag`], so the next pan grabs
    /// afresh.
    pub fn end_pan_drag(&mut self) {
        self.grab_depth = None;
    }
}

#[cfg(test)]
mod tests {
    use cgmath::{InnerSpace, Point2, Point3, Transform};
    use pp_core::measures::Rect;

    use super::{super::camera::Camera, *};

    /// A viewport off the canvas origin, as when it's the right half of a split
    fn bounds() -> ViewportBounds {
        let area = Rect { x: 800.0, y: 40.0, width: 1000.0, height: 1400.0 };
        ViewportBounds { area, dpr: 2.0, is_dirty: false }
    }

    fn project(vp: &FoldingViewport, bounds: &ViewportBounds, p: Point3<f32>) -> Point2<f32> {
        let ndc = vp.camera.view_proj(bounds.area.into()).transform_point(p);
        bounds.area.ndc(Point2::new(ndc.x, ndc.y))
    }

    #[test]
    fn a_pan_drag_keeps_the_grabbed_point_under_the_cursor() {
        let state = pp_core::State::with_cube();
        let bounds = bounds();
        let mut vp = FoldingViewport::default();
        // Close in, so the surface is much nearer than the orbit target
        vp.camera.eye = (2.0, 1.6, 1.8).into();

        let mut cursor = Point2::new(1320.0, 700.0);
        let (eye, dir) = vp
            .camera
            .ray_through(bounds.area.to_ndc(cursor), bounds.area.width / bounds.area.height);
        let depth = state.raycast(eye, dir, 0.0).expect("cursor should start on the cube");
        assert!((depth - eye.distance(vp.camera.target)).abs() > 0.1);
        let grabbed = eye + dir * depth;

        // Far enough to drag the cube's silhouette past other surfaces
        for step in [(35.0, -20.0), (-160.0, 90.0), (300.0, 240.0)] {
            let to = Point2::new(cursor.x + step.0, cursor.y + step.1);
            vp.pan_drag(&state, &bounds, cursor, to);
            cursor = to;
            let at = project(&vp, &bounds, grabbed);
            assert!(at.distance(cursor) < 0.1, "grabbed point at {at:?}, cursor at {cursor:?}");
        }
    }

    #[test]
    fn a_pan_drag_off_the_model_tracks_the_target() {
        let state = pp_core::State::default();
        let bounds = bounds();
        let mut vp = FoldingViewport::default();
        let target = vp.camera.target;
        let before = project(&vp, &bounds, target);
        vp.pan_drag(&state, &bounds, Point2::new(900.0, 100.0), Point2::new(960.0, 70.0));
        let after = project(&vp, &bounds, target);
        assert!((after - before - cgmath::Vector2::new(60.0, -30.0)).magnitude2() < 0.01);
    }
}

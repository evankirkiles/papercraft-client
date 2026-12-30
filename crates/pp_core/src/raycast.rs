use cgmath::{EuclideanSpace, InnerSpace, Point3, Transform, Vector3};

use crate::{
    id::{FaceId, Id},
    State,
};

impl State {
    /// The nearest point where a world-space ray meets the folded model, as a
    /// multiple of `dir` from `origin`, or `None` if it misses.
    ///
    /// Hits closer than `min_t` are ignored, so a camera can skip whatever its
    /// near plane clips. Faces count from both sides, matching the folding
    /// viewport, which draws them unculled.
    pub fn raycast(&self, origin: Point3<f32>, dir: Vector3<f32>, min_t: f32) -> Option<f32> {
        self.meshes
            .values()
            .flat_map(|mesh| {
                mesh.faces.indices().filter_map(move |f_id| {
                    let mut corners = mesh
                        .iter_face_loops(FaceId::from_usize(f_id))
                        .map(|l| Point3::from_vec(mesh.vert_pos(mesh[l].v)))
                        .map(|p| mesh.transform.transform_point(p));
                    let tri = [corners.next()?, corners.next()?, corners.next()?];
                    ray_triangle(origin, dir, tri)
                })
            })
            .filter(|t| *t >= min_t)
            .min_by(f32::total_cmp)
    }
}

/// Möller-Trumbore intersection, returning the hit as a multiple of `dir`.
fn ray_triangle(origin: Point3<f32>, dir: Vector3<f32>, tri: [Point3<f32>; 3]) -> Option<f32> {
    let (ab, ac) = (tri[1] - tri[0], tri[2] - tri[0]);
    let p = dir.cross(ac);
    let det = ab.dot(p);
    // Edge-on or degenerate
    if det == 0.0 {
        return None;
    }
    let s = origin - tri[0];
    let u = s.dot(p) / det;
    let q = s.cross(ab);
    let v = dir.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then(|| ac.dot(q) / det)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_the_nearest_face_of_a_transformed_cube() {
        let mut state = State::with_cube();
        let offset = Vector3::new(5.0, 0.0, 0.0);
        for mesh in state.meshes.values_mut() {
            mesh.transform = cgmath::Matrix4::from_translation(offset) * mesh.transform;
        }
        let bounds = state.world_bounds();
        // Off-center, to stay clear of the diagonal between a side's triangles
        let c = bounds.center() + Vector3::new(0.0, 0.1, 0.23);
        let origin = Point3::new(bounds.max.x + 3.0, c.y, c.z);
        let dir = -Vector3::unit_x();

        let near = state.raycast(origin, dir, 0.0).unwrap();
        assert!((near - 3.0).abs() < 1e-4, "near side at {near}");
        // Past the near side, the ray sees the back of the far one
        let far = state.raycast(origin, dir, 3.1).unwrap();
        assert!((far - 3.0 - bounds.size().x).abs() < 1e-4, "far side at {far}");

        assert!(state.raycast(origin, -dir, 0.0).is_none(), "nothing behind the ray");
        assert!(state.raycast(origin + Vector3::unit_y() * 50.0, dir, 0.0).is_none());
    }
}

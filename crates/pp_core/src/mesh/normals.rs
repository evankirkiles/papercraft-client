//! Deriving the per-corner normals that make a model read as a solid.
//!
//! `Loop.no` is nominally authored data - a glTF can hand us one normal per
//! corner and we keep it. But most of what this editor opens carries no
//! smoothing information at all: a PDO gives every corner its own face's normal
//! (`pdo::import`), primitives leave the field at zero, and a glTF is free to
//! omit its NORMAL accessor. Shading any of those off the stored normals gives
//! a faceted model, or - for the zeros, which are a hole and not a fallback -
//! a black one.
//!
//! So when a mesh turns out to carry no smoothing of its own, this module
//! derives it from the geometry instead. A file that *does* carry smoothing is
//! left alone, apart from any individual corners it skipped.

use std::collections::HashSet;

use cgmath::{InnerSpace, Vector3};

use crate::id::{FaceId, LoopId, VertexId};

/// How far two adjacent faces may fold apart before they stop sharing a normal,
/// in radians.
///
/// This is the "auto smooth" angle: below it a corner averages across the fold
/// and reads as curvature, above it each face keeps its own normal and the fold
/// reads as an edge.
///
/// 60 degrees rather than the 30 a modeling tool would default to, because the
/// models here are low-poly by trade - a papercraft snake is a few hundred
/// facets standing in for a smooth animal, and its neighbouring faces routinely
/// meet at 30 or 40 degrees while still being meant to read as one curve. It
/// stays well clear of the 90 degrees at a box corner, which has to stay hard.
const SMOOTH_ANGLE_THRESHOLD: f32 = std::f32::consts::FRAC_PI_3;

/// Below this squared magnitude a normal counts as absent rather than authored.
const MISSING_NORMAL_EPSILON: f32 = 1e-12;

/// How far a corner normal must sit off its own face's normal to count as
/// carrying smoothing. Generous, since anything this close shades identically
/// to the flat face anyway.
const FLAT_NORMAL_DOT: f32 = 0.9999;

impl super::Mesh {
    /// Derives the per-corner normals the source geometry did not describe.
    ///
    /// If the mesh carries no smoothing at all - every corner either zeroed or
    /// pointing straight along its own face - every corner is rederived from
    /// the geometry. Otherwise the file is taken at its word and only the
    /// corners it left empty are filled in.
    ///
    /// Call this once after building a mesh, so nothing reaches the renderer
    /// shaded off a normal that was never really about shading.
    pub fn recalculate_loop_normals(&mut self) {
        let rederive_all = !self.has_authored_smoothing();
        // Collected first because computing one corner's normal reads the faces
        // all around it, and half-written normals would make the result depend
        // on loop order.
        let updates: Vec<(LoopId, [f32; 3])> = self
            .iter_loops()
            .filter(|l| rederive_all || self.normal_is_missing(*l))
            .map(|l| (l, self.smooth_loop_normal(l)))
            .collect();
        for (l, no) in updates {
            self[l].no = no;
        }
    }

    /// Whether any corner in the mesh says something its own face did not.
    ///
    /// A corner normal that merely repeats its face's normal describes a flat
    /// face, which is what the face already describes - it is the absence of
    /// smoothing, not a decision to shade flat.
    fn has_authored_smoothing(&self) -> bool {
        self.iter_loops().any(|l| {
            if self.normal_is_missing(l) {
                return false;
            }
            let no = Vector3::from(self[l].no).normalize();
            let face_no = Vector3::from(self[self[l].f].no);
            no.dot(face_no) < FLAT_NORMAL_DOT
        })
    }

    fn normal_is_missing(&self, l: LoopId) -> bool {
        Vector3::from(self[l].no).magnitude2() < MISSING_NORMAL_EPSILON
    }

    /// The angle-weighted average of the face normals in this corner's smooth
    /// fan, falling back to the owning face's own normal.
    ///
    /// Weighting by the corner angle rather than by area is what keeps the
    /// result independent of how a face happens to be tessellated: a vertex
    /// where one big triangle meets three slivers should not be dragged toward
    /// the slivers just because there are three of them.
    fn smooth_loop_normal(&self, l: LoopId) -> [f32; 3] {
        let (v, f) = (self[l].v, self[l].f);
        let mut acc = Vector3::new(0.0, 0.0, 0.0);
        for g in self.smooth_fan(f, v) {
            acc += Vector3::from(self[g].no) * self.corner_angle(g, v);
        }
        if acc.magnitude2() < MISSING_NORMAL_EPSILON {
            return self[f].no;
        }
        acc.normalize().into()
    }

    /// The faces reachable from `f` around vertex `v` without crossing an edge
    /// sharper than [`SMOOTH_ANGLE_THRESHOLD`].
    ///
    /// Always contains `f` itself, so a corner with no smooth neighbours simply
    /// shades flat off its own face.
    fn smooth_fan(&self, f: FaceId, v: VertexId) -> Vec<FaceId> {
        let mut seen = HashSet::from([f]);
        let mut stack = vec![f];
        let mut fan = Vec::new();
        while let Some(g) = stack.pop() {
            fan.push(g);
            let Some(l) = self.face_loop_at_vert(g, v) else { continue };
            // The two edges of `g` that touch `v`: the one this corner points
            // along, and the one arriving at it.
            for e in [self[l].e, self[self[l].prev].e] {
                // A boundary edge has no dihedral and so nothing to cross to.
                let Some(angle) = self.edge_fold_angle(e) else { continue };
                if angle.abs() > SMOOTH_ANGLE_THRESHOLD {
                    continue;
                }
                let Some(loops) = self.iter_edge_loops(e) else { continue };
                for l_radial in loops {
                    let h = self[l_radial].f;
                    if seen.insert(h) {
                        stack.push(h);
                    }
                }
            }
        }
        fan
    }

    /// The interior angle face `f` subtends at vertex `v`, in radians, or zero
    /// if `v` is not a corner of `f` or the corner is degenerate.
    fn corner_angle(&self, f: FaceId, v: VertexId) -> f32 {
        let Some(l) = self.face_loop_at_vert(f, v) else { return 0.0 };
        let po = self.vert_pos(v);
        let a = self.vert_pos(self[self[l].next].v) - po;
        let b = self.vert_pos(self[self[l].prev].v) - po;
        if a.magnitude2() < MISSING_NORMAL_EPSILON || b.magnitude2() < MISSING_NORMAL_EPSILON {
            return 0.0;
        }
        a.normalize().dot(b.normalize()).clamp(-1.0, 1.0).acos()
    }

    /// The loop of `f` whose corner sits on `v`, if `f` has one.
    fn face_loop_at_vert(&self, f: FaceId, v: VertexId) -> Option<LoopId> {
        self.iter_face_loops(f).find(|l| self[*l].v == v)
    }
}

#[cfg(test)]
mod tests {
    use cgmath::{InnerSpace, Vector3};

    /// A cube's corners fold at 90 degrees, well past the threshold, so every
    /// corner has to shade off its own face and stay hard - the case that keeps
    /// a box-shaped model from previewing as a ball.
    #[test]
    fn a_cube_keeps_its_corners_hard() {
        let mut mesh = crate::mesh::Mesh::new_cube();
        mesh.recalculate_loop_normals();
        for l in mesh.iter_loops().collect::<Vec<_>>() {
            let no = Vector3::from(mesh[l].no);
            assert!((no.magnitude() - 1.0).abs() < 1e-4, "corner normal is not unit length");
            let face_no = Vector3::from(mesh[mesh[l].f].no);
            assert!(no.dot(face_no) > 0.999, "corner did not shade off its own face");
        }
    }

    /// Corner normals that only repeat their own face's normal - what a PDO
    /// import produces - describe no smoothing, so they get rederived rather
    /// than mistaken for a deliberate flat shade.
    #[test]
    fn face_normals_replicated_onto_corners_are_not_authored_smoothing() {
        let mut mesh = crate::mesh::Mesh::new_cube();
        for l in mesh.iter_loops().collect::<Vec<_>>() {
            mesh[l].no = mesh[mesh[l].f].no;
        }
        assert!(!mesh.has_authored_smoothing());
    }

    /// A file that really does carry smoothing is data, not something to
    /// second-guess.
    #[test]
    fn an_authored_normal_is_left_alone() {
        let mut mesh = crate::mesh::Mesh::new_cube();
        for l in mesh.iter_loops().collect::<Vec<_>>() {
            mesh[l].no = [0.0, 0.0, 1.0];
        }
        mesh.recalculate_loop_normals();
        for l in mesh.iter_loops().collect::<Vec<_>>() {
            assert_eq!(mesh[l].no, [0.0, 0.0, 1.0]);
        }
    }
}

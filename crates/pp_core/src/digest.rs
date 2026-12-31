use cgmath::Matrix4;

use crate::{print::PageSize, State};

/// How finely floats are told apart, in steps per unit. Undoing a move can
/// leave rounding error behind, which is not a difference in the document.
const FLOAT_STEPS: f32 = 1e3;

impl State {
    /// A deterministic hash of the document, for checking that two peers have
    /// converged or that an undo put everything back.
    ///
    /// Covers what is synced and saved, so not the selection. Ids are included,
    /// which means a document does *not* match its own saved-and-reloaded copy.
    pub fn digest(&self) -> u64 {
        let mut d = Digest(0xcbf29ce484222325);
        for (m_id, mesh) in &self.meshes {
            d.u64(slotmap::Key::data(&m_id).as_ffi());
            d.f32(mesh.scale);
            d.matrix(&mesh.transform);
            mesh.verts.values().for_each(|v| v.po.iter().for_each(|x| d.f32(*x)));
            // Dead cuts and rootless pieces only linger so that undo can revive
            // them; they aren't part of the document.
            mesh.cuts.iter().filter(|(_, cut)| !cut.is_dead).for_each(|(e_id, cut)| {
                d.usize(crate::id::Id::to_usize(e_id));
                d.u64(u8::from(cut.flap_position).into());
            });
            mesh.iter_pieces().for_each(|f_id| {
                d.usize(crate::id::Id::to_usize(f_id));
                d.matrix(&mesh.pieces[f_id].transform);
            });
        }
        for (id, image_box) in &self.image_boxes {
            d.u64(id.0);
            d.u64(image_box.image.0);
            d.f32(image_box.bounds.width);
            d.f32(image_box.bounds.height);
            d.matrix(&image_box.transform);
        }
        for (id, text_box) in &self.text_boxes {
            // `bounds` is left out: it is measured from the glyphs, so a peer
            // that hasn't laid the text out yet (or a server, which never does)
            // would disagree about a document it has in full.
            d.u64(id.0);
            d.str(&text_box.content);
            d.str(&format!("{:?}", text_box.style));
            d.matrix(&text_box.transform);
        }
        let print = self.printing.settings();
        d.str(match print.page_size {
            PageSize::A4 => "a4",
            PageSize::Letter => "letter",
            PageSize::Custom(_) => "custom",
        });
        let page = print.page_size.dimensions();
        [page.width, page.height, print.margin_x, print.margin_y].iter().for_each(|x| d.f32(*x));
        d.0
    }
}

/// FNV-1a, for the same reason as [`crate::ImageAssetId`]: `DefaultHasher` is
/// not stable across releases, and peers may be running different ones.
struct Digest(u64);

impl Digest {
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }

    fn u64(&mut self, x: u64) {
        self.bytes(&x.to_le_bytes());
    }

    fn usize(&mut self, x: usize) {
        self.u64(x as u64);
    }

    fn f32(&mut self, x: f32) {
        self.bytes(&((x * FLOAT_STEPS).round() as i64).to_le_bytes());
    }

    fn str(&mut self, s: &str) {
        self.usize(s.len());
        self.bytes(s.as_bytes());
    }

    fn matrix(&mut self, m: &Matrix4<f32>) {
        let m: &[f32; 16] = m.as_ref();
        m.iter().for_each(|x| self.f32(*x));
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        id::{FaceId, Id},
        make_cuts::MakeCutsCommand,
        select::SelectionActionType,
        Command, State,
    };

    #[test]
    fn cutting_changes_the_digest_and_undoing_restores_it() {
        let mut state = State::with_cube();
        let before = state.digest();

        // Selecting is not a change to the document
        let m_id = state.meshes.keys().next().unwrap();
        state.select_face(&(m_id, FaceId::from_usize(0)), SelectionActionType::Select, true, true);
        assert_eq!(state.digest(), before);

        let cut = MakeCutsCommand::from_select(&mut state);
        let after = state.digest();
        assert_ne!(after, before);
        cut.rollback(&mut state).unwrap();
        assert_eq!(state.digest(), before);
        cut.execute(&mut state).unwrap();
        assert_eq!(state.digest(), after);
    }

    #[test]
    fn rounding_error_is_not_a_difference() {
        let mut state = State::with_cube();
        let before = state.digest();
        state.meshes.values_mut().for_each(|mesh| mesh.transform.w.x += 1e-6);
        assert_eq!(state.digest(), before);
        state.meshes.values_mut().for_each(|mesh| mesh.transform.w.x += 0.1);
        assert_ne!(state.digest(), before);
    }
}

//! A read-only summary of the engine for end-to-end tests to assert on.
//!
//! It ships in every build, so that those tests run the same WASM that gets
//! deployed.

use cgmath::Transform;
use pp_editor::viewport::{camera::Camera, ViewportContent};
use serde::Serialize;
use tsify::Tsify;
use wasm_bindgen::prelude::*;

use crate::App;

#[derive(Debug, Tsify, Serialize)]
#[tsify(into_wasm_abi)]
#[serde(rename_all = "camelCase")]
pub struct DebugSnapshot {
    /// Whether the document has arrived from the server.
    pub loaded: bool,
    /// Selection queries and print runs still in flight.
    pub pending: usize,
    /// [`pp_core::State::digest`] in hex, since a `u64` doesn't fit a `number`.
    pub digest: String,
    pub selection: SelectionCounts,
    pub counts: DocumentCounts,
    pub undo_depth: usize,
    pub redo_depth: usize,
}

#[derive(Debug, Tsify, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionCounts {
    pub verts: usize,
    pub edges: usize,
    pub faces: usize,
    pub pieces: usize,
    pub text_boxes: usize,
    pub image_boxes: usize,
}

#[derive(Debug, Tsify, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentCounts {
    pub meshes: usize,
    pub pieces: usize,
    pub cuts: usize,
    pub text_boxes: usize,
    pub image_boxes: usize,
    pub pages: usize,
}

#[wasm_bindgen]
impl App {
    /// Where a world-space point lands on the canvas, in logical pixels, so a
    /// test can aim at part of the model instead of hardcoding coordinates.
    /// Looks through the first 3D viewport, or the first 2D one if `flat`.
    pub fn debug_project(&self, flat: bool, x: f32, y: f32, z: f32) -> Option<Vec<f32>> {
        self.editor.layout.viewports.values().find_map(|viewport| {
            let area = viewport.bounds.area;
            let view_proj = match &viewport.content {
                ViewportContent::Folding(vp) if !flat => vp.camera.view_proj(area.into()),
                ViewportContent::Cutting(vp) if flat => vp.camera.view_proj(area.into()),
                _ => return None,
            };
            let ndc = view_proj.transform_point(cgmath::Point3::new(x, y, z));
            let pos = area.ndc(cgmath::Point2::new(ndc.x, ndc.y)) / viewport.bounds.dpr;
            Some(vec![pos.x, pos.y])
        })
    }

    pub fn get_debug_snapshot(&self) -> DebugSnapshot {
        let state = self.state.borrow();
        let history = self.history.borrow();
        let renderer = self.renderer.borrow();
        let is_selecting = renderer.as_ref().is_some_and(|renderer| renderer.select_is_pending());
        let selection = &state.selection;
        let (undo_depth, redo_depth) = history.depth();
        DebugSnapshot {
            loaded: history.is_loaded(),
            pending: usize::from(is_selecting) + usize::from(self.print_job.is_some()),
            digest: format!("{:016x}", state.digest()),
            selection: SelectionCounts {
                verts: selection.verts.len(),
                edges: selection.edges.len(),
                faces: selection.faces.len(),
                pieces: selection.pieces.len(),
                text_boxes: selection.text_boxes.len(),
                image_boxes: selection.image_boxes.len(),
            },
            counts: DocumentCounts {
                meshes: state.meshes.len(),
                pieces: state.meshes.values().map(|mesh| mesh.iter_pieces().count()).sum(),
                cuts: state
                    .meshes
                    .values()
                    .map(|mesh| mesh.cuts.values().filter(|cut| !cut.is_dead).count())
                    .sum(),
                text_boxes: state.text_boxes.len(),
                image_boxes: state.image_boxes.len(),
                pages: state.printing.pages.len(),
            },
            undo_depth,
            redo_depth,
        }
    }
}

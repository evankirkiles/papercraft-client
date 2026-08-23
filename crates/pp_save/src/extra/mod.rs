use serde::{Deserialize, Serialize};

use crate::extra::{cut::CutPrimitiveAttributes, piece::PiecePrimitiveAttributes};

pub(super) mod cut;
pub(super) mod image_box;
pub(super) mod page;
pub(super) mod piece;
pub(super) mod text_box;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MeshExtras {
    /// Edges in the 3D geometry which are marked as "cut"
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub papercraft: Option<PapercraftMeshExtra>,
}

/// Custom data for the papercraft unfolding system, stored inside the save file
/// GLTF under the `extras` attribute of any unfolded `mesh`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PapercraftMeshExtra {
    /// Edges in the 3D geometry which are marked as "cut"
    pub cuts: CutPrimitiveAttributes,
    /// Pieces in the 3D geometry, indicated by a "root" face
    pub pieces: PiecePrimitiveAttributes,
    /// The mesh's own affine transform (translation + rotation, column-major).
    /// Absent on save files written before this field existed.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transform: Option<[[f32; 4]; 4]>,
    /// The mesh's uniform scale factor. Absent on save files written before
    /// this field existed.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
}

/// The `extras` payload at the GLTF root, mirroring [`MeshExtras`] one level up.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct RootExtras {
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub papercraft: Option<PapercraftExtra>,
}

/// Custom data for the papercraft unfolding system, stored inside the save file
/// GLTF under the `extras` attribute at the `root`.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PapercraftExtra {
    /// The document's page setup: sheet size and margins. Absent on save files
    /// written before this was stored, which fall back to the defaults.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub print: Option<pp_core::print::PrintLayoutSettings>,
    /// Images the user placed on the pages. Absent on save files written before
    /// layout images existed, and on documents which have none.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_boxes: Option<Vec<image_box::ImageBoxExtra>>,
    /// Text the user placed on the pages. Absent for the same reasons.
    #[serde(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_boxes: Option<Vec<text_box::TextBoxExtra>>,
}

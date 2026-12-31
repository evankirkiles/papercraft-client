use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use slotmap::{new_key_type, SlotMap};

pub mod bounds;
pub mod commands;
pub mod digest;
pub mod id;
pub mod material;
pub mod measures;
pub mod mesh;
pub mod print;
pub mod raycast;
pub mod select;

pub use commands::*;

new_key_type! {
    pub struct MeshId;
    pub struct MaterialId;
    pub struct TextureId;
    pub struct ImageId;
    pub struct SamplerId;
    pub struct PageId;
}

/// A layout image's identity, stable across clients.
///
/// Deliberately *not* a slotmap key. A command has to name the box it creates
/// before it runs - `Command::execute` takes `&self` and so can't hand a
/// generated key back - and every peer replaying that command has to land on the
/// same id. Clients draw these at random (see `pp_client`), so two peers adding
/// images at once can't collide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ImageBoxId(pub u64);

/// A text box's identity, stable across clients, for exactly the same reasons
/// as [`ImageBoxId`] - it is minted by the command that creates the box, so it
/// cannot be a slotmap key handed out by whichever peer ran first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TextBoxId(pub u64);

/// A content-addressed id for an uploaded image: the FNV-1a hash of the encoded
/// file bytes.
///
/// Being derived from the bytes rather than assigned makes it peer-independent
/// like [`ImageBoxId`], and makes dropping the same file twice reuse one decoded
/// image instead of embedding it in the save file twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ImageAssetId(pub u64);

impl ImageAssetId {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;

    /// Hashes an encoded image file. Hand-rolled rather than using
    /// `DefaultHasher`, whose output is explicitly not stable across releases -
    /// and these ids travel between peers and into save files.
    pub fn of(bytes: &[u8]) -> Self {
        Self(Self::hash(Self::FNV_OFFSET, bytes))
    }

    /// Folds more bytes into an existing id, for one built from several pieces
    /// - an image that arrives as raw pixels rather than as a file, say, whose
    /// dimensions are as much a part of its identity as its bytes are.
    pub fn chain(self, bytes: &[u8]) -> Self {
        Self(Self::hash(self.0, bytes))
    }

    fn hash(seed: u64, bytes: &[u8]) -> u64 {
        bytes.iter().fold(seed, |hash, byte| (hash ^ (*byte as u64)).wrapping_mul(Self::FNV_PRIME))
    }
}

/// IDs of default rendering items you can use for a given mesh
#[derive(Debug)]
pub struct StateDefaults {
    pub material: MaterialId,
    pub texture: TextureId,
    pub sampler: SamplerId,
    pub image: ImageId,
}

/// Represents the entire state of the "core" editor. Note that this closely
/// mimics the structure of a GLTF file.
#[derive(Debug)]
pub struct State {
    // Geometry-related entities
    pub meshes: SlotMap<MeshId, mesh::Mesh>,
    pub materials: SlotMap<MaterialId, material::Material>,
    pub textures: SlotMap<TextureId, material::Texture>,
    pub samplers: SlotMap<SamplerId, material::Sampler>,
    pub images: SlotMap<ImageId, material::Image>,

    // Print-related entities
    pub printing: print::PrintLayout,
    /// Images placed on the pages, keyed by an id their creating command
    /// carries so every peer agrees on which box is which.
    pub image_boxes: BTreeMap<ImageBoxId, print::ImageBox>,
    /// Text placed on the pages, keyed the same way as `image_boxes`.
    pub text_boxes: BTreeMap<TextBoxId, print::TextBox>,
    /// Where each uploaded image landed in `images`. Image boxes reference an
    /// asset id rather than an `ImageId` so that a command naming one means the
    /// same picture on every client, whatever order their slotmaps filled up in.
    pub image_assets: BTreeMap<ImageAssetId, ImageId>,

    /// Default entity IDs to use where providing a link is optional (materials, textures, etc.)
    pub defaults: StateDefaults,

    /// User-specific selection state, to be moved out of this struct
    pub selection: select::SelectionState,
}

impl Default for State {
    fn default() -> Self {
        // Default image is a 1x1 white pixel
        let mut images: SlotMap<ImageId, material::image::Image> = SlotMap::with_key();
        let image = images.insert(Default::default());

        // Default sampler wraps on U V axes
        let mut samplers: SlotMap<SamplerId, material::texture::Sampler> = SlotMap::with_key();
        let sampler = samplers.insert(Default::default());

        // Default texture is just a combination of default image + sampler
        let mut textures: SlotMap<TextureId, material::texture::Texture> = SlotMap::with_key();
        let texture = textures.insert(material::texture::Texture {
            label: "default".to_string(),
            image,
            sampler,
        });

        // Default material uses default texture as its base
        let mut materials: SlotMap<MaterialId, material::Material> = SlotMap::with_key();
        let material = materials.insert(material::Material {
            label: "default".to_string(),
            base_color_texture: texture,
            base_color_factor: [1.0, 1.0, 1.0, 1.0],
            is_dirty: true,
        });

        Self {
            materials,
            textures,
            samplers,
            images,
            meshes: Default::default(),
            printing: Default::default(),
            text_boxes: Default::default(),
            image_boxes: Default::default(),
            image_assets: Default::default(),
            selection: Default::default(),
            defaults: StateDefaults { material, texture, sampler, image },
        }
    }
}

impl State {
    pub fn with_cube() -> Self {
        let mut state = Self::default();
        state.meshes.insert(mesh::Mesh::new_cube());
        state
    }

    /// The world-space bounding box of every mesh in the document, or
    /// `Aabb3::EMPTY` if there are no meshes / vertices.
    pub fn world_bounds(&self) -> bounds::Aabb3 {
        self.meshes.values().fold(bounds::Aabb3::EMPTY, |acc, m| acc.union(&m.world_aabb()))
    }

    /// Sits the document on the grid: every mesh is shifted together so the
    /// scene's lowest point rests on `z = 0`, with its footprint centred on the
    /// origin in `x` and `y`.
    ///
    /// The meshes move as one rigid group, so their positions relative to each
    /// other are untouched - a document is re-seated, not rearranged. Only
    /// [`mesh::Mesh::transform`] changes, and that is read by the 3D view
    /// alone, so the unfolded pieces and their page layout stay exactly where
    /// they were.
    ///
    /// Idempotent: an already-grounded document is left alone, down to not
    /// dirtying the meshes' uniforms.
    pub fn ground_and_center(&mut self) {
        use cgmath::{InnerSpace, Matrix4, Vector3};

        // The real extent, not the conservative box: a rotated mesh's outer
        // AABB would leave the document hovering above the grid.
        let bounds = self
            .meshes
            .values()
            .fold(bounds::Aabb3::EMPTY, |acc, m| acc.union(&m.tight_world_aabb()));
        if bounds.is_empty() {
            return;
        }
        let center = bounds.center();
        let offset = Vector3::new(-center.x, -center.y, -bounds.min.z);
        if offset.magnitude2() < 1e-12 {
            return;
        }
        for mesh in self.meshes.values_mut() {
            mesh.transform = Matrix4::from_translation(offset) * mesh.transform;
            mesh.uniform_dirty = true;
        }
    }

    /// Grows or shrinks the printable page grid so that every piece and layout
    /// image in the printable quadrant sits over a page. Cheap to call every
    /// frame: it only marks the layout dirty when the number of pages actually
    /// changes.
    pub fn fit_pages_to_pieces(&mut self) {
        let bounds = self.piece_bounds_in_print_quadrant();
        self.printing.fit_to_bounds(&bounds);
    }

    /// The decoded image an [`ImageBox`](print::ImageBox) refers to, if its
    /// asset ever made it into this document.
    pub fn image_for_asset(&self, asset: ImageAssetId) -> Option<&material::Image> {
        self.images.get(*self.image_assets.get(&asset)?)
    }

    /// Records a decoded image under its content id, returning where it landed.
    ///
    /// Idempotent: an asset already in the document keeps its existing
    /// `ImageId`, and `image` is dropped. That is what makes dropping the same
    /// file twice cost one copy, and what lets a redo skip re-decoding.
    pub fn insert_image_asset(
        &mut self,
        asset: ImageAssetId,
        image: impl FnOnce() -> material::Image,
    ) -> ImageId {
        match self.image_assets.get(&asset) {
            Some(id) => *id,
            None => {
                let id = self.images.insert(image());
                self.image_assets.insert(asset, id);
                id
            }
        }
    }
}

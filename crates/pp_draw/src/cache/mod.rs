use std::collections::BTreeMap;

use crate::gpu;
use bounds::BoundsGPU;
use image_box::ImageBoxGPU;
use material::{image::ImageGPU, sampler::SamplerGPU, texture::TextureGPU, MaterialGPU};
use pp_core::{ImageBoxId, ImageId, MaterialId, MeshId, SamplerId, TextureId};
use pp_editor::{tool::Tool, ViewportId};
use print::PrintLayoutGPU;
use settings::SettingsGPU;
use slotmap::SecondaryMap;
use tool::{ActiveToolGPU, ToolGPU};
use viewport::{BindableViewport, ViewportGPU};

pub(crate) use mesh::MeshGPU;

pub mod bounds;
pub mod image_box;
pub mod material;
pub mod mesh;
pub mod print;
pub mod settings;
pub mod tool;
pub mod viewport;

/// Represents the current state of all allocated GPU resources.
///
/// On "sync", the state of the DrawCache is diff'ed against the App State.
/// This is done in three steps:
///   1. For each AppState item (meshes.for_each), ensure it is present and up-to-date in DrawCache
///   2. For each DrawCache item (meshes.for_each), if it's not in the AppState, remove it
#[derive(Debug)]
pub(crate) struct DrawCache {
    pub settings: SettingsGPU,
    pub bounds: BoundsGPU,

    // State-specific GPU resources
    pub meshes: SecondaryMap<MeshId, MeshGPU>,
    pub materials: SecondaryMap<MaterialId, MaterialGPU>,
    pub textures: SecondaryMap<TextureId, TextureGPU>,
    pub samplers: SecondaryMap<SamplerId, SamplerGPU>,
    pub images: SecondaryMap<ImageId, ImageGPU>,

    // Print GPU resources
    pub printing: PrintLayoutGPU,
    /// Images placed on the pages, in id order - which is also the order they
    /// are drawn and depth-slotted in, so overlapping images stack the same way
    /// on every client.
    pub image_boxes: BTreeMap<ImageBoxId, ImageBoxGPU>,
    /// The one sampler every image box shares. Clamped and filtered, unlike the
    /// document's own samplers, which come from the model's textures and are
    /// usually repeating and unfiltered.
    image_box_sampler: wgpu::Sampler,

    // Editor-specific GPU resources
    pub viewports: SecondaryMap<ViewportId, ViewportGPU>,
    pub active_tool: Option<ActiveToolGPU>,
}

impl DrawCache {
    pub(crate) fn new(ctx: &gpu::Context) -> Self {
        Self {
            settings: SettingsGPU::new(ctx),
            bounds: BoundsGPU::new(ctx),
            meshes: SecondaryMap::new(),
            materials: SecondaryMap::new(),
            samplers: SecondaryMap::new(),
            textures: SecondaryMap::new(),
            images: SecondaryMap::new(),
            viewports: SecondaryMap::new(),
            printing: PrintLayoutGPU::new(ctx),
            image_boxes: BTreeMap::new(),
            image_box_sampler: ctx.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("image_box"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            active_tool: None,
        }
    }

    pub(crate) fn prepare_meshes(&mut self, ctx: &gpu::Context, state: &mut pp_core::State) {
        // Ensure state meshes are all synced in the DrawCache
        state.meshes.iter_mut().for_each(|(m_id, mesh)| {
            self.meshes.entry(m_id).unwrap().or_insert(MeshGPU::new(ctx, mesh)).sync(
                ctx,
                m_id,
                mesh,
                &state.defaults.material,
                &state.selection,
            );
        });

        state.selection.is_dirty = false;
        // TODO: Remove unused meshes from the DrawCache
    }

    pub(crate) fn prepare_materials(&mut self, ctx: &gpu::Context, state: &mut pp_core::State) {
        // Ensure all images have been uploaded to the GPU
        state.images.iter_mut().for_each(|(i_id, img)| {
            self.images.entry(i_id).unwrap().or_insert(ImageGPU::new(ctx, img));
        });

        // Create all textures (image views / samplers to put in material bind groups)
        state.samplers.iter_mut().for_each(|(s_id, sampler)| {
            self.samplers.entry(s_id).unwrap().or_insert(SamplerGPU::new(ctx, sampler));
        });

        // Create all textures (image views / samplers to put in material bind groups)
        state.textures.iter_mut().for_each(|(t_id, tex)| {
            self.textures.entry(t_id).unwrap().or_insert(TextureGPU::new(tex));
        });

        // Finally, ensure all the materials are set up (the bind groups themselves)
        state.materials.iter_mut().for_each(|(m_id, mat)| {
            if !self.materials.contains_key(m_id) || mat.is_dirty {
                self.materials.insert(
                    m_id,
                    MaterialGPU::new(ctx, mat, &self.textures, &self.images, &self.samplers),
                );
            }
            mat.is_dirty = false;
        });
    }

    /// Ensures every image placed on the pages has its GPU resources.
    ///
    /// Must run after [`Self::prepare_materials`], which is what uploads the
    /// document's images - an image box binds one of those textures directly.
    pub(crate) fn prepare_image_boxes(&mut self, ctx: &gpu::Context, state: &mut pp_core::State) {
        // Drop the entries for boxes that have been deleted or undone away
        self.image_boxes.retain(|id, _| state.image_boxes.contains_key(id));

        let count = state.image_boxes.len() as f32;
        let selection = &state.selection.image_boxes;
        let images = &self.images;
        let image_assets = &state.image_assets;
        let sampler = &self.image_box_sampler;
        state.image_boxes.iter_mut().zip(0..).for_each(|((id, image_box), i)| {
            let Some(image_id) = image_assets.get(&image_box.image) else { return };
            let Some(image) = images.get(*image_id) else { return };
            let entry = match self.image_boxes.get(id) {
                // A bind group is immutable, so a box now pointing at a
                // different picture needs a fresh one rather than a sync.
                Some(entry) if entry.draws(*image_id) => self.image_boxes.get_mut(id).unwrap(),
                _ => self
                    .image_boxes
                    .entry(*id)
                    .insert_entry(ImageBoxGPU::new(ctx, *image_id, image, sampler))
                    .into_mut(),
            };
            entry.sync(ctx, *id, image_box, selection.contains(id), i as f32 / count.max(1.0));
        });
    }

    /// Ensures that all draw cache viewports have been synchronized
    pub(crate) fn prepare_viewports(&mut self, ctx: &gpu::Context, editor: &mut pp_editor::Editor) {
        editor
            .layout
            .viewports
            .iter_mut()
            .filter(|(_, viewport)| viewport.bounds.area.has_area())
            .for_each(|(key, viewport)| {
                self.viewports
                    .entry(key)
                    .unwrap()
                    .or_insert_with(|| ViewportGPU::new(ctx, viewport))
                    .sync(ctx, viewport)
                    .expect("Viewport type changed!");
            });
    }

    /// Ensures that the active tool is synchronized with its current state
    pub(crate) fn prepare_tool(&mut self, ctx: &gpu::Context, editor: &mut pp_editor::Editor) {
        let Some(viewport) = &editor.active_viewport else {
            self.active_tool = None;
            return;
        };
        match (&mut editor.active_tool, &mut self.active_tool) {
            (Some(tool), Some(tool_gpu)) => {
                // The paint brush is anchored to the cursor rather than to the
                // viewport the stroke began in, so it follows the cursor across
                // the splitter instead of vanishing at it.
                if matches!(tool, Tool::SelectPaint(_)) {
                    tool_gpu.viewport = *viewport;
                }
                match (tool, &mut tool_gpu.tool) {
                    // Map corresponding CPU-side tools to GPU-side tool resources
                    (Tool::SelectBox(tool), ToolGPU::SelectBox(tool_gpu)) => {
                        tool_gpu.sync(ctx, tool)
                    }
                    (Tool::SelectPaint(tool), ToolGPU::SelectPaint(tool_gpu)) => {
                        tool_gpu.sync(ctx, tool)
                    }
                    (Tool::Rotate(tool), ToolGPU::Rotate(tool_gpu)) => tool_gpu.sync(ctx, tool),
                    (Tool::Scale(tool), ToolGPU::Scale(tool_gpu)) => tool_gpu.sync_scale(ctx, tool),
                    (Tool::Translate(tool), ToolGPU::Translate(tool_gpu)) => {
                        tool_gpu.sync(ctx, tool)
                    }
                    // If we didn't have the same type of tool, then reset the tool
                    (tool, _) => {
                        let viewport = *viewport;
                        self.active_tool =
                            Some(ActiveToolGPU { viewport, tool: ToolGPU::new(ctx, tool) })
                    }
                }
            }
            (Some(tool), None) => {
                let viewport = *viewport;
                self.active_tool = Some(ActiveToolGPU { viewport, tool: ToolGPU::new(ctx, tool) })
            }
            (None, Some(_)) => self.active_tool = None,
            (None, None) => {}
        };
    }

    /// Ensures that all print things have been synchronized
    pub(crate) fn prepare_print(&mut self, ctx: &gpu::Context, state: &mut pp_core::State) {
        self.printing.prepare(ctx, &mut state.printing);
    }

    pub(crate) fn prepare_settings(&mut self, ctx: &gpu::Context, editor: &mut pp_editor::Editor) {
        self.settings.prepare(ctx, &mut editor.preferences);
    }

    /// Ensures the document's world-space bounds are synchronized, returning
    /// them for use by the bounding-box wireframe.
    pub(crate) fn prepare_bounds(
        &mut self,
        ctx: &gpu::Context,
        state: &pp_core::State,
    ) -> pp_core::bounds::Aabb3 {
        self.bounds.prepare(ctx, state)
    }
}

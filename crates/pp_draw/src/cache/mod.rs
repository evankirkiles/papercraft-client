use std::collections::BTreeMap;

use crate::gpu;
use bounds::BoundsGPU;
use glyph_atlas::GlyphAtlas;
use material::{image::ImageGPU, sampler::SamplerGPU, texture::TextureGPU, MaterialGPU};
use placed_quad::{PlacedQuadGPU, QuadPlacement};
use pp_core::{ImageBoxId, ImageId, MaterialId, MeshId, SamplerId, TextBoxId, TextureId};
use pp_editor::{tool::Tool, ViewportId};
use print::PrintLayoutGPU;
use settings::SettingsGPU;
use slotmap::SecondaryMap;
use text_box::{GlyphInstance, TextBoxGPU};
use tool::{ActiveToolGPU, ToolGPU};
use viewport::{BindableViewport, ViewportGPU};

pub(crate) use mesh::MeshGPU;

pub mod bounds;
pub mod glyph_atlas;
pub mod material;
pub mod mesh;
pub mod placed_quad;
pub mod print;
pub mod settings;
pub mod text_box;
pub mod tool;
pub mod viewport;

/// How many times [`DrawCache::prepare_text_boxes`] will refill the glyph atlas
/// after it grew out from under it. Each round doubles a texture that cannot
/// double past the device maximum, so this is a guard against a logic error
/// rather than a real limit.
const MAX_ATLAS_REPACKS: usize = 8;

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
    pub image_boxes: BTreeMap<ImageBoxId, PlacedQuadGPU>,
    /// Text placed on the pages, in id order for the same reason. Depth-slotted
    /// *after* the images, so a label sits on top of a picture rather than
    /// disappearing under it.
    pub text_boxes: BTreeMap<TextBoxId, TextBoxGPU>,
    /// Every glyph currently on the pages, in one texture shared by all text.
    pub glyph_atlas: GlyphAtlas,
    /// The one sampler every placed quad shares. Clamped and filtered, unlike
    /// the document's own samplers, which come from the model's textures and
    /// are usually repeating and unfiltered.
    placed_quad_sampler: wgpu::Sampler,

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
            text_boxes: BTreeMap::new(),
            glyph_atlas: GlyphAtlas::new(ctx),
            placed_quad_sampler: ctx.device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("placed_quad"),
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

        // Images and text share one depth range, numbered images first, so text
        // always lands on top of a picture it overlaps.
        let count = (state.image_boxes.len() + state.text_boxes.len()) as f32;
        let selection = &state.selection.image_boxes;
        let images = &self.images;
        let image_assets = &state.image_assets;
        let sampler = &self.placed_quad_sampler;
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
                    .insert_entry(PlacedQuadGPU::new(ctx, *image_id, image, sampler))
                    .into_mut(),
            };
            let placement = QuadPlacement {
                select_id: id.0,
                kind: crate::select::PIXEL_KIND_IMAGE_BOX,
                bounds: image_box.bounds,
                transform: image_box.transform,
                // A picture carries its own colour; white multiplies to a no-op.
                color: [1.0, 1.0, 1.0],
                placeholder: false,
            };
            entry.sync(
                ctx,
                &placement,
                &mut image_box.is_dirty,
                selection.contains(id),
                i as f32 / count.max(1.0),
            );
        });
    }

    /// Ensures every text box has its glyphs in the atlas and its GPU resources.
    ///
    /// Runs after [`Self::prepare_image_boxes`] and continues its depth-slot
    /// numbering, so a label lands on top of a picture it overlaps.
    ///
    /// Two passes, because filling the atlas can invalidate it: a glyph that
    /// doesn't fit makes the atlas grow, which throws away every placement in
    /// it. So the first pass only *ensures* glyphs are present, and the second
    /// reads their placements back out once no more growth can happen. The
    /// alternative - building instances as we go - would silently emit stale
    /// UVs for every box handled before the box that triggered the growth.
    pub(crate) fn prepare_text_boxes(
        &mut self,
        ctx: &gpu::Context,
        state: &mut pp_core::State,
        text: &mut pp_text::TextSystem,
    ) {
        self.text_boxes.retain(|id, _| {
            state.text_boxes.get(id).is_some_and(|text_box| text_box.is_drawable())
        });

        // Pass one: every glyph on the pages into the atlas. Repeats if the
        // atlas grew, since growing cleared everything placed so far. Bounded
        // because each round either finishes or doubles a texture that cannot
        // double past the device maximum.
        let atlas = &mut self.glyph_atlas;
        let (buffers, font_system, swash_cache) = text.parts();
        for _ in 0..MAX_ATLAS_REPACKS {
            let mut repacked = false;
            for (id, text_box) in state.text_boxes.iter() {
                if !text_box.is_drawable() {
                    continue;
                }
                let Some(buffer) = buffers.get(id) else { continue };
                for run in buffer.layout_runs() {
                    for glyph in run.glyphs {
                        let physical = glyph.physical((0.0, 0.0), 1.0);
                        match atlas.ensure(ctx, font_system, swash_cache, physical.cache_key) {
                            glyph_atlas::Placed::Ready => {}
                            glyph_atlas::Placed::Repacked => repacked = true,
                            glyph_atlas::Placed::Dropped => {
                                log::warn!(
                                    "no room in the glyph atlas for {:?}",
                                    physical.cache_key.glyph_id
                                );
                            }
                        }
                    }
                }
                if repacked {
                    break;
                }
            }
            if !repacked {
                break;
            }
        }

        // Pass two: the instance data, now that every placement is settled.
        let offset = state.image_boxes.len();
        let count = (offset + state.text_boxes.len()) as f32;
        let selection = &state.selection.text_boxes;
        let sampler = &self.placed_quad_sampler;
        let mut glyphs: Vec<GlyphInstance> = Vec::new();
        state.text_boxes.iter_mut().zip(offset..).for_each(|((id, text_box), i)| {
            if !text_box.is_drawable() {
                // Nothing will be drawn for this box, so nothing about it is
                // stale - and leaving the flag set would re-invalidate the
                // select buffer on every frame.
                text_box.is_dirty = false;
                return;
            }
            let Some(buffer) = text.buffer(*id) else { return };

            glyphs.clear();
            for run in buffer.layout_runs() {
                for glyph in run.glyphs {
                    let physical = glyph.physical((0.0, 0.0), 1.0);
                    let Some(placed) = atlas.get(&physical.cache_key) else { continue };
                    // swash places a glyph relative to its origin on the
                    // baseline, with `top` measured upward; the box's local
                    // space runs downward from its top-left, which is what
                    // `line_y` is measured in. Hence the subtraction.
                    glyphs.push(GlyphInstance {
                        offset_px: [
                            physical.x as f32 + placed.left,
                            run.line_y + physical.y as f32 - placed.top,
                        ],
                        size_px: placed.size_px,
                        uv_min: placed.uv_min,
                        uv_max: placed.uv_max,
                    });
                }
            }

            let entry =
                self.text_boxes.entry(*id).or_insert_with(|| TextBoxGPU::new(ctx, atlas, sampler));
            let placement = QuadPlacement {
                select_id: id.0,
                kind: crate::select::PIXEL_KIND_TEXT_BOX,
                bounds: text_box.bounds,
                transform: text_box.transform,
                color: gpu::srgb_to_linear_rgb(text_box.style.color),
                placeholder: text_box.is_placeholder(),
            };
            entry.sync(
                ctx,
                atlas,
                sampler,
                &placement,
                &glyphs,
                &mut text_box.is_dirty,
                selection.contains(id),
                i as f32 / count.max(1.0),
            );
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
                        tool_gpu.sync(ctx, &mut tool.is_dirty, tool.start_pos, tool.end_pos)
                    }
                    // Placing text draws the same rectangle; see `ToolGPU`.
                    (Tool::PlaceText(tool), ToolGPU::SelectBox(tool_gpu)) => {
                        tool_gpu.sync(ctx, &mut tool.is_dirty, tool.start_pos, tool.end_pos)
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

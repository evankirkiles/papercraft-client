//! A text box's GPU resources: where it sits, and the glyphs that make it up.

use std::mem;

use crate::gpu::{self, shared::bind_group_layouts::BindGroup};

use super::placed_quad::{PlacedQuadUniform, QuadPlacement};

/// One glyph of one text box, as the instance data its quad is drawn from.
///
/// Positions are in layout pixels relative to the box's top-left corner, which
/// is what the shaper produced; the vertex shader converts to centimeters. That
/// keeps the conversion in exactly one place and means nothing here has to be
/// recomputed when the box is moved, rotated or scaled.
#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GlyphInstance {
    pub offset_px: [f32; 2],
    pub size_px: [f32; 2],
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
}

impl GlyphInstance {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: mem::size_of::<GlyphInstance>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![1 => Float32x2, 2 => Float32x2, 3 => Float32x2, 4 => Float32x2],
    };
}

/// A text box on the GPU.
///
/// Unlike an image box, which is one quad sampling its own picture, this is one
/// quad *per glyph*, all sampling the shared atlas - so the box's own resources
/// are a placement uniform and an instance buffer, and the texture binding is
/// the same view every text box uses.
#[derive(Debug)]
pub struct TextBoxGPU {
    buf: gpu::UniformBuf,
    instances: gpu::VertBuf,
    bind_group: wgpu::BindGroup,
    /// The atlas generation this bind group's view came from. Growing the atlas
    /// recreates the texture, which invalidates the view this holds.
    atlas_generation: u32,
    /// Last-synced selection state, which - unlike the box's own transform -
    /// changes without anything setting `is_dirty`.
    selected: bool,
    /// Last-synced depth slot, which shifts as boxes are added and removed.
    depth_slot: f32,
}

impl TextBoxGPU {
    pub fn new(
        ctx: &gpu::Context,
        atlas: &super::glyph_atlas::GlyphAtlas,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let buf =
            gpu::UniformBuf::new(ctx, "text_box".to_string(), mem::size_of::<PlacedQuadUniform>());
        Self {
            bind_group: Self::create_bind_group(ctx, &buf, atlas, sampler),
            buf,
            instances: gpu::VertBuf::new("text_box.glyphs".to_string()),
            atlas_generation: atlas.generation(),
            selected: false,
            depth_slot: f32::NAN,
        }
    }

    fn create_bind_group(
        ctx: &gpu::Context,
        buf: &gpu::UniformBuf,
        atlas: &super::glyph_atlas::GlyphAtlas,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        // The same layout an image box uses: a placement, a texture and a
        // sampler. The atlas simply takes the picture's slot, which is what
        // lets text reuse the pipeline layout wholesale.
        ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("text_box"),
            layout: &ctx.shared.bind_group_layouts.placed_quad,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: buf.binding_resource() },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    /// Re-uploads whatever moved: the placement, the glyphs, or the atlas view.
    pub fn sync(
        &mut self,
        ctx: &gpu::Context,
        atlas: &super::glyph_atlas::GlyphAtlas,
        sampler: &wgpu::Sampler,
        placement: &QuadPlacement,
        glyphs: &[GlyphInstance],
        is_dirty: &mut bool,
        selected: bool,
        depth_slot: f32,
    ) {
        if self.atlas_generation != atlas.generation() {
            self.bind_group = Self::create_bind_group(ctx, &self.buf, atlas, sampler);
            self.atlas_generation = atlas.generation();
            // Every UV in the instance buffer was measured against the old
            // texture's size, so they all have to go back up.
            *is_dirty = true;
        }
        if *is_dirty || self.selected != selected || self.depth_slot != depth_slot {
            self.buf.update(ctx, &[PlacedQuadUniform::new(placement, selected, depth_slot)]);
            self.instances.update(ctx, glyphs);
            self.selected = selected;
            self.depth_slot = depth_slot;
            *is_dirty = false;
        }
    }

    /// How many glyph quads this box draws.
    pub fn len(&self) -> u32 {
        self.instances.len
    }

    pub fn is_empty(&self) -> bool {
        self.instances.len == 0
    }

    pub fn bind(&self, render_pass: &mut wgpu::RenderPass) {
        render_pass.set_bind_group(BindGroup::PlacedQuad.value(), &self.bind_group, &[]);
    }

    pub fn bind_instances(&self, render_pass: &mut wgpu::RenderPass) {
        render_pass.set_vertex_buffer(1, self.instances.slice());
    }
}

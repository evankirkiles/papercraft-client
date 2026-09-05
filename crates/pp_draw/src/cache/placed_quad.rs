use std::mem;

use bitflags::bitflags;
use cgmath::Matrix4;
use pp_core::{measures::Rect, ImageId};

use crate::gpu::{self, shared::bind_group_layouts::BindGroup};

use super::material::{image::ImageGPU, sampler::SamplerGPU};

bitflags! {
    #[repr(C)]
    #[derive(Debug, Copy, Clone)]
    pub struct PlacedQuadFlags: u32 {
        const SELECTED = 1 << 0;
        /// This box is standing in for text that hasn't been typed yet, so the
        /// glyphs being drawn are the placeholder's rather than the document's.
        const PLACEHOLDER = 1 << 1;
    }
}

/// Everything the shared quad pipeline needs to know about one placed object,
/// gathered so an image box and a text box can hand over the same thing.
#[derive(Debug, Clone, Copy)]
pub struct QuadPlacement {
    /// The box's own id, written into the select buffer.
    pub select_id: u64,
    /// Which kind of object this is, as a `PIXEL_KIND_*` discriminant. Emitted
    /// into the select buffer so a click can tell text from a picture.
    pub kind: u32,
    /// The local footprint, before `transform`.
    pub bounds: Rect<f32>,
    /// Where the box sits on the pages.
    pub transform: Matrix4<f32>,
    /// What to tint the sampled texture with, as linear RGB.
    ///
    /// Text needs it: a glyph atlas stores coverage, not colour, so the style's
    /// colour has to arrive here. A picture carries its own colour and passes
    /// white, which multiplies to a no-op.
    pub color: [f32; 3],
    /// Whether the glyphs being drawn stand in for text the user hasn't typed
    /// yet, which the shader greys and frames - and keeps off the printed page.
    /// Always false for a picture, which has no such state: an image box
    /// without an image is never placed at all.
    pub placeholder: bool,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PlacedQuadUniform {
    /// Where the box sits on the pages.
    affine: [[f32; 4]; 4],
    /// The box's local footprint as `(x, y, width, height)`.
    bounds: [f32; 4],
    /// The tint applied to the sampled texture, as linear RGB. Sits here rather
    /// than at the tail because WGSL aligns a `vec4` to 16, and the fields
    /// below it are not a multiple of that.
    color: [f32; 4],
    /// This box's id split into `(low, high)` words, written straight into the
    /// select buffer's `mesh_id` slot.
    select_id: [u32; 2],
    /// The `PIXEL_KIND_*` discriminant identifying what sort of box this is.
    kind: u32,
    flags: u32,
    /// This box's position in `[0, 1)` within its depth class, so overlapping
    /// images stack by id rather than by whichever won the depth test. See
    /// `engines::ink::DepthClass`.
    depth_slot: f32,
    /// Explicit tail padding to 128 bytes.
    ///
    /// The struct contains a `mat4x4`, so WGSL aligns it to 16 and rounds its
    /// size up to a multiple of that - 128 here, against 116 bytes of actual
    /// fields. The buffer is sized with `size_of`, so without this it is
    /// allocated 12 bytes short and the pipeline refuses to bind it. `Pod`
    /// forbids implicit padding, which is why it is spelled out.
    _padding: [f32; 3],
}

impl PlacedQuadUniform {
    pub(crate) fn new(placement: &QuadPlacement, selected: bool, depth_slot: f32) -> Self {
        let QuadPlacement { select_id, kind, bounds, transform, color, placeholder } = placement;
        let mut flags = PlacedQuadFlags::empty();
        flags.set(PlacedQuadFlags::SELECTED, selected);
        flags.set(PlacedQuadFlags::PLACEHOLDER, *placeholder);
        Self {
            affine: (*transform).into(),
            bounds: [bounds.x, bounds.y, bounds.width, bounds.height],
            color: [color[0], color[1], color[2], 1.0],
            select_id: [*select_id as u32, (*select_id >> 32) as u32],
            kind: *kind,
            flags: flags.bits(),
            depth_slot,
            _padding: [0.0; 3],
        }
    }

    pub fn bind_group_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
        wgpu::BindGroupLayoutEntry {
            binding,
            count: None,
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
        }
    }
}

/// A placed quad's GPU resources: where it sits, and the texture it samples.
///
/// Shared by the two things that live on the pages without being geometry -
/// images the user dropped, and text they typed, whose glyphs arrive as an
/// ordinary raster. Both are a textured rectangle with an id, so they share one
/// pipeline, one bind group layout and one shader; only the `kind` in the
/// uniform tells them apart, and only where it matters (the select buffer).
///
/// Unlike a mesh, a placed quad carries its own texture binding rather than
/// going through a material - it isn't part of any mesh's geometry, and it has
/// no color factor of its own to apply.
#[derive(Debug)]
pub struct PlacedQuadGPU {
    buf: gpu::UniformBuf,
    bind_group: wgpu::BindGroup,
    /// The image this bind group samples. Bind groups are immutable, so a box
    /// whose asset resolves somewhere else needs a new entry rather than a sync.
    image: ImageId,
    /// Last-synced selection state, which - unlike the box's own transform -
    /// changes without anything setting `is_dirty`.
    selected: bool,
    /// Last-synced depth slot, which shifts as boxes are added and removed.
    depth_slot: f32,
}

impl PlacedQuadGPU {
    pub fn create_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("placed_quad"),
            entries: &[
                PlacedQuadUniform::bind_group_layout_entry(0), // Placement + select id
                ImageGPU::bind_group_layout_entry(1),          // The picture: view
                SamplerGPU::bind_group_layout_entry(2),        // The picture: sampler
            ],
        })
    }

    pub fn new(
        ctx: &gpu::Context,
        image_id: ImageId,
        image: &ImageGPU,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let buf = gpu::UniformBuf::new(
            ctx,
            "placed_quad".to_string(),
            mem::size_of::<PlacedQuadUniform>(),
        );
        Self {
            bind_group: ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("placed_quad"),
                layout: &ctx.shared.bind_group_layouts.placed_quad,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: buf.binding_resource() },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&image.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            }),
            image: image_id,
            buf,
            selected: false,
            depth_slot: f32::NAN,
        }
    }

    /// Whether this cache entry is still bound to `image`.
    pub fn draws(&self, image: ImageId) -> bool {
        self.image == image
    }

    /// Re-uploads the uniform if anything it depends on moved.
    ///
    /// `is_dirty` belongs to the owning box and is cleared here, so the caller
    /// hands it over rather than the two of them tracking it separately.
    pub fn sync(
        &mut self,
        ctx: &gpu::Context,
        placement: &QuadPlacement,
        is_dirty: &mut bool,
        selected: bool,
        depth_slot: f32,
    ) {
        if *is_dirty || self.selected != selected || self.depth_slot != depth_slot {
            self.buf.update(ctx, &[PlacedQuadUniform::new(placement, selected, depth_slot)]);
            self.selected = selected;
            self.depth_slot = depth_slot;
            *is_dirty = false;
        }
    }

    pub fn bind(&self, render_pass: &mut wgpu::RenderPass) {
        render_pass.set_bind_group(BindGroup::PlacedQuad.value(), &self.bind_group, &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WGSL rounds a struct's size up to its alignment, which is 16 here
    /// because of the `mat4x4`. The uniform buffer is allocated with
    /// `size_of`, so a struct that isn't a multiple of 16 is allocated short
    /// and every draw using it fails to bind - which is exactly what adding a
    /// field without re-padding does.
    #[test]
    fn the_uniform_matches_the_alignment_wgsl_will_round_it_to() {
        let size = std::mem::size_of::<PlacedQuadUniform>();
        assert_eq!(size % 16, 0, "uniform is {size} bytes, not a multiple of 16");
        assert_eq!(size, 128);
    }
}

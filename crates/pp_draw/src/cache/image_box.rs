use std::mem;

use bitflags::bitflags;
use pp_core::{print::ImageBox, ImageBoxId, ImageId};

use crate::gpu::{self, shared::bind_group_layouts::BindGroup};

use super::material::{image::ImageGPU, sampler::SamplerGPU};

bitflags! {
    #[repr(C)]
    #[derive(Debug, Copy, Clone)]
    pub struct ImageBoxFlags: u32 {
        const SELECTED = 1 << 0;
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ImageBoxUniform {
    /// Where the box sits on the pages.
    affine: [[f32; 4]; 4],
    /// The box's local footprint as `(x, y, width, height)`.
    bounds: [f32; 4],
    /// This box's [`ImageBoxId`] split into `(low, high)` words, written
    /// straight into the select buffer's `mesh_id` slot.
    select_id: [u32; 2],
    flags: u32,
    /// This box's position in `[0, 1)` within its depth class, so overlapping
    /// images stack by id rather than by whichever won the depth test. See
    /// `engines::ink::DepthClass`.
    depth_slot: f32,
}

impl ImageBoxUniform {
    fn new(id: ImageBoxId, image_box: &ImageBox, selected: bool, depth_slot: f32) -> Self {
        let ImageBox { bounds, transform, .. } = image_box;
        Self {
            affine: (*transform).into(),
            bounds: [bounds.x, bounds.y, bounds.width, bounds.height],
            select_id: [id.0 as u32, (id.0 >> 32) as u32],
            flags: if selected { ImageBoxFlags::SELECTED } else { ImageBoxFlags::empty() }.bits(),
            depth_slot,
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

/// A layout image's GPU resources: where it sits, and the picture it samples.
///
/// Unlike a mesh, an image box carries its own texture binding rather than
/// going through a material - it isn't part of any mesh's geometry, and it has
/// no color factor of its own to apply.
#[derive(Debug)]
pub struct ImageBoxGPU {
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

impl ImageBoxGPU {
    pub fn create_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("image_box"),
            entries: &[
                ImageBoxUniform::bind_group_layout_entry(0), // Placement + select id
                ImageGPU::bind_group_layout_entry(1),        // The picture: view
                SamplerGPU::bind_group_layout_entry(2),      // The picture: sampler
            ],
        })
    }

    pub fn new(
        ctx: &gpu::Context,
        image_id: ImageId,
        image: &ImageGPU,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let buf =
            gpu::UniformBuf::new(ctx, "image_box".to_string(), mem::size_of::<ImageBoxUniform>());
        Self {
            bind_group: ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("image_box"),
                layout: &ctx.shared.bind_group_layouts.image_box,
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

    pub fn sync(
        &mut self,
        ctx: &gpu::Context,
        id: ImageBoxId,
        image_box: &mut ImageBox,
        selected: bool,
        depth_slot: f32,
    ) {
        if image_box.is_dirty || self.selected != selected || self.depth_slot != depth_slot {
            self.buf.update(ctx, &[ImageBoxUniform::new(id, image_box, selected, depth_slot)]);
            self.selected = selected;
            self.depth_slot = depth_slot;
            image_box.is_dirty = false;
        }
    }

    pub fn bind(&self, render_pass: &mut wgpu::RenderPass) {
        render_pass.set_bind_group(BindGroup::ImageBox.value(), &self.bind_group, &[]);
    }
}

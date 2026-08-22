use pp_editor::tool::{RotateTool, ScaleTool};

use crate::gpu::{self, shared::bind_group_layouts::BindGroup};

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct RotateToolUniform {
    pub center_pos: [f32; 2],
    pub curr_pos: [f32; 2],
}

impl RotateToolUniform {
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

/// The pivot-to-cursor guide line.
///
/// Shared with the scale tool, which needs exactly the same overlay: a dashed
/// line from the point the gesture turns about out to where the mouse is.
#[derive(Debug, Clone)]
pub struct RotateToolGPU {
    buf: gpu::UniformBuf,
    pub bind_group: wgpu::BindGroup,
}

impl RotateToolGPU {
    pub fn create_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tool.rotate"),
            entries: &[RotateToolUniform::bind_group_layout_entry(0)],
        })
    }

    pub fn new(ctx: &gpu::Context) -> Self {
        let buf = gpu::UniformBuf::new(
            ctx,
            "tool.rotate".to_string(),
            std::mem::size_of::<RotateToolUniform>(),
        );
        Self {
            bind_group: ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("tool.rotate"),
                layout: &ctx.shared.bind_group_layouts.tool.rotate,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.binding_resource() }],
            }),
            buf,
        }
    }

    pub fn sync(&mut self, ctx: &gpu::Context, tool: &mut RotateTool) {
        if tool.is_dirty {
            self.update(ctx, tool.center_pos, tool.curr_pos);
            tool.is_dirty = false;
        }
    }

    pub fn sync_scale(&mut self, ctx: &gpu::Context, tool: &mut ScaleTool) {
        if tool.is_dirty {
            self.update(ctx, tool.center_pos, tool.curr_pos);
            tool.is_dirty = false;
        }
    }

    fn update(
        &mut self,
        ctx: &gpu::Context,
        center_pos: cgmath::Point2<f32>,
        curr_pos: Option<cgmath::Point2<f32>>,
    ) {
        self.buf.update(
            ctx,
            &[RotateToolUniform {
                center_pos: center_pos.into(),
                curr_pos: curr_pos.unwrap_or(center_pos).into(),
            }],
        );
    }

    pub fn bind(&self, render_pass: &mut wgpu::RenderPass) {
        render_pass.set_bind_group(BindGroup::Tool.value(), &self.bind_group, &[]);
    }
}

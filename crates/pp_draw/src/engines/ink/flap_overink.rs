use pp_core::MaterialId;

use crate::cache;
use crate::gpu;

use super::DepthClass;

/// `FlapOverinkProgram` bleeds a piece's ink out across the inner half of each
/// of its glue tabs.
///
/// It is a separate pipeline from `FlapsProgram` rather than a mode of it
/// because it samples a texture, and the texture lives in the material bind
/// group - which the plain flap pipelines' `mesh_overlays` layout doesn't carry.
#[derive(Debug)]
pub(super) struct FlapOverinkProgram {
    pipeline: wgpu::RenderPipeline,
}

impl FlapOverinkProgram {
    pub(super) fn new(ctx: &gpu::Context, sample_count: u32) -> Self {
        let shader =
            ctx.device.create_shader_module(wgpu::include_wgsl!("./shaders/flap_overink.wgsl"));
        Self {
            pipeline: ctx.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("ink3.flap_overink"),
                layout: Some(&ctx.shared.pipeline_layouts.mesh_surface),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: cache::MeshGPU::BATCH_BUFFER_LAYOUT_FLAP_OVERINK,
                    compilation_options: DepthClass::FlapOverink.compilation_options(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: ctx.view_format,
                        // The bleed fades out rather than ending on a hard edge,
                        // so unlike every other flap pipeline it has to blend.
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    unclipped_depth: false,
                    conservative: false,
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: gpu::Texture::DEPTH_FORMAT,
                    // Reads the depth buffer so faces still cover the tabs they
                    // overlap, but writes nothing: it is translucent, and letting
                    // it occlude would depend on the order the tabs happen to be
                    // drawn in.
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: sample_count,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                multiview_mask: None,
                cache: None,
            }),
        }
    }

    /// Writes the overink draw commands for one material's tabs
    pub(super) fn draw_piece_mesh_with_material(
        &self,
        ctx: &gpu::Context,
        render_pass: &mut wgpu::RenderPass,
        mesh: &cache::MeshGPU,
        material_id: &MaterialId,
    ) {
        render_pass.set_pipeline(&self.pipeline);
        mesh.draw_piece_flap_overink(ctx, render_pass, material_id);
    }
}

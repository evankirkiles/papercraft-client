use crate::cache::placed_quad::PlacedQuadGPU;
use crate::gpu;

use super::DepthClass;

/// `ImageProgram` renders the images the user placed on the pages.
///
/// One draw per box rather than one instanced draw for all of them: each box
/// samples its own texture, and a texture binding can't vary per instance.
/// Documents have a handful of images, not thousands.
#[derive(Debug)]
pub struct ImageProgram {
    pipeline: wgpu::RenderPipeline,
}

impl ImageProgram {
    pub(super) fn new(ctx: &gpu::Context, sample_count: u32) -> Self {
        let shader = ctx.device.create_shader_module(wgpu::include_wgsl!("./shaders/image.wgsl"));
        Self {
            pipeline: ctx.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("ink.image"),
                layout: Some(&ctx.shared.pipeline_layouts.placed_quad),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: wgpu::VertexFormat::Float32x2.size(),
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &[wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: 0,
                            shader_location: 0,
                        }],
                    })],
                    compilation_options: DepthClass::Image.compilation_options(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: ctx.view_format,
                        // Images routinely have an alpha channel - a logo
                        // dropped onto a piece has to let the piece through.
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
                    // Translucent, so the pieces underneath have to survive:
                    // writing depth here would punch a hole in whatever the
                    // image's transparent margins cover.
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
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

    pub(super) fn draw(
        &self,
        ctx: &gpu::Context,
        render_pass: &mut wgpu::RenderPass,
        quad: &PlacedQuadGPU,
    ) {
        render_pass.set_pipeline(&self.pipeline);
        render_pass.set_vertex_buffer(0, ctx.shared.buffers.rect.slice(..));
        quad.bind(render_pass);
        render_pass.draw(0..4, 0..1);
    }
}

use crate::cache::placed_quad::PlacedQuadGPU;
use crate::engines::ink::DepthClass;
use crate::gpu;
use crate::select;

/// Draws layout images into the select buffer, so clicking one picks it.
///
/// Unlike the on-screen pass this *does* write depth: an image on top of a piece
/// has to shadow that piece's elements, or the click would fall through to
/// whatever is behind the picture the user can see.
#[derive(Debug)]
pub struct ImageProgram {
    pipeline: wgpu::RenderPipeline,
}

impl ImageProgram {
    pub(super) fn new(ctx: &gpu::Context) -> Self {
        let shader =
            ctx.device.create_shader_module(wgpu::include_wgsl!("../ink/shaders/image.wgsl"));
        Self {
            pipeline: ctx.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("select.image"),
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
                    entry_point: Some("fs_select"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: select::SELECT_TEX_FORMAT,
                        blend: None,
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
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: 1,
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

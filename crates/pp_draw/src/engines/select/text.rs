use crate::cache::text_box::TextBoxGPU;
use crate::engines::ink::DepthClass;
use crate::gpu;
use crate::select;

/// Draws text into the select buffer, so clicking it picks it.
///
/// One quad over the box's whole footprint, not one per glyph: hit-testing the
/// glyph coverage would mean having to click the stroke of a letter, which is
/// no way to grab a line of 8pt text. The trade is that the transparent margin
/// around the words is clickable too - the same trade an image box makes.
///
/// Unlike the on-screen pass this *does* write depth: text over a piece has to
/// shadow that piece's elements, or the click would fall through to whatever is
/// behind the words the user can see.
#[derive(Debug)]
pub struct TextProgram {
    pipeline: wgpu::RenderPipeline,
}

impl TextProgram {
    pub(super) fn new(ctx: &gpu::Context) -> Self {
        let shader =
            ctx.device.create_shader_module(wgpu::include_wgsl!("../ink/shaders/text.wgsl"));
        Self {
            pipeline: ctx.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("select.text"),
                layout: Some(&ctx.shared.pipeline_layouts.placed_quad),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_box"),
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
        text_box: &TextBoxGPU,
    ) {
        if text_box.is_empty() {
            return;
        }
        render_pass.set_pipeline(&self.pipeline);
        render_pass.set_vertex_buffer(0, ctx.shared.buffers.rect.slice(..));
        text_box.bind(render_pass);
        render_pass.draw(0..4, 0..1);
    }
}

use crate::cache::text_box::{GlyphInstance, TextBoxGPU};
use crate::gpu;

use super::DepthClass;

/// `TextProgram` renders the text the user placed on the pages.
///
/// Two pipelines over one shader. The glyph pipeline is instanced - one quad
/// per glyph, all out of the shared atlas - and the frame pipeline draws the
/// selection outline over the box's whole footprint, which per-glyph quads have
/// no way to know the extent of.
#[derive(Debug)]
pub struct TextProgram {
    glyphs: wgpu::RenderPipeline,
    frame: wgpu::RenderPipeline,
}

impl TextProgram {
    pub(super) fn new(ctx: &gpu::Context, sample_count: u32) -> Self {
        let shader = ctx.device.create_shader_module(wgpu::include_wgsl!("./shaders/text.wgsl"));
        let unit_quad = wgpu::VertexBufferLayout {
            array_stride: wgpu::VertexFormat::Float32x2.size(),
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            }],
        };
        // Text shares the images' depth class: both are decorations stamped on
        // the printout, and `prepare_text_boxes` numbers their depth slots in
        // one sequence so text lands over a picture it overlaps.
        let compilation_options = DepthClass::Image.compilation_options();

        let pipeline =
            |label: &str, entry: &str, buffers: &[Option<wgpu::VertexBufferLayout>], vs: &str| {
                ctx.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&ctx.shared.pipeline_layouts.placed_quad),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some(vs),
                        buffers,
                        compilation_options: compilation_options.clone(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(entry),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: ctx.view_format,
                            // Glyph coverage is an alpha mask, so the paper and the
                            // artwork under the text have to show through it.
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
                        // Translucent, like the image pass: writing depth would
                        // punch a hole in whatever the glyphs' transparent
                        // surroundings cover.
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
                })
            };

        Self {
            glyphs: pipeline(
                "ink.text.glyphs",
                "fs_glyph",
                &[Some(unit_quad.clone()), Some(GlyphInstance::LAYOUT)],
                "vs_glyph",
            ),
            frame: pipeline("ink.text.frame", "fs_frame", &[Some(unit_quad)], "vs_box"),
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
        render_pass.set_vertex_buffer(0, ctx.shared.buffers.rect.slice(..));
        text_box.bind(render_pass);

        render_pass.set_pipeline(&self.glyphs);
        text_box.bind_instances(render_pass);
        render_pass.draw(0..4, 0..text_box.len());

        // The outline goes over the glyphs; the shader discards it entirely
        // when the box isn't selected or the theme has highlighting off.
        render_pass.set_pipeline(&self.frame);
        render_pass.draw(0..4, 0..1);
    }
}

use crate::{cache, cache::placed_quad::PlacedQuadGPU, gpu, select};

mod image;
mod lines;
mod points;
mod surface;
mod text;
mod tris;

#[derive(Debug)]
pub(crate) struct SelectEngine {
    points: points::PointsProgram,
    lines: lines::LinesProgram,
    tris: tris::TrisProgram,
    surface: surface::SurfaceProgram,
    image: image::ImageProgram,
    text: text::TextProgram,
}

impl SelectEngine {
    pub fn new(ctx: &gpu::Context) -> Self {
        Self {
            points: points::PointsProgram::new(ctx),
            lines: lines::LinesProgram::new(ctx),
            tris: tris::TrisProgram::new(ctx),
            surface: surface::SurfaceProgram::new(ctx),
            image: image::ImageProgram::new(ctx),
            text: text::TextProgram::new(ctx),
        }
    }

    pub fn draw_mesh(
        &self,
        ctx: &gpu::Context,
        render_pass: &mut wgpu::RenderPass,
        mesh: &cache::MeshGPU,
        mask: select::SelectionMask,
        xray: bool,
    ) {
        if mask.intersects(select::SelectionMask::VERTS) {
            self.points.draw_mesh(ctx, render_pass, mesh);
        }
        if mask.intersects(select::SelectionMask::EDGES) {
            self.lines.draw_mesh(ctx, render_pass, mesh);
        }
        if mask.intersects(select::SelectionMask::FACES | select::SelectionMask::PIECES) {
            self.tris.draw_mesh(ctx, render_pass, mesh);
        }
        if !xray {
            self.surface.draw_mesh(ctx, render_pass, mesh);
        }
    }

    pub fn draw_piece_mesh(
        &self,
        ctx: &gpu::Context,
        render_pass: &mut wgpu::RenderPass,
        mesh: &cache::MeshGPU,
        mask: select::SelectionMask,
    ) {
        if mask.intersects(select::SelectionMask::VERTS) {
            self.points.draw_piece_mesh(ctx, render_pass, mesh);
        }
        if mask.intersects(select::SelectionMask::EDGES) {
            self.lines.draw_piece_mesh(ctx, render_pass, mesh);
        }
        if mask.intersects(select::SelectionMask::FACES | select::SelectionMask::PIECES) {
            self.tris.draw_piece_mesh(ctx, render_pass, mesh);
        }
    }

    pub fn draw_placed_quad(
        &self,
        ctx: &gpu::Context,
        render_pass: &mut wgpu::RenderPass,
        quad: &PlacedQuadGPU,
    ) {
        self.image.draw(ctx, render_pass, quad);
    }

    pub fn draw_text_box(
        &self,
        ctx: &gpu::Context,
        render_pass: &mut wgpu::RenderPass,
        text_box: &crate::cache::text_box::TextBoxGPU,
    ) {
        self.text.draw(ctx, render_pass, text_box);
    }
}

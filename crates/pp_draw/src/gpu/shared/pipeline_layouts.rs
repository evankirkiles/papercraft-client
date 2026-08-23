use super::bind_group_layouts::SharedBindGroupLayouts;

/// Shared pipeline layouts to re-use to avoid needing to update bind group
/// descriptions everywhere.
#[derive(Debug)]
pub struct SharedPipelineLayouts {
    pub mesh_surface: wgpu::PipelineLayout,
    pub mesh_overlays: wgpu::PipelineLayout,
    /// Used by the folding grid and the bounds wireframe, neither of which
    /// bind a per-mesh `piece` transform since they operate in world space.
    pub grid_and_bounds: wgpu::PipelineLayout,
    /// Used by layout images, whose bind group carries both their placement and
    /// the texture they sample - they aren't part of any mesh or material.
    pub placed_quad: wgpu::PipelineLayout,
}

impl SharedPipelineLayouts {
    pub fn new(device: &wgpu::Device, bind_group_layouts: &SharedBindGroupLayouts) -> Self {
        Self {
            mesh_surface: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("mesh_surface"),
                bind_group_layouts: &[
                    &bind_group_layouts.settings,
                    &bind_group_layouts.viewport,
                    &bind_group_layouts.piece,
                    &bind_group_layouts.material,
                ],
                push_constant_ranges: &[],
            }),
            mesh_overlays: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("mesh_overlays"),
                bind_group_layouts: &[
                    &bind_group_layouts.settings,
                    &bind_group_layouts.viewport,
                    &bind_group_layouts.piece,
                ],
                push_constant_ranges: &[],
            }),
            grid_and_bounds: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("grid_and_bounds"),
                bind_group_layouts: &[
                    &bind_group_layouts.settings,
                    &bind_group_layouts.viewport,
                    &bind_group_layouts.bounds,
                ],
                push_constant_ranges: &[],
            }),
            placed_quad: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("placed_quad"),
                bind_group_layouts: &[
                    &bind_group_layouts.settings,
                    &bind_group_layouts.viewport,
                    &bind_group_layouts.placed_quad,
                ],
                push_constant_ranges: &[],
            }),
        }
    }
}

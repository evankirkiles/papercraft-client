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
                    Some(&bind_group_layouts.settings),
                    Some(&bind_group_layouts.viewport),
                    Some(&bind_group_layouts.piece),
                    Some(&bind_group_layouts.material),
                ],
                immediate_size: 0,
            }),
            mesh_overlays: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("mesh_overlays"),
                bind_group_layouts: &[
                    Some(&bind_group_layouts.settings),
                    Some(&bind_group_layouts.viewport),
                    Some(&bind_group_layouts.piece),
                ],
                immediate_size: 0,
            }),
            grid_and_bounds: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("grid_and_bounds"),
                bind_group_layouts: &[
                    Some(&bind_group_layouts.settings),
                    Some(&bind_group_layouts.viewport),
                    Some(&bind_group_layouts.bounds),
                ],
                immediate_size: 0,
            }),
            placed_quad: device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("placed_quad"),
                bind_group_layouts: &[
                    Some(&bind_group_layouts.settings),
                    Some(&bind_group_layouts.viewport),
                    Some(&bind_group_layouts.placed_quad),
                ],
                immediate_size: 0,
            }),
        }
    }
}

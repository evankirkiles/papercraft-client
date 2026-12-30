use cache::{viewport::BindableViewport, DrawCache};
use pp_core::measures::Dimensions;
use select::{SelectionQueryArea, SelectionQueryResult};
use std::iter;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use wgpu::util::new_instance_with_webgpu_detection;

mod cache;
mod draw;
mod gpu;

pub mod engines;
pub mod print;
pub mod select;

#[derive(Debug)]
pub struct Renderer<'window> {
    /// Common context shared for all GPU operations (device, surface)
    pub ctx: gpu::Context<'window>,
    // Textures used as attachments in pipelines
    textures: RendererAttachmentTextures,
    /// The storage manager for all updatable GPU resources (mesh, materials)
    draw_cache: cache::DrawCache,

    /// Manages querying the GPU for pixels containing element indices to select
    select: select::SelectManager,

    /// The core renderer for viewport content (2D and 3D)
    engine_ink: engines::ink::InkEngine,
    /// Renderer for overlays, basically non-mesh things
    engine_overlay: engines::overlay::OverlayEngine,

    /// The x-ray setting the cached select buffer was rendered under. Unlike
    /// geometry and cameras, x-ray has no dirty flag of its own, so we diff it.
    select_is_xray: bool,

    /// Set once the GPU device is gone, along with everything allocated on it
    is_lost: Arc<AtomicBool>,
}

impl<'window> Renderer<'window> {
    // Initializes the GPU surface and creates the different engines needed to
    // render views of the screen.
    pub async fn new(
        window: impl Into<wgpu::SurfaceTarget<'window>>,
        width: u32,
        height: u32,
    ) -> Self {
        let instance = new_instance_with_webgpu_detection(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU | wgpu::Backends::GL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        })
        .await;

        let surface = instance.create_surface(window).unwrap();
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })
            .await
            .unwrap();
        adapter.get_downlevel_capabilities();

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits {
                    // TODO: Abstract this into its own config class
                    max_buffer_size: adapter.limits().max_buffer_size,
                    max_texture_dimension_2d: adapter.limits().max_texture_dimension_2d,
                    ..wgpu::Limits::downlevel_webgl2_defaults()
                },
                label: None,
                default_queue: Default::default(),
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                trace: wgpu::Trace::Off,
                memory_hints: Default::default(),
            })
            .await
            .unwrap();

        // Unhandled, an error is fatal to the whole app, even when all it cost us
        // was one draw call
        device.on_uncaptured_error(Arc::new(|err: wgpu::Error| log::error!("GPU error: {err}")));
        let is_lost = Arc::new(AtomicBool::new(false));
        device.set_device_lost_callback({
            let is_lost = is_lost.clone();
            move |reason, message| {
                log::warn!("GPU device lost ({reason:?}): {message}");
                is_lost.store(true, Ordering::Relaxed);
            }
        });

        let surface_caps = surface.get_capabilities(&adapter);
        let mut format = surface_caps
            .formats
            .iter()
            .find(|f| f.has_srgb_suffix())
            .copied()
            .unwrap_or(surface_caps.formats[0]);
        let mut view_format = format;
        let mut clear_color = wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

        // If running on WebGPU, use SRGB textures even for non-SRGB surface,
        // and use a different "clear" color as WebGPU canvases seems to be opaque.
        // In the future, we should make SRGB an optional thing.
        if adapter.get_downlevel_capabilities().is_webgpu_compliant() {
            format = format.remove_srgb_suffix();
            view_format = format.add_srgb_suffix();
            clear_color = wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
        }

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width,
            height,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: surface_caps.alpha_modes[0],
            view_formats: vec![view_format],
            desired_maximum_frame_latency: 2,
        };

        // Store the above GPU abstractions into a single context object we
        // can pass around in the future.
        let ctx = gpu::Context::new(device, config, surface, queue, clear_color);

        Self {
            select: select::SelectManager::new(&ctx),
            textures: RendererAttachmentTextures::create(&ctx),
            draw_cache: DrawCache::new(&ctx),
            engine_ink: engines::ink::InkEngine::new(&ctx, (&ctx.settings.msaa_level).into()),
            engine_overlay: engines::overlay::OverlayEngine::new(&ctx),
            select_is_xray: false,
            is_lost,
            ctx,
        }
    }

    /// Whether the GPU device was lost, e.g. to a driver reset. Nothing can be
    /// drawn from then on, and the renderer needs to be replaced.
    pub fn is_lost(&self) -> bool {
        self.is_lost.load(Ordering::Relaxed)
    }

    /// Flags everything as needing to be uploaded again, for a renderer which is
    /// taking over from another. Meshes and materials aren't included, as they
    /// always upload the first time they're seen.
    pub fn mark_all_dirty(state: &mut pp_core::State, editor: &mut pp_editor::Editor) {
        state.meshes.values_mut().for_each(|mesh| mesh.uniform_dirty = true);
        state.image_boxes.values_mut().for_each(|image_box| image_box.is_dirty = true);
        state.text_boxes.values_mut().for_each(|text_box| text_box.is_dirty = true);
        state.printing.is_dirty = true;
        state.printing.elem_dirty = true;
        editor.preferences.is_dirty = true;
        // Cameras are uploaded along with their viewport's bounds
        editor.layout.viewports.values_mut().for_each(|viewport| viewport.bounds.is_dirty = true);
    }

    /// Whether anything the select pass would rasterize has changed since the
    /// cached select buffer was rendered.
    ///
    /// Note that selection changes deliberately don't count. They don't move
    /// any geometry, and the paint tool mutates the selection on every pointer
    /// move while relying on the captured buffer staying put underneath it.
    fn select_is_stale(&self, state: &pp_core::State, editor: &pp_editor::Editor) -> bool {
        // X-ray decides whether surfaces occlude, so it changes what wins each pixel
        if editor.state.is_xray != self.select_is_xray {
            return true;
        }
        let geometry_changed = state.meshes.values().any(|mesh| {
            !mesh.elem_dirty.is_empty() || !mesh.index_dirty.is_empty() || mesh.uniform_dirty
        });
        let view_changed = editor
            .layout
            .viewports
            .values()
            .any(|viewport| viewport.bounds.is_dirty || viewport.camera_is_dirty());
        // Moving an image changes what a click hits, and an image occludes the
        // elements beneath it in the select buffer, so a dragged picture
        // invalidates it just as moved geometry does.
        let images_changed = state.image_boxes.values().any(|image_box| image_box.is_dirty);
        let text_changed = state.text_boxes.values().any(|text_box| text_box.is_dirty);
        geometry_changed || view_changed || images_changed || text_changed
    }

    /// Synchronizes the DrawCache with the App's current state.
    pub fn prepare(
        &mut self,
        state: &mut pp_core::State,
        editor: &mut pp_editor::Editor,
        text: &mut pp_text::TextSystem,
    ) {
        // Must happen before the prepare_* calls below, which consume the very
        // dirty flags this reads
        if self.select_is_stale(state, editor) {
            self.select.invalidate();
        }
        self.select_is_xray = editor.state.is_xray;

        self.draw_cache.prepare_meshes(&self.ctx, state);
        self.draw_cache.prepare_materials(&self.ctx, state);
        self.draw_cache.prepare_image_boxes(&self.ctx, state);
        self.draw_cache.prepare_text_boxes(&self.ctx, state, text);
        self.draw_cache.prepare_print(&self.ctx, state);
        self.draw_cache.prepare_settings(&self.ctx, editor);
        self.draw_cache.prepare_viewports(&self.ctx, editor);
        self.draw_cache.prepare_tool(&self.ctx, editor);
        let bounds = self.draw_cache.prepare_bounds(&self.ctx, state);
        editor.sync_camera_bounds(bounds.bounding_radius());
    }

    /// Draws all of the renderables to the screen in each viewport
    pub fn render(&self, state: &pp_core::State, editor: &pp_editor::Editor) {
        use wgpu::CurrentSurfaceTexture;
        let output = match self.ctx.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(output) | CurrentSurfaceTexture::Suboptimal(output) => {
                output
            }
            // Try again next frame
            CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                self.ctx.configure_surface();
                return;
            }
            CurrentSurfaceTexture::Timeout
            | CurrentSurfaceTexture::Occluded
            | CurrentSurfaceTexture::Validation => return,
        };
        let view = output.texture.create_view(&wgpu::TextureViewDescriptor {
            format: (self.ctx.view_format != self.ctx.config.format)
                .then_some(self.ctx.view_format),
            ..Default::default()
        });
        let mut encoder = self
            .ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("draw") });

        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("draw"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: if self.ctx.settings.msaa_level != gpu::settings::MSAALevel::None {
                        &self.textures.color.view
                    } else {
                        &view
                    },
                    depth_slice: None,
                    resolve_target: (self.ctx.settings.msaa_level
                        != gpu::settings::MSAALevel::None)
                        .then_some(&view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(self.ctx.clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.textures.depth.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });

            // Iterate the active viewports and render their corresponding items
            self.draw_cache.settings.bind(&mut render_pass);
            self.draw_cache.viewports.iter().for_each(|(v_id, viewport)| {
                use cache::viewport::ViewportGPU;
                viewport.bind(&mut render_pass);
                match viewport {
                    ViewportGPU::Folding(_) => self.draw_folding(
                        &editor.state.selection_mode,
                        editor.state.is_xray,
                        &mut render_pass,
                    ),
                    ViewportGPU::Cutting(_) => {
                        self.draw_cutting(&editor.state.selection_mode, &mut render_pass)
                    }
                }
                self.draw_cache.active_tool.as_ref().filter(|tool| tool.viewport == v_id).inspect(
                    |tool| {
                        self.engine_overlay.draw_tool(&self.ctx, &mut render_pass, &tool.tool);
                    },
                );
            });
        }

        self.ctx.queue.submit(iter::once(encoder.finish()));
        self.ctx.queue.present(output);
    }

    /// Queries the selection manager to prepare the supplied rect.
    ///
    /// `is_xray` comes from the caller rather than the cached `select_is_xray`
    /// so a query made in the same frame the setting was toggled still renders
    /// under the mode the user is actually looking at.
    pub fn select_query<F: Fn(&SelectionQueryArea, &SelectionQueryResult) + 'static>(
        &mut self,
        area: select::SelectionQueryArea,
        is_xray: bool,
        callback: Box<F>,
    ) -> Result<(), select::SelectionQueryError> {
        // `prepare` only sees the toggle once a frame, so drop a buffer captured
        // under the other mode before it can be reused for this query
        if is_xray != self.select_is_xray {
            self.select.invalidate();
            self.select_is_xray = is_xray;
        }
        self.select.query(&self.ctx, &self.draw_cache, area, is_xray, callback)
    }

    /// Discards any cached selection buffer so the next query re-renders it.
    pub fn select_invalidate(&mut self) {
        self.select.invalidate();
    }

    /// Polls the select engine to see if there are any fulfilled selection queries.
    /// If there are, this will register their completion and perform any
    /// selection actions they were queried with.
    pub fn select_poll(&mut self) {
        self.select.poll(&self.ctx);
    }

    /// Updates the GPUContext for new dimensions. The editor's own layout must
    /// already have been resized to match.
    pub fn resize(&mut self, dimensions: &Dimensions<u32>, editor: &mut pp_editor::Editor) {
        if dimensions.width > 0 && dimensions.height > 0 {
            self.ctx.resize(dimensions);
            self.select.resize(&self.ctx);
            self.textures = RendererAttachmentTextures::create(&self.ctx);
            // A selection query can arrive before the next frame, and WebGL
            // rejects viewports which overflow the newly-sized textures
            self.draw_cache.prepare_viewports(&self.ctx, editor);
        }
    }
}

#[derive(Debug)]
struct RendererAttachmentTextures {
    // Display textures (maybe MSAA)
    color: gpu::Texture,
    depth: gpu::Texture,
}

impl RendererAttachmentTextures {
    fn create(ctx: &gpu::Context) -> Self {
        Self {
            color: gpu::Texture::new(
                ctx,
                wgpu::TextureDescriptor {
                    label: Some("renderer.color"),
                    mip_level_count: 1,
                    sample_count: (&ctx.settings.msaa_level).into(),
                    dimension: wgpu::TextureDimension::D2,
                    format: ctx.view_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                    size: wgpu::Extent3d {
                        width: ctx.config.width,
                        height: ctx.config.height,
                        depth_or_array_layers: 1,
                    },
                },
            ),
            depth: gpu::Texture::new(
                ctx,
                wgpu::TextureDescriptor {
                    label: Some("renderer.depth"),
                    mip_level_count: 1,
                    sample_count: (&ctx.settings.msaa_level).into(),
                    dimension: wgpu::TextureDimension::D2,
                    format: gpu::Texture::DEPTH_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                    size: wgpu::Extent3d {
                        width: ctx.config.width,
                        height: ctx.config.height,
                        depth_or_array_layers: 1,
                    },
                },
            ),
        }
    }
}

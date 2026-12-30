use bitflags::bitflags;
use cgmath::Point2;
use pp_core::measures::Rect;
use std::fmt::Debug;
use std::{cell::RefCell, iter, rc::Rc};

use crate::cache;
use crate::cache::viewport::BindableViewport;
use crate::engines::select::SelectEngine;
use crate::gpu;

bitflags! {
    /// A mask of items to render for selection in the buffer
    #[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
    pub struct SelectionMask: u8 {
        const VERTS = 1 << 0;
        const EDGES = 1 << 1;
        const FACES = 1 << 2;
        const PIECES = 1 << 3;
        /// Images the user placed on the pages. Unlike the mesh masks this is
        /// set in every selection mode - an image is a single object, with no
        /// vert / edge / face granularity to pick between.
        const IMAGE_BOXES = 1 << 4;
        /// Text placed on the pages. Set in every selection mode, for the same
        /// reason images are.
        const TEXT_BOXES = 1 << 5;
    }
}

impl SelectionMask {
    /// The mesh element kinds, i.e. everything a selection *mode* chooses
    /// between. Exactly one of these is set in a query's mask; images ride
    /// alongside whichever it is, and callers reading a pixel back strip them
    /// off with this before asking which kind of element they queried for.
    pub const ELEMENTS: Self =
        Self::VERTS.union(Self::EDGES).union(Self::FACES).union(Self::PIECES);
}

/// The [`PixelData::f_id`] of a select-buffer pixel belonging to a layout image
/// rather than to a mesh element. `mesh_id` then holds the
/// [`pp_core::ImageBoxId`], and `el_id` is unused.
///
/// A face index is a position in a mesh's face list, so this is not a value any
/// real face can take. Written into the select buffer by `image.wgsl`, which
/// takes it from the quad's uniform rather than hardcoding it.
pub const PIXEL_KIND_IMAGE_BOX: u32 = u32::MAX;

/// The [`PixelData::f_id`] of a pixel belonging to a text box, with
/// `mesh_id` holding the [`pp_core::TextBoxId`]. Neighbours
/// [`PIXEL_KIND_IMAGE_BOX`] at the top of the range, out of reach of any real
/// face index for the same reason.
pub const PIXEL_KIND_TEXT_BOX: u32 = u32::MAX - 1;

/// An area on which to perform a selection action
#[derive(Debug, Copy, Clone)]
pub struct SelectionRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Once the selection query is ready, what should we do to it?
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd)]
pub enum SelectImmediateAction {
    /// Select the valid pixel for selection nearest to the center
    Nearest,
    /// Toggle the selection state of the pixel nearest to the center
    NearestToggle,
    /// Select everything in the queried region
    All,
}

#[derive(Debug, Copy, Clone)]
pub struct SelectionQueryArea {
    pub rect: Rect<u32>,
    pub mask: SelectionMask,
}

pub type SelectionPixelData = Vec<(Point2<f32>, PixelData)>;

/// A single query submitted to the GPU to populate the
pub struct SelectionQuery<'a> {
    pub area: SelectionQueryArea,
    pub callback: Option<&'a mut dyn Fn(&SelectionPixelData)>,
}

impl<'a> Debug for SelectionQuery<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SelectionQuery").field("area", &self.area).finish()
    }
}

impl SelectionQueryArea {
    fn contains(&self, other: &SelectionQueryArea) -> bool {
        self.mask.contains(other.mask) && self.rect.contains_rect(&other.rect)
    }
}

/// The final results of a GPU selection query
#[derive(Debug, Clone)]
pub struct SelectionQueryResult {
    pub area: SelectionQueryArea,
    pub pixels: SelectionPixelData,
}

impl SelectionQueryResult {
    /// Every hit pixel falling inside the given circle.
    ///
    /// `pixels` is collected in raster order, so it is sorted by `(y, x)`. That
    /// lets us binary-search down to just the rows the circle spans instead of
    /// walking the whole buffer, which matters when the query area is the full
    /// canvas (as it is for the paint tool) rather than a small drag rect.
    pub fn pixels_in_circle(
        &self,
        center: Point2<f32>,
        radius: f32,
    ) -> impl Iterator<Item = &PixelData> {
        let first = self.pixels.partition_point(|(pos, _)| pos.y < center.y - radius);
        let last = self.pixels.partition_point(|(pos, _)| pos.y <= center.y + radius);
        let radius_sq = radius * radius;
        self.pixels[first..last].iter().filter_map(move |(pos, pixel)| {
            let (dx, dy) = (pos.x - center.x, pos.y - center.y);
            (dx * dx + dy * dy <= radius_sq).then_some(pixel)
        })
    }
}

#[derive(Debug)]
pub enum SelectionQueryError {
    QueryInFlight,
}

/// Represents whether a selection query is currently being processed.
#[derive(Debug, Clone)]
enum SelectManagerQueryState {
    /// There are no results to reuse, and the select buffer is free
    Empty,
    /// A selection query was submitted to the GPU and is being read back
    InFlight(SelectionQueryArea),
    /// The results of the last query, already copied out of the select buffer
    Ready(SelectionQueryResult),
}

pub type SelectionCallback = dyn Fn(&SelectionQueryArea, &SelectionQueryResult);
pub(super) struct SelectManager {
    /// The rendering engine for drawing into the select textures
    pub(crate) select_engine: SelectEngine,
    /// The GPU textures the select engine renders into
    textures: SelectManagerAttachmentTextures,

    /// The GPU buffer the texture is copied into, later maps to a CPU buffer
    select_buf: wgpu::Buffer,
    /// The state of reading back from the buffer. Rc/RefCell'ed because the
    /// 'static callback of `map_async` writes the results into it.
    query_state: Rc<RefCell<SelectManagerQueryState>>,
    /// Callbacks to execute once the selection query completes
    query_callbacks: Vec<(SelectionQueryArea, Box<SelectionCallback>)>,
}

impl Debug for SelectManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SelectManager")
            .field("select_engine", &self.select_engine)
            .field("textures", &self.textures)
            .field("select_buf", &self.select_buf)
            .field("query_state", &self.query_state)
            .finish()
    }
}

impl SelectManager {
    pub(super) fn new(ctx: &gpu::Context) -> Self {
        let textures = SelectManagerAttachmentTextures::create(ctx);
        let select_buf = textures.get_buf(ctx);
        Self {
            select_engine: SelectEngine::new(ctx),
            textures,
            select_buf,
            query_state: Rc::new(RefCell::new(SelectManagerQueryState::Empty)),
            query_callbacks: Vec::new(),
        }
    }

    /// Queries for `ID`s of element drawn within the supplied rect
    ///
    /// Note that this depends on a asynchronous process of draw calls, texture to
    /// buffer copying, and then buffer mapping to get the data from the GPU to
    /// the CPU. For this reason, you must pass your operation as a command
    /// alongside an event loop - once the GPU marks the buffer as mapped and
    /// ready to be used, an event will be emitted onto the event loop for
    /// further processing.
    pub(crate) fn query<F: Fn(&SelectionQueryArea, &SelectionQueryResult) + 'static>(
        &mut self,
        ctx: &gpu::Context,
        draw_cache: &cache::DrawCache,
        area: SelectionQueryArea,
        is_xray: bool,
        callback: Box<F>,
    ) -> Result<(), SelectionQueryError> {
        // An empty rect has nothing to read back, and the readback arithmetic
        // assumes at least one row exists
        if !area.rect.has_area() {
            return Ok(());
        }
        let query_state = self.query_state.borrow().clone();
        match query_state.clone() {
            // If there is nothing in the select buffer, we're free to use it
            SelectManagerQueryState::Empty => {}
            // If the select buffer has already been queried, we can try to queue
            // the callback up for execution if it's within the area. Otherwise,
            // we can't really do anything, so Error out.
            SelectManagerQueryState::InFlight(curr_area) => {
                if curr_area.contains(&area) {
                    self.query_callbacks.push((area, callback));
                    return Ok(());
                }
                return Err(SelectionQueryError::QueryInFlight);
            }
            // If the last results already cover this area, we can just re-use them
            // and not have to take the hit of another GPU query.
            SelectManagerQueryState::Ready(SelectionQueryResult { area: curr_area, .. }) => {
                if curr_area.contains(&area) {
                    // "Poll" synchronously to immediately execute the callback
                    self.query_callbacks.push((area, callback));
                    self.poll(ctx);
                    return Ok(());
                }
            }
        };

        // At this point, we know we need to re-query the GPU for a new selection buffer.
        // Begin render pass to draw into the selection buffer
        self.query_callbacks.push((area, callback));
        let SelectionQueryArea { rect, mask } = area;
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("select") });
        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("select"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.textures.idx.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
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
            draw_cache.settings.bind(&mut render_pass);
            draw_cache.viewports.iter().for_each(|(_, viewport)| {
                use cache::viewport::ViewportGPU;
                // Scissor to the part of the query rect this viewport actually
                // covers. `set_viewport` only remaps coordinates, so without
                // this a viewport's geometry can rasterize over its neighbours
                // and be picked up by a query that never touched it.
                let Some(scissor) = viewport.area().intersect(&rect.into()) else { return };
                let scissor: Rect<u32> = scissor.into();
                if !scissor.has_area() {
                    return;
                }
                render_pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
                viewport.bind(&mut render_pass);
                match viewport {
                    ViewportGPU::Folding(_) => {
                        self.draw_folding(ctx, draw_cache, mask, is_xray, &mut render_pass)
                    }
                    ViewportGPU::Cutting(_) => {
                        self.draw_cutting(ctx, draw_cache, mask, &mut render_pass)
                    }
                }
            });
        }

        // After render pass completes, copy the desired region of the texture
        // into the select buf, all still on the GPU
        let block_size = self.textures.block_size;
        let bytes_per_row = self.textures.idx.texture.width() * block_size;
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                aspect: wgpu::TextureAspect::All,
                texture: &self.textures.idx.texture,
                origin: wgpu::Origin3d { x: rect.x, y: rect.y, z: 0 },
                mip_level: 0,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.select_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: (rect.y * bytes_per_row + rect.x * block_size).into(),
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(self.textures.idx.texture.height()),
                },
            },
            wgpu::Extent3d { width: rect.width, height: rect.height, depth_or_array_layers: 1 },
        );

        // Mapping is queued behind the submission, so it resolves once the copy
        // is done.
        ctx.queue.submit(iter::once(encoder.finish()));
        self.query_state.replace(SelectManagerQueryState::InFlight(area));
        self.read_back(area);
        Ok(())
    }

    /// Requests the select buffer be mapped into the CPU, moving to `Ready` with
    /// the pixels in `area` once it is.
    fn read_back(&self, area: SelectionQueryArea) {
        let tex_width = self.textures.idx.texture.width();
        let tex_block_size = self.textures.block_size;
        // The callback owns the buffer and state it was started with. `resize`
        // swaps both out, so a late callback can't touch their replacements.
        let query_state = self.query_state.clone();
        let select_buf = self.select_buf.clone();
        self.select_buf.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            // On successful CPU-side mapping, calculate the final pixel data
            let start_idx = (area.rect.y * tex_width + area.rect.x) * tex_block_size;
            // The last pixel of interest sits on the rect's *final* row, not one
            // row past it - going a full row further runs off the end of the
            // buffer whenever the rect reaches the bottom of the texture.
            let end_idx =
                ((area.rect.y + area.rect.height - 1) * tex_width + area.rect.x + area.rect.width)
                    * tex_block_size;
            let bytes = result.ok().and_then(|_| {
                select_buf.get_mapped_range((start_idx as u64)..(end_idx as u64)).ok()
            });
            let Some(bytes) = bytes else {
                query_state.replace(SelectManagerQueryState::Empty);
                return;
            };
            let pixels: Vec<_> = bytes
                .chunks_exact(tex_block_size as usize)
                .zip(0u32..)
                .filter_map(move |(chunk, i)| {
                    let pixel_idx = start_idx / tex_block_size + i;
                    let pos = Point2 { x: pixel_idx % tex_width, y: pixel_idx / tex_width };
                    let pixel_data = bytemuck::from_bytes::<PixelData>(chunk);
                    // Mesh indices are offset by 1 for valid elements
                    (pixel_data.mesh_id != 0 && area.rect.contains(&pos))
                        .then_some((Point2 { x: pos.x as f32, y: pos.y as f32 }, *pixel_data))
                })
                .collect();
            // Unmapping panics while any view of the buffer is alive
            drop(bytes);
            select_buf.unmap();
            query_state
                .replace(SelectManagerQueryState::Ready(SelectionQueryResult { area, pixels }));
        });
    }

    /// Runs the callbacks of any query whose results have arrived.
    pub(super) fn poll(&mut self, ctx: &gpu::Context) {
        // Gives WebGL the chance to run the `map_async` callback. WebGPU runs it
        // from the browser's own event loop.
        if matches!(*self.query_state.borrow(), SelectManagerQueryState::InFlight(_)) {
            let _ = ctx.device.poll(wgpu::PollType::Poll);
        }
        if self.query_callbacks.is_empty() {
            return;
        }
        match &*self.query_state.borrow() {
            SelectManagerQueryState::Ready(result) => {
                self.query_callbacks.drain(..).for_each(|(area, callback)| callback(&area, result))
            }
            // The readback failed, so these have no results coming
            SelectManagerQueryState::Empty => self.query_callbacks.clear(),
            SelectManagerQueryState::InFlight(_) => {}
        }
    }

    /// Discards any cached results, forcing the next query to re-render rather
    /// than reuse them. Needed whenever something the buffer depends on changes
    /// underneath it, e.g. the selection mask.
    pub(super) fn invalidate(&mut self) {
        let mut query_state = self.query_state.borrow_mut();
        if matches!(*query_state, SelectManagerQueryState::Ready(_)) {
            *query_state = SelectManagerQueryState::Empty;
        }
    }

    /// Updates the GPUContext for new dimensions
    pub(super) fn resize(&mut self, ctx: &gpu::Context) {
        // Abandon any in-flight query: what it was pointing at has moved. We
        // can't wait for it, as only the browser's event loop can finish it.
        self.query_state = Rc::new(RefCell::new(SelectManagerQueryState::Empty));
        self.query_callbacks.clear();
        self.textures = SelectManagerAttachmentTextures::create(ctx);
        self.select_buf = self.textures.get_buf(ctx);
    }
}

#[derive(Debug)]
struct SelectManagerAttachmentTextures {
    // Object picking / select textures
    idx: gpu::Texture,
    depth: gpu::Texture,

    // The number of bytes in each pixel
    pub block_size: u32,
}

/// The format of the selection idx texture.
pub(crate) const SELECT_TEX_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;

/// The actual data stored in each pixel
#[repr(C)]
#[derive(Debug, Copy, Clone, bytemuck::Zeroable, bytemuck::Pod)]
pub struct PixelData {
    pub f_id: u32,    // (G) Face Id
    pub el_id: u32,   // (B) Edge / Vertex ID
    pub mesh_id: u64, // (A) Mesh ID
}

/// Rounds a number up to the nearest multiple of `align`
const fn align_up(num: u32, align: u32) -> u32 {
    ((num) + ((align) - 1)) & !((align) - 1)
}

impl SelectManagerAttachmentTextures {
    fn create(ctx: &gpu::Context) -> Self {
        // Align the width of the image up to a 256-byte alignment per row, as
        // required to use `copy_texture_to_buffer`. This will not affect the
        // final image, as we always set the viewport before rendering.
        let block_size = SELECT_TEX_FORMAT.block_copy_size(None).unwrap();
        let size = wgpu::Extent3d {
            width: align_up(ctx.config.width * block_size, wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
                / block_size,
            height: ctx.config.height,
            depth_or_array_layers: 1,
        };
        Self {
            idx: gpu::Texture::new(
                ctx,
                wgpu::TextureDescriptor {
                    label: Some("select.idx"),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: SELECT_TEX_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                    size,
                },
            ),
            depth: gpu::Texture::new(
                ctx,
                wgpu::TextureDescriptor {
                    label: Some("select.depth"),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: gpu::Texture::DEPTH_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                    size,
                },
            ),
            block_size,
        }
    }

    /// Returns a corresponding buf to be copied into from the texture
    fn get_buf(&self, ctx: &gpu::Context) -> wgpu::Buffer {
        ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("select.idx_buf"),
            size: (self.depth.texture.width() * self.depth.texture.height() * self.block_size)
                .into(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        })
    }
}

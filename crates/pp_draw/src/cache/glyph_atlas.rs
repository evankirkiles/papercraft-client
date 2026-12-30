//! One texture holding every glyph currently on the pages.
//!
//! Text is drawn as one quad per glyph, each sampling a rectangle of this
//! texture, rather than as one quad per box sampling a picture of the whole
//! string. That is what makes text stay sharp: a glyph is rasterized once, at
//! [`pp_text::RASTER_DPI`], and reused at every size the camera happens to show
//! it at - where a per-box raster had one fixed resolution and softened as soon
//! as the user zoomed past it.
//!
//! Keyed by cosmic-text's own [`CacheKey`], which already folds in the face, the
//! pixel size and the subpixel offset, so two boxes in the same font and size
//! share their glyphs and a document with a lot of text costs little more than
//! one with a little.

use std::collections::HashMap;

use cosmic_text::{CacheKey, FontSystem, SwashCache};
use etagere::{size2, BucketedAtlasAllocator};

use crate::gpu;

/// The atlas starts here and doubles as it fills.
const INITIAL_SIZE: u32 = 1024;

/// Where one rasterized glyph landed, and how to place it.
#[derive(Debug, Clone, Copy)]
pub struct AtlasGlyph {
    /// The glyph's rectangle in the atlas, in UV space.
    pub uv_min: [f32; 2],
    pub uv_max: [f32; 2],
    /// The glyph's size in layout pixels, which is also its size in texels.
    pub size_px: [f32; 2],
    /// Where the bitmap sits relative to the glyph's origin, from swash's
    /// placement: `left` rightward, `top` *upward* from the baseline.
    pub left: f32,
    pub top: f32,
}

/// The result of asking for a glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    /// It is in the atlas (or has no pixels, e.g. a space).
    Ready,
    /// The atlas had to grow, which threw away every previous placement. The
    /// caller has to start its pass over. See [`GlyphAtlas::ensure`].
    Repacked,
    /// It does not fit and never will - the atlas is already at the device's
    /// maximum texture size.
    Dropped,
}

pub struct GlyphAtlas {
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    allocator: BucketedAtlasAllocator,
    size: u32,
    /// The device's ceiling, past which growing is not an option.
    max_size: u32,
    /// Bumped every time the texture is recreated. A bind group is immutable
    /// and holds a view of the old texture, so an entry whose generation is
    /// behind has to be rebuilt rather than synced.
    generation: u32,
    /// Every glyph placed so far. `None` marks one with no pixels at all - a
    /// space - which is cached too so it isn't re-rasterized every frame.
    glyphs: HashMap<CacheKey, Option<AtlasGlyph>>,
}

/// Hand-written because `etagere`'s allocator is not `Debug`, and because the
/// interesting thing about an atlas is how full it is, not its free list.
impl std::fmt::Debug for GlyphAtlas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlyphAtlas")
            .field("size", &self.size)
            .field("generation", &self.generation)
            .field("glyphs", &self.glyphs.len())
            .finish_non_exhaustive()
    }
}

impl GlyphAtlas {
    pub fn new(ctx: &gpu::Context) -> Self {
        let max_size = ctx.device.limits().max_texture_dimension_2d;
        let size = INITIAL_SIZE.min(max_size);
        let (texture, view) = Self::create_texture(ctx, size);
        Self {
            texture,
            view,
            allocator: BucketedAtlasAllocator::new(size2(size as i32, size as i32)),
            size,
            max_size,
            generation: 0,
            glyphs: HashMap::new(),
        }
    }

    fn create_texture(ctx: &gpu::Context, size: u32) -> (wgpu::Texture, wgpu::TextureView) {
        // Coverage only: a glyph is an alpha mask, tinted by the box's colour in
        // the shader. Colour glyphs - emoji - are skipped rather than stored,
        // which is what keeps this one byte per texel instead of four.
        let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("glyph_atlas"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        (texture, view)
    }

    /// The atlas's current side length, in texels.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// How many times the texture has been recreated; see [`Self::generation`].
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// A glyph's placement, if it has been put in the atlas.
    pub fn get(&self, key: &CacheKey) -> Option<AtlasGlyph> {
        self.glyphs.get(key).copied().flatten()
    }

    /// Rasterizes `key` and finds it a home, if it hasn't got one.
    ///
    /// Returns [`Placed::Repacked`] when the atlas had to grow to fit it. Every
    /// placement handed out before that point is stale, so a caller collecting
    /// glyphs across many boxes has to discard what it has and go round again -
    /// which is why placements are looked up through [`Self::get`] in a second
    /// pass rather than returned from here.
    pub fn ensure(
        &mut self,
        ctx: &gpu::Context,
        font_system: &mut FontSystem,
        swash_cache: &mut SwashCache,
        key: CacheKey,
    ) -> Placed {
        if self.glyphs.contains_key(&key) {
            return Placed::Ready;
        }

        let Some(image) = swash_cache.get_image(font_system, key).as_ref() else {
            // The face has nothing to draw for this glyph. Cache the absence.
            self.glyphs.insert(key, None);
            return Placed::Ready;
        };
        if !matches!(image.content, cosmic_text::SwashContent::Mask) {
            // Subpixel masks and colour bitmaps (emoji) don't belong in a
            // single-channel atlas. Dropping them loses the glyph rather than
            // the whole run; see the crate docs for the RGBA follow-up.
            log::debug!("skipping non-mask glyph {:?} ({:?})", key.glyph_id, image.content);
            self.glyphs.insert(key, None);
            return Placed::Ready;
        }
        let (w, h) = (image.placement.width, image.placement.height);
        if w == 0 || h == 0 {
            // A space: real, positioned, but with no pixels.
            self.glyphs.insert(key, None);
            return Placed::Ready;
        }

        // A one-texel gutter, so a neighbour's coverage can't bleed in when the
        // sampler filters at the edges of a scaled-up glyph.
        const PAD: i32 = 1;
        let alloc = self.allocator.allocate(size2(w as i32 + PAD * 2, h as i32 + PAD * 2));
        let Some(alloc) = alloc else {
            return if self.grow(ctx) { Placed::Repacked } else { Placed::Dropped };
        };
        let (x, y) = (alloc.rectangle.min.x + PAD, alloc.rectangle.min.y + PAD);

        ctx.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: x as u32, y: y as u32, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &image.data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );

        let scale = self.size as f32;
        self.glyphs.insert(
            key,
            Some(AtlasGlyph {
                uv_min: [x as f32 / scale, y as f32 / scale],
                uv_max: [(x as u32 + w) as f32 / scale, (y as u32 + h) as f32 / scale],
                size_px: [w as f32, h as f32],
                left: image.placement.left as f32,
                top: image.placement.top as f32,
            }),
        );
        Placed::Ready
    }

    /// Doubles the atlas, throwing away every placement in it.
    ///
    /// Repacking rather than evicting: the glyphs that were in here are, by and
    /// large, the glyphs still on the pages, so an LRU would evict something
    /// about to be asked for again. Refilling costs one rasterization per glyph
    /// and happens at most a handful of times in a session - a document has
    /// hundreds of distinct glyphs, not the thousands a chat log would.
    ///
    /// Returns false if there is no room to grow into.
    fn grow(&mut self, ctx: &gpu::Context) -> bool {
        if self.size >= self.max_size {
            log::warn!("glyph atlas is full at its maximum size of {}", self.max_size);
            return false;
        }
        self.size = (self.size * 2).min(self.max_size);
        log::info!("growing the glyph atlas to {}", self.size);
        let (texture, view) = Self::create_texture(ctx, self.size);
        self.texture = texture;
        self.view = view;
        self.allocator = BucketedAtlasAllocator::new(size2(self.size as i32, self.size as i32));
        self.glyphs.clear();
        self.generation += 1;
        true
    }
}

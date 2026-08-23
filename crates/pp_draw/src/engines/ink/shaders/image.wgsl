struct ThemeSizes {
  line_width: f32,
  line_width_thick: f32,
  point_size: f32,
  fold_lines: f32,
  // Scales lengths this shader hardcodes in pixels, so they keep a
  // constant physical size as the pixel density changes.
  stroke_scale: f32,
  // Whether selected / active elements are highlighted at all. Off for
  // print, which must not bake transient editor state into the page.
  selection: f32,
  // Whether glue tabs bleed the piece's ink out past the fold seam. Read by
  // `flap_overink.wgsl`; every other shader carries the field only to keep this
  // struct's layout matching `ThemeSizesUniform`.
  overink: f32,
};
struct ThemeColors { 
  background: vec4<f32>,
  grid: vec4<f32>,
  grid_axis_x: vec4<f32>,
  grid_axis_y: vec4<f32>,
  element_active: vec4<f32>,
  element_selected: vec4<f32>,
  edge_cut: vec4<f32>,
  edge_boundary: vec4<f32>,
  // The default stroke color for edges carrying no annotation of their own.
  ink: vec4<f32>,
  padding: vec4<f32>,
};
struct Theme { sizes: ThemeSizes, colors: ThemeColors };
@group(0) @binding(0) var<uniform> theme: Theme;
struct Viewport { position: vec2<f32>, dimensions: vec2<f32> };
struct Camera { view_proj: mat4x4<f32>, eye: vec4<f32> };
@group(1) @binding(0) var<uniform> viewport: Viewport;
@group(1) @binding(1) var<uniform> camera: Camera;

// One textured rectangle placed on the pages: an image the user dropped, or a
// run of text whose glyphs were rasterized into one. Both take this pipeline;
// see `cache::placed_quad`.
struct PlacedQuad {
  // Where the box sits on the pages.
  affine: mat4x4<f32>,
  // The box's local footprint, as (x, y, width, height).
  bounds: vec4<f32>,
  // Tints the sampled texture. White for a picture, the style's colour for text.
  color: vec4<f32>,
  // This box's id, low word then high, for the select buffer.
  select_id: vec2<u32>,
  // Which sort of box this is, as a PIXEL_KIND_* discriminant.
  kind: u32,
  flags: u32,
  // Breaks ties between overlapping quads; see `_apply_depth_offset`.
  depth_slot: f32,
};
@group(2) @binding(0) var<uniform> quad: PlacedQuad;
@group(2) @binding(1) var t_image: texture_2d<f32>;
@group(2) @binding(2) var s_image: sampler;

// Where this pipeline's geometry sits in the stack of coplanar geometry, as a
// `DepthClass` discriminant. Set per-pipeline; see `engines::ink::DepthClass`.
override depth_class: f32 = 0.0;

// See `tris.wgsl`, which documents these at length. Layout images repeat them
// rather than sharing, since WGSL has no include and every shader here carries
// its own copy.
const DEPTH_CLASS_STEP: f32 = 1.0 / 4096.0;
const DEPTH_SLOT_SPAN: f32 = 0.5;

const FLAG_SELECTED: u32 = (u32(1) << 0);
// Marks a select-buffer pixel as a layout image rather than a mesh element.
// How far outside the image the selection border is drawn, in pixels.
const SELECTED_BORDER_WIDTH: f32 = 2.0;

fn _apply_depth_offset(clip: vec4<f32>) -> vec4<f32> {
    let ndc_z = clip.z / clip.w;
    let units = depth_class + quad.depth_slot * DEPTH_SLOT_SPAN;
    let offset = units * DEPTH_CLASS_STEP * max(1.0 - ndc_z, 0.0);
    return vec4<f32>(clip.xy, (ndc_z - offset) * clip.w, clip.w);
}

struct VertexInput {
    // The unit quad from `ctx.shared.buffers.rect`, as a triangle strip.
    @location(0) corner: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let local = quad.bounds.xy + in.corner * quad.bounds.zw;
    out.clip_position =
        _apply_depth_offset(camera.view_proj * quad.affine * vec4<f32>(local, 0.0, 1.0));
    // The printable quadrant runs downward, so the box's local +y is the
    // picture's bottom: flip v to keep the image the right way up.
    out.uv = vec2<f32>(in.corner.x, 1.0 - in.corner.y);
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    var color = textureSample(t_image, s_image, in.uv);
    // Highlight a selected image, but only while the theme says highlighting is
    // on at all - print turns it off, and a selection marker must never end up
    // on paper.
    if (theme.sizes.selection > 0.0 && bool(quad.flags & FLAG_SELECTED)) {
        // Distance to the nearest edge of the quad, in screen pixels. Derived
        // from the UVs rather than from the box's size so it survives rotation
        // and scaling without the CPU recomputing anything.
        let to_edge = min(
            min(in.uv.x, 1.0 - in.uv.x) / max(fwidth(in.uv.x), 1e-6),
            min(in.uv.y, 1.0 - in.uv.y) / max(fwidth(in.uv.y), 1e-6),
        );
        let border = SELECTED_BORDER_WIDTH * theme.sizes.stroke_scale;
        if (to_edge < border) {
            // Opaque, so the outline is visible even around a transparent PNG:
            // an alpha tint alone would leave a cutout with no handle on it.
            return theme.colors.element_selected;
        }
        color = vec4<f32>(
            mix(color.rgb, theme.colors.element_selected.rgb, 0.2 * color.a),
            color.a
        );
    }
    return color;
}

// Select index rendering. The whole quad is one object, so every fragment
// carries the same id. The kind rides in the face slot, where no real face
// index can collide with it; see `select::PIXEL_KIND_IMAGE_BOX`.
@fragment
fn fs_select(in: VertexOutput) -> @location(0) vec4<u32> {
    return vec4<u32>(quad.kind, 0u, quad.select_id.x, quad.select_id.y);
}

// Text placed on the pages, drawn as one quad per glyph out of the shared
// glyph atlas.
//
// Deliberately parallel to `image.wgsl`: same theme and camera groups, same
// `PlacedQuad` uniform in the same bind group layout, same depth-class offset.
// The differences are that the texture is a coverage atlas rather than a
// picture, that the geometry is instanced per glyph rather than one quad, and
// that the box's outline - which the image shader derives from its own UVs -
// needs a pass of its own here, because per-glyph quads have no knowledge of
// where the box's edges are.

struct ThemeSizes {
  line_width: f32,
  line_width_thick: f32,
  point_size: f32,
  fold_lines: f32,
  stroke_scale: f32,
  selection: f32,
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
  ink: vec4<f32>,
  padding: vec4<f32>,
};
struct Theme { sizes: ThemeSizes, colors: ThemeColors };
@group(0) @binding(0) var<uniform> theme: Theme;
struct Viewport { position: vec2<f32>, dimensions: vec2<f32> };
struct Camera { view_proj: mat4x4<f32>, eye: vec4<f32> };
@group(1) @binding(0) var<uniform> viewport: Viewport;
@group(1) @binding(1) var<uniform> camera: Camera;

struct PlacedQuad {
  affine: mat4x4<f32>,
  bounds: vec4<f32>,
  // The style's colour. A glyph atlas stores coverage, not colour, so unlike a
  // picture the ink has to arrive through the uniform.
  color: vec4<f32>,
  select_id: vec2<u32>,
  kind: u32,
  flags: u32,
  depth_slot: f32,
};
@group(2) @binding(0) var<uniform> quad: PlacedQuad;
@group(2) @binding(1) var t_atlas: texture_2d<f32>;
@group(2) @binding(2) var s_atlas: sampler;

override depth_class: f32 = 0.0;
// Centimeters per layout pixel: 2.54 / 300. Must match `pp_text::CM_PER_PX`,
// which is the one place the unit chain is defined.
override cm_per_px: f32 = 0.008466667;

const DEPTH_CLASS_STEP: f32 = 1.0 / 4096.0;
const DEPTH_SLOT_SPAN: f32 = 0.5;
const FLAG_SELECTED: u32 = (u32(1) << 0);
// The glyphs are placeholder words standing in for text nobody has typed yet.
const FLAG_PLACEHOLDER: u32 = (u32(1) << 1);
const SELECTED_BORDER_WIDTH: f32 = 2.0;
// How far the placeholder's ink is faded toward the paper, and the dash period
// of the frame drawn around it, in screen pixels.
const PLACEHOLDER_FADE: f32 = 0.65;
const PLACEHOLDER_DASH_PX: f32 = 6.0;

// Whether this box is showing a placeholder *and* we are drawing for the
// screen. Both halves matter: the theme turns highlighting off for print, and
// an empty box must leave no mark on paper - not its stand-in words, and not
// the frame around them.
fn _draw_placeholder() -> bool {
    return theme.sizes.selection > 0.0 && bool(quad.flags & FLAG_PLACEHOLDER);
}

fn _apply_depth_offset(clip: vec4<f32>) -> vec4<f32> {
    let ndc_z = clip.z / clip.w;
    let units = depth_class + quad.depth_slot * DEPTH_SLOT_SPAN;
    let offset = units * DEPTH_CLASS_STEP * max(1.0 - ndc_z, 0.0);
    return vec4<f32>(clip.xy, (ndc_z - offset) * clip.w, clip.w);
}

// Places a point given in the box's local centimeters.
fn _to_clip(local: vec2<f32>) -> vec4<f32> {
    return _apply_depth_offset(camera.view_proj * quad.affine * vec4<f32>(local, 0.0, 1.0));
}

// ---------------------------------------------------------------- glyph pass

struct GlyphInput {
    // The unit quad from `ctx.shared.buffers.rect`, as a triangle strip.
    @location(0) corner: vec2<f32>,
    // Per-instance: the glyph's box in layout pixels, and its atlas rectangle.
    @location(1) offset_px: vec2<f32>,
    @location(2) size_px: vec2<f32>,
    @location(3) uv_min: vec2<f32>,
    @location(4) uv_max: vec2<f32>,
};

struct GlyphOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_glyph(in: GlyphInput) -> GlyphOutput {
    var out: GlyphOutput;
    // The shaper lays out with y running *downward* from the box's top-left,
    // while the box's local space has y running up - the same mismatch
    // `image.wgsl` handles by flipping v on its picture. Flipping the geometry
    // instead of the UVs is what keeps the atlas rectangle the right way up:
    // the atlas is shared, so its texels cannot be reinterpreted per box.
    let px = in.offset_px + in.corner * in.size_px;
    let local = vec2<f32>(
        quad.bounds.x + px.x * cm_per_px,
        quad.bounds.y + quad.bounds.w - px.y * cm_per_px,
    );
    out.clip_position = _to_clip(local);
    out.uv = mix(in.uv_min, in.uv_max, in.corner);
    return out;
}

@fragment
fn fs_glyph(in: GlyphOutput) -> @location(0) vec4<f32> {
    // A placeholder is an editor affordance, not content: it is drawn faded
    // toward the paper so it reads as "nothing here yet" rather than as text,
    // and it is dropped entirely when the theme says we are printing.
    if (bool(quad.flags & FLAG_PLACEHOLDER) && !_draw_placeholder()) {
        discard;
    }
    // The atlas is single-channel coverage; the colour comes from the style.
    let coverage = textureSample(t_atlas, s_atlas, in.uv).r;
    var rgb = quad.color.rgb;
    if (theme.sizes.selection > 0.0 && bool(quad.flags & FLAG_SELECTED)) {
        rgb = mix(rgb, theme.colors.element_selected.rgb, 0.2);
    }
    if (bool(quad.flags & FLAG_PLACEHOLDER)) {
        rgb = mix(rgb, theme.colors.background.rgb, PLACEHOLDER_FADE);
    }
    return vec4<f32>(rgb, coverage);
}

// ------------------------------------------------------------ whole-box pass
//
// One quad over the box's full footprint. Used for two things a per-glyph quad
// cannot do: carrying the box's id into the select buffer, and drawing the
// selection outline.

struct BoxInput {
    @location(0) corner: vec2<f32>,
};

struct BoxOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_box(in: BoxInput) -> BoxOutput {
    var out: BoxOutput;
    out.clip_position = _to_clip(quad.bounds.xy + in.corner * quad.bounds.zw);
    out.uv = in.corner;
    return out;
}

// The box's outline: solid when it is selected, dashed while it is empty and
// showing its placeholder. The interior is discarded rather than tinted -
// tinting it would wash out the paper between the glyphs, where an image box
// legitimately has its own pixels to tint.
@fragment
fn fs_frame(in: BoxOutput) -> @location(0) vec4<f32> {
    let selected = theme.sizes.selection > 0.0 && bool(quad.flags & FLAG_SELECTED);
    let placeholder = _draw_placeholder();
    if (!selected && !placeholder) {
        discard;
    }
    // Distance from each edge in screen pixels, derived from the UVs so it
    // survives rotation and scaling with no CPU work. The pair doubles as the
    // position *along* the edges, which is what the dashes are cut from.
    let px_x = in.uv.x / max(fwidth(in.uv.x), 1e-6);
    let px_y = in.uv.y / max(fwidth(in.uv.y), 1e-6);
    let width_px = 1.0 / max(fwidth(in.uv.x), 1e-6);
    let height_px = 1.0 / max(fwidth(in.uv.y), 1e-6);
    let from_x = min(px_x, width_px - px_x);
    let from_y = min(px_y, height_px - px_y);
    if (min(from_x, from_y) >= SELECTED_BORDER_WIDTH * theme.sizes.stroke_scale) {
        discard;
    }
    // A selected box wins: an empty box being dragged should read as selected,
    // not as a dashed hint.
    if (selected) {
        return theme.colors.element_selected;
    }
    // Dashes are cut along whichever edge this fragment belongs to - the near
    // one - so the pattern runs around the frame rather than across it.
    let along = select(px_x, px_y, from_y < from_x);
    let dash = PLACEHOLDER_DASH_PX * theme.sizes.stroke_scale;
    if (fract(along / (2.0 * dash)) > 0.5) {
        discard;
    }
    // Faded like the words it frames, so the two read as one hint.
    return vec4<f32>(
        mix(quad.color.rgb, theme.colors.background.rgb, PLACEHOLDER_FADE),
        1.0
    );
}

// Select index rendering. The whole box is one object, and the *whole* box is
// clickable rather than only the inked glyphs - hit-testing the coverage would
// make text almost impossible to grab. The kind rides in the face slot, where
// no real face index can collide with it; see `select::PIXEL_KIND_TEXT_BOX`.
@fragment
fn fs_select(in: BoxOutput) -> @location(0) vec4<u32> {
    return vec4<u32>(quad.kind, 0u, quad.select_id.x, quad.select_id.y);
}

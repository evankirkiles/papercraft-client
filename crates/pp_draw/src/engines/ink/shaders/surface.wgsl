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
  // Whether the surface is lit, or drawn as flat unshaded texture. Off for
  // print, which reproduces ink and not a light source.
  shading: f32,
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
// `depth_slot` breaks ties between coplanar pieces; `unwrapped` is the piece's
// unfoldedness, 0 folded and 1 flat. Only `surface.wgsl` reads `unwrapped`; the
// rest carry it to keep this struct matching `PieceUniform`.
struct Piece { affine: mat4x4<f32>, depth_slot: f32, unwrapped: f32 };
@group(2) @binding(0) var<uniform> piece: Piece;

// Where this pipeline's geometry sits in the stack of coplanar geometry, as a
// `DepthClass` discriminant. Set per-pipeline; see `engines::ink::DepthClass`.
override depth_class: f32 = 0.0;

// How far one class lifts geometry toward the eye, as a fraction of that
// geometry's own distance from the camera. Being *relative* is the point: it
// holds at any zoom and on any model scale.
const DEPTH_CLASS_STEP: f32 = 1.0 / 4096.0;

// How much of a class step a piece's slot may use. Well under 1, so a slot only
// ever breaks ties inside its own class and can't promote a piece into the next.
const DEPTH_SLOT_SPAN: f32 = 0.5;

// Lifts a projected position toward the viewer by its class, so that coplanar
// geometry resolves by what it *is* rather than by draw order or by whichever
// polygon happened to win the depth test.
//
// The lift is a fixed fraction of view depth, not a fixed amount of NDC depth.
// NDC depth goes as ~1/z, so with this projection (near 0.1, far 100+) the whole
// model lands in the top few percent of the depth range: a constant NDC offset
// that looks tiny is in fact a large part of the model's depth extent, and it
// stays constant as the camera dollies out while that extent keeps shrinking —
// so far-side geometry punches through. `1 - ndc_z` is proportional to
// `near / z_view`, so scaling by it turns the offset back into a constant
// relative step, small against real depth differences at every distance.
fn _apply_depth_offset(clip: vec4<f32>) -> vec4<f32> {
    let ndc_z = clip.z / clip.w;
    let units = depth_class + piece.depth_slot * DEPTH_SLOT_SPAN;
    let offset = units * DEPTH_CLASS_STEP * max(1.0 - ndc_z, 0.0);
    return vec4<f32>(clip.xy, (ndc_z - offset) * clip.w, clip.w);
}
struct Material { base_color_factor: vec4<f32> };
@group(3) @binding(0) var<uniform> material: Material;
@group(3) @binding(1) var t_diffuse: texture_2d<f32>;
@group(3) @binding(2) var s_diffuse: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) nor: vec3<f32>,
    @location(2) tex_coords: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) tex_coords: vec2<f32>,
    @location(1) world_nor: vec3<f32>,
    @location(2) world_pos: vec3<f32>,
};

// How much light a surface facing straight away from the camera still gets.
// High enough that nothing goes muddy - this is a working view of a model, and
// a face turned away still has to be readable - but low enough that the falloff
// across a curve reads as form.
const AMBIENT: f32 = 0.45;

// Calculates the colors of surfaces as would be seen on-screen.
fn _vs_color(in: VertexInput, _out: VertexOutput) -> VertexOutput {
    var out = _out;
    out.tex_coords = in.tex_coords;
    return out;
}

// Carries the corner normal and the world position the fragment stage needs to
// light it. `piece.affine` is rotation and translation with a uniform scale, so
// the normal needs no inverse transpose - and it is left unnormalized here so
// the fragment stage can tell a zero normal (geometry that supplied none) apart
// from a real one after interpolation.
fn _vs_shading(in: VertexInput, _out: VertexOutput) -> VertexOutput {
    var out = _out;
    out.world_nor = (piece.affine * vec4<f32>(in.nor, 0.0)).xyz;
    out.world_pos = (piece.affine * vec4<f32>(in.position, 1.0)).xyz;
    return out;
}

// Calculates the colors of surfaces as would be seen on-screen.
fn _vs_clip_pos(in: VertexInput, _out: VertexOutput) -> VertexOutput {
    var out = _out;
    out.clip_position =
        _apply_depth_offset(camera.view_proj * piece.affine * vec4<f32>(in.position, 1.0));
    return out;
}

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out = _vs_color(in, out);
    out = _vs_shading(in, out);
    out = _vs_clip_pos(in, out);
    return out;
}

// Lambert against a headlight at the camera, over an ambient floor.
//
// The light rides the eye rather than sitting in the world so that whatever the
// user has turned toward themselves is the lit side - there is no scene here to
// light, only a model being inspected. Shading multiplies in linear space,
// which is where this shader already works: the attachment is an sRGB view and
// the diffuse texture is sampled through an sRGB format, so both sides of the
// product are linear light. See `gpu::color`.
@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let albedo = textureSample(t_diffuse, s_diffuse, in.tex_coords);
    if (theme.sizes.shading <= 0.0) {
        return albedo;
    }
    // Geometry whose corner normals are all zero - which `normalize` would turn
    // into NaN - is drawn flat rather than black.
    let len = length(in.world_nor);
    if (len < 0.5) {
        return albedo;
    }
    var n = in.world_nor / len;
    let l = normalize(camera.eye.xyz - in.world_pos);
    // Two-sided: this pipeline draws with no face culling, so the inside of an
    // open model is visible and has to light off its flipped normal.
    if (dot(n, l) < 0.0) {
        n = -n;
    }
    let lambert = AMBIENT + (1.0 - AMBIENT) * dot(n, l);
    // Fade the shading out as the piece unwraps. A flat piece is paper on a
    // page - there is no form left to light, and the printout it has to match
    // is drawn unshaded outright - so a fully unwrapped piece comes out as its
    // bare texture, and one mid-tween dims toward it.
    let shade = mix(lambert, 1.0, clamp(piece.unwrapped, 0.0, 1.0));
    return vec4<f32>(albedo.rgb * shade, albedo.a);
}

// [FS.2] Select masking
@fragment
fn fs_select(in: VertexOutput) -> @location(0) vec4<u32> {
    return vec4<u32>(0, 0, 0, 0) ;
}

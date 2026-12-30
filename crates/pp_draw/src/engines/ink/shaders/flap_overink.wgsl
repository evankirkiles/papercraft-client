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

// How far past the fold seam the ink stays at full strength, in centimeters -
// the same units `pp_core::mesh::flap::MAX_FLAP_HEIGHT` is written in, and the
// units the piece transform preserves, so this is a real 1.5mm on paper at any
// zoom and at any print DPI.
//
// A fixed distance rather than a fraction of the tab: what it has to cover is
// how far a hand-cut edge or a hand-made fold can miss by, and that doesn't get
// bigger just because the tab did.
const OVERINK_SOLID_CM: f32 = 0.15;

struct VertexInput {
    @location(0) offset: vec2<f32>,
    @location(1) v0_pos: vec3<f32>,
    @location(2) v1_pos: vec3<f32>,
    @location(3) top0_pos: vec3<f32>,
    @location(4) top1_pos: vec3<f32>,
    @location(5) uv0: vec2<f32>,
    @location(6) uv1: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) tex_coords: vec2<f32>,
    // Distance from the fold seam, in centimeters.
    @location(1) depth_cm: f32,
    // Signed distances to the tab's two slanted sides, positive inside. Both are
    // linear in position, so interpolating them across the quad is exact.
    @location(2) sides: vec2<f32>,
    // The tab's own height, and where the fade starts within it. Flat: they
    // describe the tab, not the fragment.
    @location(3) @interpolate(flat) height_cm: f32,
    @location(4) @interpolate(flat) solid_cm: f32,
};

// [VS] Tab overink
//
// The ink is a *rectangle* standing on the fold seam, extruded straight out
// along the seam's perpendicular - not the tab's trapezoid. Interpolating toward
// the trapezoid's top corners instead would rake the ink inward at the ends,
// so the bleed would be thinner exactly where the seam runs out to a corner and
// needs it most.
//
// A rectangle on a narrowing tab overhangs its slanted sides, so the fragment
// stage clips it back with the two signed distances computed here. Clipping a
// rectangle beats fitting the trapezoid: what has to be uniform is the *depth*
// of the bleed, and only the perpendicular gives that.
@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;

    let base = in.v1_pos - in.v0_pos;
    let up = in.top0_pos - in.v0_pos;
    let normal = cross(base, up);

    // A collapsed tab - a zero-length seam, or one whose corners never left it -
    // spans no area and has no perpendicular to speak of.
    if (length(base) <= 1e-9 || length(normal) <= 1e-9) {
        out.clip_position = vec4<f32>(0.0, 0.0, -100.0, 1.0);
        return out;
    }
    let n = normalize(normal);

    // Straight out from the seam, in the tab's own plane, pointing away from the
    // piece. `flap_corners` truncates parallel to the base, so both top corners
    // sit at the same height and one is enough to measure it.
    var outward = normalize(cross(n, base));
    if (dot(outward, up) < 0.0) { outward = -outward; }
    let height = dot(up, outward);

    let depth = height * in.offset.y;
    let pos = mix(in.v0_pos, in.v1_pos, in.offset.x) + outward * depth;
    out.clip_position =
        _apply_depth_offset(camera.view_proj * piece.affine * vec4<f32>(pos, 1.0));

    // The UV is *not* carried outward. The bleed is an extrusion of the pixels
    // already touching the seam, so every point on the tab takes the color of
    // the point on the seam directly below it. Sampling further into the face
    // would print a second, distorted copy of its texture onto the tab.
    out.tex_coords = mix(in.uv0, in.uv1, in.offset.x);
    out.depth_cm = depth;
    out.height_cm = height;
    // Full strength for the first 1.5mm - but never past halfway on a tab too
    // short to spare it, so there is always some run left to fade over and the
    // ink never ends on a hard edge.
    out.solid_cm = min(OVERINK_SOLID_CM, 0.5 * height);

    // Inward normals of the two slanted sides, oriented by the base they lean
    // over. `sides` goes negative once a fragment has escaped the tab.
    var side_l = normalize(cross(n, in.top0_pos - in.v0_pos));
    if (dot(side_l, base) < 0.0) { side_l = -side_l; }
    var side_r = normalize(cross(n, in.top1_pos - in.v1_pos));
    if (dot(side_r, base) > 0.0) { side_r = -side_r; }
    out.sides = vec2<f32>(dot(pos - in.v0_pos, side_l), dot(pos - in.v1_pos, side_r));

    // Overink is off by default: it costs ink and only pays off on a model whose
    // seams are tight. Push the whole quad offscreen rather than branching in
    // the fragment stage, same as `lines.wgsl` does for fold lines.
    if (theme.sizes.overink < 0.5) {
        out.clip_position.z = -100.0;
    }

    return out;
}

// [FS] Tab overink
@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // Fade out over whatever run is left past the solid band, reaching nothing
    // exactly at the tab's outer edge - so the bleed can never be what shows
    // past the joint it is there to hide.
    let fade = max(in.height_cm - in.solid_cm, 1e-9);
    var alpha = clamp((in.height_cm - in.depth_cm) / fade, 0.0, 1.0);

    // Trim the rectangle back to the tab. One pixel of feather rather than a
    // hard `discard`, so the slanted sides don't come out as stair steps.
    let feather = fwidth(in.sides) + 1e-9;
    let inside = clamp(in.sides / feather + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    alpha *= inside.x * inside.y;

    let color = textureSample(t_diffuse, s_diffuse, in.tex_coords);
    return vec4<f32>(color.rgb, alpha);
}

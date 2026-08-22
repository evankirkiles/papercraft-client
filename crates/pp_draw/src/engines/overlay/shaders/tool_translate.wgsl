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
struct ToolTranslate { center_pos: vec2<f32>, flags: u32 };
@group(2) @binding(0) var<uniform> tool: ToolTranslate;

struct VertexInput {
    @location(0) offset: vec2<f32>
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) line_uv: f32,          // 0 to 1 along the line
};

// How thick the line actually is
const LINE_WIDTH: f32 = 1.5;

// Flags for the tool
const FLAG_X_LOCKED: u32 = (u32(1) << 0);
const FLAG_Y_LOCKED: u32 = (u32(1) << 1);

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let pos = tool.center_pos + ((in.offset - 0.5) * LINE_WIDTH);
    let rel = (pos - viewport.position) / viewport.dimensions;
    var ndc = rel * 2.0 - 1.0;

    if (bool(tool.flags & FLAG_X_LOCKED)) { 
      ndc.x = (in.offset.x - 0.5) * 2.0;
    } else if (bool(tool.flags & FLAG_Y_LOCKED)) {
      ndc.y = (in.offset.y - 0.5) * 2.0;
    }

    out.clip_position = vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    if (bool(tool.flags & FLAG_X_LOCKED)) { 
      return vec4<f32>(1.0, 0.0, 0.0, 0.2);
    } else if (bool(tool.flags & FLAG_Y_LOCKED)) {
      return vec4<f32>(0.0, 1.0, 0.0, 0.2);
    } else {
      return vec4<f32>(0.0, 1.0, 0.0, 0.0);
    }
}

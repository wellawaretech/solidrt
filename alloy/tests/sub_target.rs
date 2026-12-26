//! Sub-targets, asserted on the real GL path: draw targets created `into`
//! a parent render into rectangles of the parent's storage, all tiles in
//! ONE pass. Asserts tile placement (top-left origin, so the y flip is
//! right), each tile's own clear and draws, the pass count (one per parent
//! render however many tiles), the partial render (a changed tile redraws
//! alone and its siblings keep their pixels), a rectangle move (the parent
//! re-renders in full and clears the old area), the parent's own entries
//! under the tiles, and the rejections: a tile as a sampler source, the
//! parent as a tile's input (same-pass feedback), nesting, depth texture.
//!
//! Run: cargo test -p alloy --test sub_target

mod common;

use alloy::renderer::ISize;
use alloy::TextureBinding;

const W: u32 = 64;
const H: u32 = 64;
const TILE: u32 = 32;

// A quad covering the LEFT half of the viewport, and one covering all of it.
fn quad(x0: f32, x1: f32, y0: f32, y1: f32) -> [[f32; 2]; 6] {
  [[x0, y0], [x1, y0], [x1, y1], [x0, y0], [x1, y1], [x0, y1]]
}

fn vertex_bytes() -> Vec<u8> {
  let mut bytes = Vec::new();
  for q in [quad(-1.0, 0.0, -1.0, 1.0), quad(-1.0, 1.0, -1.0, 1.0)] {
    for [x, y] in q {
      bytes.extend_from_slice(&x.to_ne_bytes());
      bytes.extend_from_slice(&y.to_ne_bytes());
    }
  }
  bytes
}

const VERTEX_SRC: &str = r"
in vec2 pos;
void main() {
  gl_Position = vec4(pos, 0.0, 1.0);
}
";

const FRAGMENT_COLOR_SRC: &str = r"
uniform vec3 uColor;
void main() {
  fragColor = vec4(uColor, 1.0);
}
";

fn expect_color(pixels: &[u8], x: u32, y: u32, expected: (u8, u8, u8, u8), what: &str) {
  let i = ((y * W + x) * 4) as usize;
  let (r, g, b, a) = (pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]);
  let close = |actual: u8, exp: u8| (actual as i32 - exp as i32).abs() <= 2;
  assert!(
    close(r, expected.0) && close(g, expected.1) && close(b, expected.2) && close(a, expected.3),
    "{what} at ({x},{y}): got ({r},{g},{b},{a}), expected {expected:?}"
  );
  println!("ok: {what} at ({x},{y}) = ({r},{g},{b},{a})");
}

fn spec(width: u32, height: u32, clear: [f32; 4], label: &str) -> alloy::TargetSpec {
  alloy::TargetSpec {
    width,
    height,
    clear_color: clear,
    sampler: alloy::SamplerState::default(),
    manual: false,
    load: false,
    samples: 1,
    label: Some(label.to_string()),
  }
}

fn params(list: &[(&str, alloy::ParamValue)]) -> Vec<(String, alloy::ParamValue)> {
  list.iter().map(|(n, v)| (n.to_string(), v.clone())).collect()
}

fn vec3(r: f32, g: f32, b: f32) -> alloy::ParamValue {
  alloy::ParamValue::Array(vec![r, g, b])
}

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "sub-target probe",
    ISize::new(400, 300),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let buffer = ctx.create_gpu_buffer(&vertex_bytes(), None).expect("create vertex buffer");
    let vs = ctx.compile_shader_stage(alloy::ShaderStage::Vertex, VERTEX_SRC, true).expect("compile vertex stage");
    let fs = ctx.compile_shader_stage(alloy::ShaderStage::Fragment, FRAGMENT_COLOR_SRC, true).expect("compile stage");
    let prog = ctx.link_shader_program(vs, fs, None).expect("link program");
    let desc = alloy::PipelineDesc {
      buffers: vec![alloy::BufferLayout::vertex(vec![("pos".to_string(), alloy::AttrFormat::Float32x2)])],
      depth: Some(alloy::DepthState { write: true }),
      ..alloy::PipelineDesc::default()
    };
    let pipeline = ctx.create_render_pipeline(prog, desc, None).expect("pipeline");
    let entry = |first: i32, color: alloy::ParamValue| alloy::DrawSpec {
      pipeline,
      buffers: [buffer, 0, 0, 0, 0, 0, 0, 0],
      draw: alloy::DrawRange { first_vertex: first, vertex_count: 6, instance_count: 1 },
      params: params(&[("uColor", color)]),
      ..alloy::DrawSpec::default()
    };
    let passes = |ctx: &alloy::Context, id: u64| -> u64 {
      ctx.gpu_resources().pipelines.iter().find(|p| p.texture_id == id).map(|p| p.passes).unwrap_or(0)
    };

    let black = (0, 0, 0, 255);
    let red = (255, 0, 0, 255);
    let green = (0, 255, 0, 255);
    let blue = (0, 0, 255, 255);
    let yellow = (255, 255, 0, 255);
    let white = (255, 255, 255, 255);
    let magenta = (255, 0, 255, 255);

    // Parent: 64x64, black. Tile A: 32x32 at (0,0), clears blue, draws red
    // over its left half. Tile B: 32x32 at (32,32), clears yellow, draws
    // green over its left half.
    let parent = ctx
      .create_draw_target(
        spec(W, H, [0.0, 0.0, 0.0, 1.0], "atlas"),
        alloy::DepthStorage::Buffer,
        alloy::TextureFormat::Rgba8,
      )
      .expect("parent");
    let a = ctx.create_sub_target(parent, 0, 0, spec(TILE, TILE, [0.0, 0.0, 1.0, 1.0], "tile-a")).expect("tile A");
    let b = ctx.create_sub_target(parent, 32, 32, spec(TILE, TILE, [1.0, 1.0, 0.0, 1.0], "tile-b")).expect("tile B");
    let a_draw = ctx.add_draw(a, entry(0, vec3(1.0, 0.0, 0.0)), None).expect("add draw A");
    ctx.add_draw(b, entry(0, vec3(0.0, 1.0, 0.0)), None).expect("add draw B");

    let (_, _, px) = ctx.read_texture_by_id(parent).expect("readback 1");
    expect_color(&px, 8, 8, red, "tile A's draw covers its left half");
    expect_color(&px, 24, 8, blue, "tile A's right half is its own clear");
    expect_color(&px, 40, 40, green, "tile B at (32,32): top-left origin placement");
    expect_color(&px, 56, 56, yellow, "tile B's right half is its own clear");
    expect_color(&px, 8, 40, black, "outside every tile is the parent's clear");
    expect_color(&px, 40, 8, black, "outside every tile is the parent's clear (top right)");
    assert_eq!(passes(&ctx, parent), 1, "two tiles render as one pass of the parent");
    assert_eq!(passes(&ctx, a) + passes(&ctx, b), 0, "tiles count no passes of their own");
    println!("ok: one pass for the parent and both tiles");

    // A params write on tile A alone: partial render - the parent runs one
    // more pass, A redraws, B keeps its pixels.
    ctx.set_draw_params(a, a_draw, &params(&[("uColor", vec3(1.0, 1.0, 1.0))])).expect("set A params");
    let (_, _, px) = ctx.read_texture_by_id(parent).expect("readback 2");
    expect_color(&px, 8, 8, white, "tile A redrew with its new color");
    expect_color(&px, 24, 8, blue, "tile A re-cleared its own rectangle");
    expect_color(&px, 40, 40, green, "tile B kept its pixels through A's partial render");
    expect_color(&px, 56, 56, yellow, "tile B's clear survived too");
    assert_eq!(passes(&ctx, parent), 2, "a tile change is one more parent pass");
    println!("ok: partial render redraws only the changed tile");

    // Move tile A to (32,0): a full render clears the old area.
    ctx.set_target_rect(a, 32, 0, TILE, TILE).expect("move A");
    let (_, _, px) = ctx.read_texture_by_id(parent).expect("readback 3");
    expect_color(&px, 40, 8, white, "tile A drew at its new origin");
    expect_color(&px, 8, 8, black, "the old area of tile A is cleared");
    expect_color(&px, 40, 40, green, "tile B redrew in the full render");
    assert_eq!(passes(&ctx, parent), 3, "a rect move is one more parent pass");
    println!("ok: rect move re-renders in full");

    // Resize tile A through the size verb: its origin stays.
    ctx.resize_target(a, 16, 16).expect("resize A");
    let (_, _, px) = ctx.read_texture_by_id(parent).expect("readback 4");
    expect_color(&px, 36, 4, white, "resized tile A still at (32,0)");
    expect_color(&px, 56, 24, black, "beyond the resized tile is parent clear");
    println!("ok: setTargetSize on a tile keeps its origin");

    // The parent's own entries draw under the tiles: a full-cover magenta
    // quad on the parent fills everything but the tiles.
    ctx.add_draw(parent, entry(6, vec3(1.0, 0.0, 1.0)), None).expect("add parent draw");
    let (_, _, px) = ctx.read_texture_by_id(parent).expect("readback 5");
    expect_color(&px, 8, 40, magenta, "the parent's own entry covers the free area");
    expect_color(&px, 36, 4, white, "tile A draws over the parent's entry");
    expect_color(&px, 40, 40, green, "tile B draws over the parent's entry");
    println!("ok: parent entries draw under the tiles");

    // Rejections.
    let other = ctx
      .create_draw_target(spec(W, H, [0.0; 4], "other"), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("other");
    let err = ctx.set_target_textures(other, &[TextureBinding::new("uTex", a)]).expect_err("tile as source must error");
    assert!(err.contains("sub-target"), "tile-as-source error says so: {err}");
    println!("ok: a tile cannot be a sampler source ({err})");
    let err =
      ctx.set_target_textures(a, &[TextureBinding::new("uTex", parent)]).expect_err("parent into tile must error");
    assert!(err.contains("feedback"), "parent-into-tile error names feedback: {err}");
    println!("ok: a tile cannot sample its parent ({err})");
    let err = ctx.create_sub_target(a, 0, 0, spec(8, 8, [0.0; 4], "nested")).expect_err("nesting must error");
    assert!(err.contains("nest"), "nesting error says so: {err}");
    println!("ok: tiles do not nest ({err})");
    let err = ctx.depth_texture(a).expect_err("tile depth texture must error");
    assert!(err.contains("parent"), "tile depth error points at the parent: {err}");
    println!("ok: a tile's depth is its parent's ({err})");
    let err = ctx.set_target_rect(parent, 0, 0, 8, 8).expect_err("rect on a parent must error");
    assert!(err.contains("not a sub-target"), "rect-on-parent error says so: {err}");
    println!("ok: setTargetRect is for tiles only ({err})");

    println!("sub-target semantics verified");
  });
}

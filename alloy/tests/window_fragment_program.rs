//! A `compile_fragment_program` program at its two kinds of use, on the real
//! GL path, against the raw spellings that re-type the vertex stage:
//!   - as the window shader it presents upright: vUV is top-left over the
//!     window (the runtime vertex stage's orientation uniform, set by the
//!     window pass alone), pixel for pixel what a raw program that flips v
//!     itself presents;
//!   - as a target's program, rendered after it served the window pass in
//!     the same run, it is not flipped (the orientation is written on every
//!     pass), pixel for pixel what a raw program with `vUV = p` renders.
//!
//! Run: cargo test -p alloy --test window_fragment_program

mod common;

use std::time::Instant;

use alloy::renderer::prelude::*;
use alloy::renderer::{Color, DisplayList, DisplayListBuilder, ISize, Paint, Point, Rect, Size};
use alloy::{DrawSpec, PipelineDesc, SamplerState, ShaderStage, TargetSpec, WindowShader};

// The window, wider than tall, in pixels.
const W: u32 = 64;
const H: u32 = 32;
const FPS: u32 = 60;

// Ignores the frame: the gradient alone shows the orientation.
const GRADIENT: &str = "void main() { fragColor = vec4(vUV, 0.0, 1.0); }";
const GRADIENT_COMPLETE: &str = "#version 300 es
precision highp float;
in vec2 vUV;
out vec4 fragColor;
void main() { fragColor = vec4(vUV, 0.0, 1.0); }
";

// The raw spellings of the covering triangle: as a window program (FBO 0 is
// y-up, so the program flips v itself) and as an offscreen one.
const VERTEX_WINDOW: &str = "#version 300 es
out vec2 vUV;
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  vUV = vec2(p.x, 1.0 - p.y);
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";
const VERTEX_OFFSCREEN: &str = "#version 300 es
out vec2 vUV;
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  vUV = p;
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";

// A channel below LOW reads as 0 and above HIGH as 1: the gradient's first
// and last pixel centers sit half a pixel in from each edge.
const LOW: u8 = 16;
const HIGH: u8 = 239;

fn backdrop() -> DisplayList {
  let mut paint = Paint::default();
  paint.set_color(Color { red: 0.0, green: 0.0, blue: 1.0, alpha: 1.0 });
  let mut builder = DisplayListBuilder::new(None);
  builder.draw_rect(&Rect::new(Point::new(0.0, 0.0), Size::new(W as f32, H as f32)), &paint);
  builder.build().expect("build the backdrop")
}

fn window_shader(program: u64) -> WindowShader {
  WindowShader {
    program,
    params: Vec::new(),
    textures: Vec::new(),
    vertex_count: alloy::COVERING_TRIANGLE_VERTICES,
    previous: false,
  }
}

fn target_spec() -> TargetSpec {
  TargetSpec {
    width: W,
    height: H,
    clear_color: [0.0; 4],
    sampler: SamplerState::default(),
    manual: false,
    load: false,
    samples: 1,
    label: None,
  }
}

fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
  let i = ((y * width + x) * 4) as usize;
  [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

// The gradient's corners read top-left origin: red grows left to right,
// green top to bottom (rows top-first, as every readback returns them).
fn expect_upright(pixels: &[u8], width: u32, height: u32, what: &str) {
  let top_left = pixel(pixels, width, 0, 0);
  let top_right = pixel(pixels, width, width - 1, 0);
  let bottom_left = pixel(pixels, width, 0, height - 1);
  assert!(top_left[0] < LOW && top_left[1] < LOW, "{what}: top-left {top_left:?}");
  assert!(top_right[0] > HIGH && top_right[1] < LOW, "{what}: top-right {top_right:?}");
  assert!(bottom_left[0] < LOW && bottom_left[1] > HIGH, "{what}: bottom-left {bottom_left:?}");
  println!("ok: {what} is upright");
}

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "window fragment program probe",
    ISize::new(W as i64, H as i64),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let mut frame = 0;
    let mut present = || {
      frame += 1;
      ctx.submit(backdrop(), alloy::PresentDamage::Full, Vec::new(), Instant::now(), frame).expect("frame submit");
      ctx.read_window().expect("window readback")
    };

    // The shorthand as the window shader.
    let program = ctx.compile_fragment_program(GRADIENT, true, Some("gradient".into())).expect("compile the program");
    ctx.set_window_shader(Some(window_shader(program))).expect("set the window shader");
    let (width, height, shorthand) = present();
    expect_upright(&shorthand, width, height, "the compileFragmentProgram window shader");

    // The raw window spelling: its own vertex stage flips v.
    let vs = ctx.compile_shader_stage(ShaderStage::Vertex, VERTEX_WINDOW, false).expect("window vertex stage");
    let fs = ctx.compile_shader_stage(ShaderStage::Fragment, GRADIENT_COMPLETE, false).expect("fragment stage");
    let raw = ctx.link_shader_program(vs, fs, None).expect("link the raw window program");
    ctx.set_window_shader(Some(window_shader(raw))).expect("set the raw window shader");
    let (_, _, raw_pixels) = present();
    assert_eq!(shorthand, raw_pixels, "the shorthand window shader is the raw flipped spelling, pixel for pixel");
    println!("ok: the window shader matches the raw spelling that flips v itself");

    // The same program as a target's, after it served the window pass:
    // written back to 0, so not flipped.
    ctx.set_window_shader(Some(window_shader(program))).expect("set the shorthand again");
    present();
    let pipeline = ctx.create_render_pipeline(program, PipelineDesc::default(), None).expect("pipeline");
    let target = ctx.create_shader_target(pipeline, target_spec(), DrawSpec::default()).expect("target");
    let (_, _, target_pixels) = ctx.read_texture_by_id(target).expect("target readback");
    expect_upright(&target_pixels, W, H, "the same program as a target");
    let vs = ctx.compile_shader_stage(ShaderStage::Vertex, VERTEX_OFFSCREEN, false).expect("offscreen vertex stage");
    let raw = ctx.link_shader_program(vs, fs, None).expect("link the raw offscreen program");
    let raw_pipeline = ctx.create_render_pipeline(raw, PipelineDesc::default(), None).expect("raw pipeline");
    let raw_target = ctx.create_shader_target(raw_pipeline, target_spec(), DrawSpec::default()).expect("raw target");
    let (_, _, raw_target_pixels) = ctx.read_texture_by_id(raw_target).expect("raw target readback");
    assert_eq!(target_pixels, raw_target_pixels, "the target matches the raw vUV = p spelling, pixel for pixel");
    println!("ok: the same program renders a target unflipped after a window pass");

    ctx.set_window_shader(None).expect("clear the window shader");
    println!("window fragment program: all checks passed");
  });
}

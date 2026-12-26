//! Sampleable depth, asserted on the real GL path: a draw target created
//! with `DepthStorage::Texture` exposes its depth under an id of its own
//! (`depth_texture`), and a fragment target sampling that id reads window
//! depth in `.r`. Asserts the depth of a near quad, a far quad and the
//! cleared background; that a per-entry move re-renders the SAMPLER through
//! the depth edge (the flush graph aliases a depth id to its target); that
//! a resize keeps the depth id valid; that the id is sampler-only (readback
//! and copy refuse, depth-less targets have none, multisampling is refused
//! at create); and that the adopted depth texture displays through a
//! display list (the red channel carries the depth).
//!
//! Run: cargo test -p alloy --test depth_texture

mod common;

use alloy::renderer::prelude::*;
use alloy::renderer::{DisplayListBuilder, ISize, Point, Rect, Size, TextureSampling};

const W: u32 = 128;
const H: u32 = 128;

// Two quads side by side, 6 vertices each: A (left half), B (right half),
// both spanning y in [-0.5, 0.5] so the top rows stay background.
fn quad(x0: f32, x1: f32, y0: f32, y1: f32) -> [[f32; 2]; 6] {
  [[x0, y0], [x1, y0], [x1, y1], [x0, y0], [x1, y1], [x0, y1]]
}

fn vertex_bytes() -> Vec<u8> {
  let mut bytes = Vec::new();
  for q in [quad(-1.0, 0.0, -0.5, 0.5), quad(0.0, 1.0, -0.5, 0.5)] {
    for [x, y] in q {
      bytes.extend_from_slice(&x.to_ne_bytes());
      bytes.extend_from_slice(&y.to_ne_bytes());
    }
  }
  bytes
}

const VERTEX_SRC: &str = r"
in vec2 pos;
uniform float uZ;
void main() {
  gl_Position = vec4(pos, uZ, 1.0);
}
";

const FRAGMENT_SRC: &str = r"
void main() {
  fragColor = vec4(1.0);
}
";

// The consumer: a fragment target reading the depth id as grey.
const VIEW_SRC: &str = r"
uniform sampler2D uDepth;
void main() {
  float d = texture(uDepth, vUV).r;
  fragColor = vec4(d, d, d, 1.0);
}
";

fn expect_grey(pixels: &[u8], x: u32, y: u32, expected: u8, what: &str) {
  let i = ((y * W + x) * 4) as usize;
  let (r, g, b, a) = (pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]);
  let close = |actual: u8| (actual as i32 - expected as i32).abs() <= 2;
  assert!(
    close(r) && close(g) && close(b) && a == 255,
    "{what} at ({x},{y}): got ({r},{g},{b},{a}), expected grey {expected}"
  );
  println!("ok: {what} at ({x},{y}) = {r}");
}

fn target_spec(samples: u32, manual: bool) -> alloy::TargetSpec {
  alloy::TargetSpec {
    width: W,
    height: H,
    clear_color: [0.0, 0.0, 0.0, 1.0],
    sampler: alloy::SamplerState::default(),
    manual,
    load: false,
    samples,
    label: Some("depth-probe".to_string()),
  }
}

fn params(list: &[(&str, f32)]) -> Vec<(String, alloy::ParamValue)> {
  list.iter().map(|(n, v)| (n.to_string(), alloy::ParamValue::Scalar(*v))).collect()
}

// Window depth of a clip z: the default depth range maps z in [-1, 1] to
// [0, 1], then 8-bit grey.
fn depth_grey(z: f32) -> u8 {
  ((z * 0.5 + 0.5) * 255.0).round() as u8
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
    "depth texture probe",
    ISize::new(400, 300),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let buffer = ctx.create_gpu_buffer(&vertex_bytes(), None).expect("create vertex buffer");
    let vs = ctx.compile_shader_stage(alloy::ShaderStage::Vertex, VERTEX_SRC, true).expect("compile vertex stage");
    let fs =
      ctx.compile_shader_stage(alloy::ShaderStage::Fragment, FRAGMENT_SRC, true).expect("compile fragment stage");
    let program = ctx.link_shader_program(vs, fs, None).expect("link program");
    let pipeline = ctx
      .create_render_pipeline(
        program,
        alloy::PipelineDesc {
          buffers: vec![alloy::BufferLayout::vertex(vec![("pos".to_string(), alloy::AttrFormat::Float32x2)])],
          depth: Some(alloy::DepthState { write: true }),
          ..alloy::PipelineDesc::default()
        },
        None,
      )
      .expect("depth pipeline");
    let entry = |first: i32, z: f32| alloy::DrawSpec {
      pipeline,
      buffers: [buffer, 0, 0, 0, 0, 0, 0, 0],
      draw: alloy::DrawRange { first_vertex: first, vertex_count: 6, instance_count: 1 },
      params: params(&[("uZ", z)]),
      ..alloy::DrawSpec::default()
    };

    // Multisampling and a depth texture do not combine: refused at create.
    let err = ctx
      .create_draw_target(target_spec(4, false), alloy::DepthStorage::Texture, alloy::TextureFormat::Rgba8)
      .expect_err("depth texture with samples must error");
    assert!(err.contains("multisampled"), "MSAA rejection names the conflict: {err}");
    println!("ok: depth texture + samples rejected ({err})");

    let target = ctx
      .create_draw_target(target_spec(1, false), alloy::DepthStorage::Texture, alloy::TextureFormat::Rgba8)
      .expect("create draw target");
    let depth = ctx.depth_texture(target).expect("depth texture id");
    assert_ne!(depth, target, "the depth id is its own id");
    let _a = ctx.add_draw(target, entry(0, -0.5), None).expect("add draw A");
    let b = ctx.add_draw(target, entry(6, 0.5), None).expect("add draw B");

    // A depth-less draw target has no depth id.
    let flat = ctx
      .create_draw_target(target_spec(1, false), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create flat target");
    let err = ctx.depth_texture(flat).expect_err("flat target must have no depth id");
    assert!(err.contains("no depth texture"), "missing-depth error says so: {err}");
    println!("ok: depth-less target has no depth id ({err})");

    // The consumer samples the depth id like any texture.
    let view = ctx
      .create_shader_texture(
        W,
        H,
        VIEW_SRC,
        true,
        &[],
        &[alloy::TextureBinding::new("uDepth", depth)],
        alloy::SamplerState::default(),
        None,
      )
      .expect("create depth viewer");
    let (_, _, px) = ctx.read_texture_by_id(view).expect("viewer readback");
    expect_grey(&px, 32, 64, depth_grey(-0.5), "near quad A depth");
    expect_grey(&px, 96, 64, depth_grey(0.5), "far quad B depth");
    expect_grey(&px, 64, 8, 255, "background depth is the far plane");

    // Moving B re-renders the target AND its sampler: the viewer's edge to
    // the depth id must resolve to the target that renders it.
    ctx.set_draw_params(target, b, &params(&[("uZ", -0.9)])).expect("move B nearer");
    let (_, _, px) = ctx.read_texture_by_id(view).expect("viewer readback after move");
    expect_grey(&px, 96, 64, depth_grey(-0.9), "B moved nearer propagates through the depth edge");

    // A resize gives the depth a fresh name at the same id; the viewer keeps
    // sampling it.
    ctx.resize_target(target, 64, 64).expect("resize target");
    let (_, _, px) = ctx.read_texture_by_id(view).expect("viewer readback after resize");
    expect_grey(&px, 32, 64, depth_grey(-0.5), "A depth after resize");
    expect_grey(&px, 96, 64, depth_grey(-0.9), "B depth after resize");
    let entry_after = ctx.textures.get(depth).expect("depth entry after resize");
    assert_eq!((entry_after.width(), entry_after.height()), (64, 64), "depth entry follows the resize");
    println!("ok: depth entry is 64x64 after resize");

    // Sampler-only: no readback, no copy.
    let err = ctx.read_texture_by_id(depth).expect_err("depth readback must error");
    assert!(err.contains("sampler-only"), "readback rejection says sampler-only: {err}");
    println!("ok: depth readback rejected ({err})");
    let manual = ctx
      .create_draw_target(target_spec(1, true), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create manual target");
    let err = ctx.copy_texture(depth, manual).expect_err("depth copy must error");
    assert!(err.contains("sampler-only"), "copy rejection says sampler-only: {err}");
    println!("ok: depth copy rejected ({err})");
    // ... no upload, no pixel resize (both would replace the storage the
    // target renders into) ...
    let zeros = vec![0u8; (64 * 64 * 4) as usize];
    let err = ctx.update_texture(depth, &zeros, 0).expect_err("depth upload must error");
    assert!(err.contains("not uploadable"), "upload rejection says so: {err}");
    println!("ok: depth upload rejected ({err})");
    let err = ctx.resize_texture(depth, 64, 64, &zeros).expect_err("depth pixel resize must error");
    assert!(err.contains("setTargetSize"), "pixel-resize rejection points at setTargetSize: {err}");
    println!("ok: depth pixel resize rejected ({err})");
    // ... and no linear override on a binding: a depth texture only samples
    // complete at nearest, so the override would read zero.
    let linear = alloy::TextureBinding {
      name: "uDepth".to_string(),
      id: depth,
      sampler: alloy::SamplerOverride { filter: Some(alloy::SamplerFilter::Linear), wrap: None },
    };
    let err = ctx
      .create_shader_texture(W, H, VIEW_SRC, true, &[], &[linear], alloy::SamplerState::default(), None)
      .expect_err("linear override on depth must error");
    assert!(err.contains("nearest"), "linear-override rejection explains nearest: {err}");
    println!("ok: linear override on depth rejected ({err})");

    // Display: the adopted depth texture draws through a display list. The
    // depth arrives in the red channel (ES 3.0 samples a depth texture as
    // (d, 0, 0, 1); a driver that widens it to grey is also accepted).
    ctx.resize_target(target, W, H).expect("resize target back");
    let entry = ctx.textures.get(depth).expect("depth entry");
    let depth_tex = entry.handle.as_ref().expect("depth texture is 2D");
    let mut dl = DisplayListBuilder::new(None);
    let full = Rect::new(Point::new(0.0, 0.0), Size::new(W as f32, H as f32));
    dl.draw_texture_rect(depth_tex, &full, &full, TextureSampling::Nearest, None);
    let shown = ctx
      .render_display_list_to_texture(&dl.build().expect("build display list"), W, H, true)
      .expect("display the depth texture");
    let px = ctx.read_texture(&shown, W, H).expect("displayed depth readback");
    let i = ((64 * W + 32) * 4) as usize;
    let (r, g, b_, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
    let expected = depth_grey(-0.5);
    assert!(
      (r as i32 - expected as i32).abs() <= 2 && a == 255,
      "displayed depth at (32,64): got ({r},{g},{b_},{a}), expected red {expected}"
    );
    println!("ok: displayed depth texture at (32,64) = ({r},{g},{b_},{a}) (red = depth)");

    println!("depth texture probe: all checks passed");
  });
}

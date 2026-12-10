//! Pipeline blend modes, asserted on the real GL path: two overlapping
//! splats drawn in one additive pass accumulate (the overlap pixel is the sum
//! of both, brighter than either splat alone), while the default "none"
//! overwrites (the overlap pixel equals a single splat). Background pixels
//! carry the clear color in both modes. The additive case then runs again
//! through the split object model (compile stages -> link -> render pipeline
//! -> target) and must pixel-match the fused create.
//!
//! Run: cargo test -p alloy --test pipeline_blend

use alloy::renderer::ISize;

const W: u32 = 128;
const H: u32 = 128;

// Each splat writes this color; the additive overlap must read back doubled.
const SPLAT: [f32; 3] = [0.4, 0.3, 0.2];

// Passthrough clip-space quad pair: two overlapping axis-aligned quads
// (x in [-0.75, 0.25] and [-0.25, 0.75], y in [-0.5, 0.5]), 6 vertices each.
fn quad(x0: f32, x1: f32, y0: f32, y1: f32) -> [[f32; 2]; 6] {
  [[x0, y0], [x1, y0], [x1, y1], [x0, y0], [x1, y1], [x0, y1]]
}

fn vertex_bytes() -> Vec<u8> {
  let mut bytes = Vec::new();
  for q in [quad(-0.75, 0.25, -0.5, 0.5), quad(-0.25, 0.75, -0.5, 0.5)] {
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

const FRAGMENT_SRC: &str = r"
void main() {
  fragColor = vec4(0.4, 0.3, 0.2, 1.0);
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

fn to_u8(v: f32) -> u8 {
  (v.min(1.0) * 255.0).round() as u8
}

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

fn main() {
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "pipeline blend probe",
    ISize::new(400, 300),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let buffer = ctx.create_gpu_buffer(&vertex_bytes(), None).expect("create vertex buffer");

    let spec = |blend: Option<alloy::BlendMode>| alloy::PipelineSpec {
      vertex_src: VERTEX_SRC.to_string(),
      fragment_src: FRAGMENT_SRC.to_string(),
      header: true,
      pipeline: alloy::PipelineDesc {
        buffers: vec![alloy::BufferLayout::vertex(vec![("pos".to_string(), alloy::AttrFormat::Float32x2)])],
        blend,
        ..alloy::PipelineDesc::default()
      },
      target: alloy::TargetSpec {
        width: W,
        height: H,
        clear_color: [0.0, 0.0, 0.0, 1.0],
        sampler: alloy::SamplerState::default(),
        manual: false,
        load: false,
        samples: 1,
        label: None,
      },
      entry: alloy::DrawSpec { buffers: [buffer, 0, 0, 0, 0, 0, 0, 0], ..alloy::DrawSpec::default() },
    };

    // Sample columns: x=32 lands in the left splat only, x=96 in the right
    // only, x=64 in the overlap; (64, 8) is above both quads (background).
    let single = (to_u8(SPLAT[0]), to_u8(SPLAT[1]), to_u8(SPLAT[2]), 255);
    let doubled = (to_u8(SPLAT[0] * 2.0), to_u8(SPLAT[1] * 2.0), to_u8(SPLAT[2] * 2.0), 255);

    let add_id = ctx.create_pipeline_texture(spec(Some(alloy::BlendMode::Add))).expect("create additive pipeline");
    let (_, _, add) = ctx.read_texture_by_id(add_id).expect("additive readback");
    expect_color(&add, 64, 8, (0, 0, 0, 255), "add: background is the clear color");
    expect_color(&add, 32, 64, single, "add: left splat alone");
    expect_color(&add, 96, 64, single, "add: right splat alone");
    expect_color(&add, 64, 64, doubled, "add: overlap accumulates to the sum of both splats");

    let none_id = ctx.create_pipeline_texture(spec(None)).expect("create overwrite pipeline");
    let (_, _, none) = ctx.read_texture_by_id(none_id).expect("overwrite readback");
    expect_color(&none, 64, 8, (0, 0, 0, 255), "none: background is the clear color");
    expect_color(&none, 32, 64, single, "none: left splat alone");
    expect_color(&none, 64, 64, single, "none: overlap overwrites, no accumulation");

    // The same additive draw through the split object model; the standard
    // header gives the raw stages the preamble the fused sources rely on.
    let vs = ctx.compile_shader_stage(alloy::ShaderStage::Vertex, VERTEX_SRC, true).expect("compile vertex stage");
    let fs =
      ctx.compile_shader_stage(alloy::ShaderStage::Fragment, FRAGMENT_SRC, true).expect("compile fragment stage");
    let program = ctx.link_shader_program(vs, fs, None).expect("link program");
    let pipeline = ctx
      .create_render_pipeline(
        program,
        alloy::PipelineDesc {
          buffers: vec![alloy::BufferLayout::vertex(vec![("pos".to_string(), alloy::AttrFormat::Float32x2)])],
          blend: Some(alloy::BlendMode::Add),
          ..alloy::PipelineDesc::default()
        },
        None,
      )
      .expect("create render pipeline");
    let split_id = ctx
      .create_shader_target(
        pipeline,
        alloy::TargetSpec {
          width: W,
          height: H,
          clear_color: [0.0, 0.0, 0.0, 1.0],
          sampler: alloy::SamplerState::default(),
          manual: false,
          load: false,
          samples: 1,
          label: None,
        },
        alloy::DrawSpec { buffers: [buffer, 0, 0, 0, 0, 0, 0, 0], ..alloy::DrawSpec::default() },
      )
      .expect("create shader target");
    let (_, _, split) = ctx.read_texture_by_id(split_id).expect("split-path readback");
    expect_color(&split, 32, 64, single, "split path: left splat alone");
    expect_color(&split, 64, 64, doubled, "split path: overlap matches the fused create");

    image::save_buffer("/tmp/pipeline_blend.png", &add, W, H, image::ColorType::Rgba8).expect("save png");
    println!("saved /tmp/pipeline_blend.png; blend semantics verified");
  });
}

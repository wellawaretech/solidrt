//! The fused creates over the raw shading layer, on the real GL path:
//!   - a fused shader texture pixel-matches its documented raw spelling
//!     (`compile_fragment_program` + `create_render_pipeline` +
//!     `create_shader_target`, default draw), and the inventory shows both
//!     as kind "pipeline" drawing the covering triangle, the fused one with
//!     no program id;
//!   - an attributeless pipeline texture with no draw range draws the
//!     covering triangle too;
//!   - a complete source under `header: false` compiles as written and its
//!     `vec3 iResolution` fills (w, h, 1);
//!   - the header rule's two mismatches throw on every compile entry, with
//!     the stage named.
//!
//! Run: cargo test -p alloy --test fused_create

mod common;

use alloy::renderer::ISize;
use alloy::{DrawSpec, PipelineDesc, PipelineSpec, SamplerState, ShaderStage, TargetSpec, COVERING_TRIANGLE_VERTICES};

const W: u32 = 64;
const H: u32 = 32;

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

// Asymmetric in both axes, so a flip or a transpose shows.
const BODY: &str = "void main() { fragColor = vec4(vUV, 0.25, 1.0); }";

// The header rule's two messages (gl::program), the contract the JS
// surface documents.
const HAS_VERSION: &str = "this source has its own #version line: pass header: false";
const NEEDS_VERSION: &str = "a complete source starts with #version 300 es, or pass header: true";

// The complete source's iResolution scale: x and y read back at half
// intensity, z (1 by contract) at full.
const RES_SCALE: f32 = 2.0;

fn complete_source() -> String {
  format!(
    "#version 300 es
precision highp float;
in vec2 vUV;
out vec4 fragColor;
uniform vec3 iResolution;
void main() {{
  fragColor = vec4(iResolution.x / {x:.1}, iResolution.y / {y:.1}, iResolution.z, 1.0);
}}
",
    x = W as f32 * RES_SCALE,
    y = H as f32 * RES_SCALE,
  )
}

// A covering-triangle vertex stage for the pipeline texture: attributeless,
// so its default draw range is the covering triangle.
const COVER_VERTEX: &str = "out vec2 vUV;
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  vUV = p;
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";
const COVER_FRAGMENT: &str = "in vec2 vUV;
void main() { fragColor = vec4(vUV, 0.25, 1.0); }
";

// Readback tolerance per channel (one 8-bit step of rounding).
const TOLERANCE: i32 = 1;
const HALF: u8 = 128;
const FULL: u8 = 255;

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

fn pixel(pixels: &[u8], x: u32, y: u32) -> [u8; 4] {
  let i = ((y * W + x) * 4) as usize;
  [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

fn close(a: u8, b: u8) -> bool {
  (a as i32 - b as i32).abs() <= TOLERANCE
}

fn expect_err(result: Result<u64, String>, wanted: &[&str], what: &str) {
  let err = result.expect_err(what);
  for part in wanted {
    assert!(err.contains(part), "{what}: '{err}' lacks '{part}'");
  }
  println!("ok: {what} ({err})");
}

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "fused create probe",
    ISize::new(W as i64, H as i64),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    // The fused create and its raw spelling.
    let fused = ctx
      .create_shader_texture(W, H, BODY, true, &[], &[], SamplerState::default(), None)
      .expect("create the fused shader texture");
    let program = ctx.compile_fragment_program(BODY, true, Some("body".into())).expect("compile the program");
    let pipeline =
      ctx.create_render_pipeline(program, PipelineDesc::default(), None).expect("create the attributeless pipeline");
    let split =
      ctx.create_shader_target(pipeline, target_spec(), DrawSpec::default()).expect("create the split target");
    let (_, _, fused_pixels) = ctx.read_texture_by_id(fused).expect("fused readback");
    let (_, _, split_pixels) = ctx.read_texture_by_id(split).expect("split readback");
    assert_eq!(fused_pixels, split_pixels, "the fused create is its raw spelling, pixel for pixel");
    let top_left = pixel(&fused_pixels, 0, 0);
    let bottom_right = pixel(&fused_pixels, W - 1, H - 1);
    assert!(top_left[0] < HALF && top_left[1] < HALF, "vUV is top-left at row 0: {top_left:?}");
    assert!(bottom_right[0] > HALF && bottom_right[1] > HALF, "vUV reaches (1, 1) bottom-right: {bottom_right:?}");
    println!("ok: fused shader texture matches compileFragmentProgram + pipeline + target");

    // The inventory: both fixed single-entry targets drawing the covering
    // triangle; only the split one names its program.
    let resources = ctx.gpu_resources();
    let info = |id: u64| resources.pipelines.iter().find(|p| p.texture_id == id).expect("target in the inventory");
    let (f, s) = (info(fused), info(split));
    assert_eq!((f.kind, s.kind), ("pipeline", "pipeline"), "one target kind");
    assert_eq!(f.draw_count, Some(COVERING_TRIANGLE_VERTICES), "the fused draw is the covering triangle");
    assert_eq!(
      s.draw_count,
      Some(COVERING_TRIANGLE_VERTICES),
      "the attributeless default draw is the covering triangle"
    );
    assert_eq!(f.program_id, None, "the fused target owns its program alone");
    assert_eq!(s.program_id, Some(program), "the split target names its program");
    assert!(resources.programs.iter().any(|p| p.id == program), "the program is registered");
    println!("ok: inventory kind \"pipeline\", drawCount 3, programId None on the fused target");

    // An attributeless pipeline texture with no draw range: the covering
    // triangle by default as well.
    let spec = PipelineSpec {
      vertex_src: COVER_VERTEX.to_string(),
      fragment_src: COVER_FRAGMENT.to_string(),
      header: true,
      pipeline: PipelineDesc::default(),
      target: target_spec(),
      entry: DrawSpec::default(),
    };
    let cover = ctx.create_pipeline_texture(spec).expect("create the attributeless pipeline texture");
    let (_, _, cover_pixels) = ctx.read_texture_by_id(cover).expect("pipeline texture readback");
    assert_eq!(cover_pixels, fused_pixels, "the attributeless pipeline texture draws the covering triangle");
    println!("ok: attributeless pipeline texture defaults to the covering triangle");

    // A complete source under header: false, vec3 iResolution = (w, h, 1).
    let complete = complete_source();
    let full = ctx
      .create_shader_texture(W, H, &complete, false, &[], &[], SamplerState::default(), None)
      .expect("create from a complete source");
    let (_, _, pixels) = ctx.read_texture_by_id(full).expect("complete source readback");
    let [r, g, b, a] = pixel(&pixels, W / 2, H / 2);
    assert!(close(r, HALF) && close(g, HALF) && b == FULL && a == FULL, "iResolution (w, h, 1): ({r},{g},{b},{a})");
    println!("ok: header: false compiles as written, vec3 iResolution fills (w, h, 1)");

    // The two mismatches on every compile entry.
    let tex =
      |src: &str, header: bool| ctx.create_shader_texture(W, H, src, header, &[], &[], SamplerState::default(), None);
    expect_err(tex(&complete, true), &["fragment shader:", HAS_VERSION], "shader texture: #version with header");
    expect_err(tex(BODY, false), &["fragment shader:", NEEDS_VERSION], "shader texture: no #version without header");
    expect_err(
      ctx.compile_fragment_program(&complete, true, None),
      &["fragment shader:", HAS_VERSION],
      "fragment program: #version with header",
    );
    expect_err(
      ctx.compile_fragment_program(BODY, false, None),
      &["fragment shader:", NEEDS_VERSION],
      "fragment program: no #version without header",
    );
    expect_err(
      ctx.compile_shader_stage(ShaderStage::Fragment, &complete, true),
      &["fragment shader:", HAS_VERSION],
      "stage: #version with header",
    );
    expect_err(
      ctx.compile_shader_stage(ShaderStage::Fragment, BODY, false),
      &["fragment shader:", NEEDS_VERSION],
      "stage: no #version without header",
    );
    let pipeline_texture = |vertex: &str, fragment: &str, header: bool| {
      ctx.create_pipeline_texture(PipelineSpec {
        vertex_src: vertex.to_string(),
        fragment_src: fragment.to_string(),
        header,
        pipeline: PipelineDesc::default(),
        target: target_spec(),
        entry: DrawSpec::default(),
      })
    };
    let complete_vertex = format!("#version 300 es\n{COVER_VERTEX}");
    expect_err(
      pipeline_texture(&complete_vertex, COVER_FRAGMENT, true),
      &["vertex shader:", HAS_VERSION],
      "pipeline texture: a #version vertex stage with header",
    );
    expect_err(
      pipeline_texture(COVER_VERTEX, COVER_FRAGMENT, false),
      &["vertex shader:", NEEDS_VERSION],
      "pipeline texture: no #version without header",
    );
    expect_err(
      pipeline_texture(COVER_VERTEX, &complete, true),
      &["fragment shader:", HAS_VERSION],
      "pipeline texture: a #version fragment stage with header",
    );
    println!("fused create: all checks passed");
  });
}

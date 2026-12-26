//! Indexed draws and face culling, asserted on the real GL path. A quad as 4
//! vertices + 6 indices (the sharing real meshes want) drawn uint16 and
//! uint32, the index-spelled range (firstIndex/indexCount) with its bounds
//! and vocabulary guards, index-buffer writes re-rendering the target, the
//! indexed single-draw create, and cull "back"/"front" against the fixed
//! counter-clockwise-front winding rule.
//!
//! Run: cargo test -p alloy --test draw_indexed

mod common;

use alloy::renderer::ISize;

const W: u32 = 128;
const H: u32 = 128;

// One quad, 4 shared corner vertices; the diagonal v0-v2 splits it into
// triangle A (0,2,1) and B (0,3,2). Both triangles wind counter-clockwise
// as displayed (the front-face rule; clip y = -1 is the displayed top row).
fn quad_vertices() -> Vec<u8> {
  let mut bytes = Vec::new();
  for [x, y] in [[-0.5f32, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]] {
    bytes.extend_from_slice(&x.to_ne_bytes());
    bytes.extend_from_slice(&y.to_ne_bytes());
  }
  bytes
}

const QUAD_INDICES: [u16; 6] = [0, 2, 1, 0, 3, 2];

fn indices_u16() -> Vec<u8> {
  QUAD_INDICES.iter().flat_map(|i| i.to_ne_bytes()).collect()
}

fn indices_u32() -> Vec<u8> {
  QUAD_INDICES.iter().flat_map(|i| (*i as u32).to_ne_bytes()).collect()
}

const VERTEX_SRC: &str = r"
in vec2 pos;
void main() {
  gl_Position = vec4(pos, 0.0, 1.0);
}
";

const FRAGMENT_SRC: &str = r"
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

fn target_spec() -> alloy::TargetSpec {
  alloy::TargetSpec {
    width: W,
    height: H,
    clear_color: [0.0, 0.0, 0.0, 1.0],
    sampler: alloy::SamplerState::default(),
    manual: false,
    load: false,
    samples: 1,
    label: None,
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
    "draw indexed probe",
    ISize::new(400, 300),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let vertices = ctx.create_gpu_buffer(&quad_vertices(), None).expect("create vertex buffer");
    let idx16 = ctx.create_gpu_buffer(&indices_u16(), None).expect("create u16 index buffer");
    let idx32 = ctx.create_gpu_buffer(&indices_u32(), None).expect("create u32 index buffer");

    let vs = ctx.compile_shader_stage(alloy::ShaderStage::Vertex, VERTEX_SRC, true).expect("compile vertex stage");
    let fs =
      ctx.compile_shader_stage(alloy::ShaderStage::Fragment, FRAGMENT_SRC, true).expect("compile fragment stage");
    let prog = ctx.link_shader_program(vs, fs, None).expect("link program");

    let desc = |cull: Option<alloy::CullMode>| alloy::PipelineDesc {
      buffers: vec![alloy::BufferLayout::vertex(vec![("pos".to_string(), alloy::AttrFormat::Float32x2)])],
      cull,
      ..alloy::PipelineDesc::default()
    };
    let plain = ctx.create_render_pipeline(prog, desc(None), None).expect("plain pipeline");
    let cull_back = ctx.create_render_pipeline(prog, desc(Some(alloy::CullMode::Back)), None).expect("back pipeline");
    let cull_front =
      ctx.create_render_pipeline(prog, desc(Some(alloy::CullMode::Front)), None).expect("front pipeline");

    let entry = |pipeline: u64, index: Option<(u64, alloy::IndexFormat)>, color: alloy::ParamValue| alloy::DrawSpec {
      pipeline,
      buffers: [vertices, 0, 0, 0, 0, 0, 0, 0],
      index,
      params: params(&[("uColor", color)]),
      ..alloy::DrawSpec::default()
    };

    // Sample points: the quad center sits on the diagonal, so use the
    // triangle centroids - A at (74,53), B at (53,74) - plus (8,8) outside
    // the quad.
    let red = (255, 0, 0, 255);
    let green = (0, 255, 0, 255);
    let background = (0, 0, 0, 255);

    // A uint16-indexed quad: 4 vertices serve 6 index slots.
    let target = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create draw target");
    let a = ctx
      .add_draw(target, entry(plain, Some((idx16, alloy::IndexFormat::U16)), vec3(1.0, 0.0, 0.0)), None)
      .expect("add indexed draw");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback u16 quad");
    expect_color(&px, 8, 8, background, "outside the quad is the clear color");
    expect_color(&px, 74, 53, red, "u16-indexed triangle A draws");
    expect_color(&px, 53, 74, red, "u16-indexed triangle B draws");

    // The index-spelled range: firstIndex 3 + indexCount 3 keeps triangle B.
    ctx
      .set_draw_range(
        target,
        a,
        alloy::DrawUpdate { first_index: Some(3), index_count: Some(3), ..alloy::DrawUpdate::default() },
      )
      .expect("restrict to triangle B");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after index range");
    expect_color(&px, 74, 53, background, "firstIndex/indexCount drops triangle A");
    expect_color(&px, 53, 74, red, "triangle B keeps drawing");

    // Vocabulary guards: the pair that does not match the entry throws.
    let err = ctx
      .set_draw_range(target, a, alloy::DrawUpdate { vertex_count: Some(3), ..alloy::DrawUpdate::default() })
      .expect_err("vertex keys on an indexed entry must error");
    assert!(err.contains("indexed"), "vocabulary error names the mode: {err}");
    println!("ok: vertex-named range on indexed entry errors ({err})");
    let err = ctx
      .set_draw_range(target, a, alloy::DrawUpdate { index_count: Some(7), ..alloy::DrawUpdate::default() })
      .expect_err("index count past the buffer must error");
    assert!(err.contains("index range"), "bounds error speaks indices: {err}");
    println!("ok: index range past the buffer errors ({err})");

    // A plain entry rejects the index-named keys.
    let b = ctx.add_draw(target, entry(plain, None, vec3(0.0, 1.0, 0.0)), None).expect("add plain draw");
    let err = ctx
      .set_draw_range(target, b, alloy::DrawUpdate { first_index: Some(0), ..alloy::DrawUpdate::default() })
      .expect_err("index keys on a plain entry must error");
    assert!(err.contains("no index buffer"), "vocabulary error names the miss: {err}");
    println!("ok: index-named range on plain entry errors ({err})");
    ctx.remove_draw(target, b).expect("remove plain draw");

    // An unknown index buffer fails at the call site.
    let err = ctx
      .add_draw(target, entry(plain, Some((999, alloy::IndexFormat::U16)), vec3(1.0, 1.0, 1.0)), None)
      .expect_err("unknown index buffer must error");
    assert!(err.contains("index buffer"), "unknown index buffer error says so: {err}");
    println!("ok: unknown index buffer errors ({err})");

    // Writing the index buffer re-renders the target: all-zero indices
    // degenerate every triangle and the quad vanishes.
    ctx
      .set_draw_range(
        target,
        a,
        alloy::DrawUpdate { first_index: Some(0), index_count: Some(6), ..alloy::DrawUpdate::default() },
      )
      .expect("restore the full range");
    ctx.write_gpu_buffer(idx16, &[0u8; 12], 0).expect("degenerate the indices");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after index write");
    expect_color(&px, 53, 74, background, "an index-buffer write re-renders the target");
    ctx.write_gpu_buffer(idx16, &indices_u16(), 0).expect("restore the indices");

    // The uint32 path, via the indexed single-draw create.
    let fixed = ctx
      .create_shader_target(
        plain,
        target_spec(),
        alloy::DrawSpec {
          pipeline: 0,
          buffers: [vertices, 0, 0, 0, 0, 0, 0, 0],
          index: Some((idx32, alloy::IndexFormat::U32)),
          params: params(&[("uColor", vec3(0.0, 1.0, 0.0))]),
          ..alloy::DrawSpec::default()
        },
      )
      .expect("create indexed fixed target");
    let (_, _, px) = ctx.read_texture_by_id(fixed).expect("readback u32 fixed target");
    expect_color(&px, 74, 53, green, "u32-indexed single-draw target draws");

    // Culling against the fixed winding rule (counter-clockwise as
    // displayed = front, WebGPU's framebuffer-space convention): both quad
    // triangles wind CCW on screen, so "back" keeps them and "front"
    // discards them.
    let culled = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create cull target");
    let back_draw = ctx
      .add_draw(culled, entry(cull_back, Some((idx16, alloy::IndexFormat::U16)), vec3(1.0, 0.0, 0.0)), None)
      .expect("add back-cull draw");
    let (_, _, px) = ctx.read_texture_by_id(culled).expect("readback cull back");
    expect_color(&px, 74, 53, red, "cull back keeps displayed-counter-clockwise faces");
    ctx.remove_draw(culled, back_draw).expect("remove back-cull draw");
    ctx
      .add_draw(culled, entry(cull_front, Some((idx16, alloy::IndexFormat::U16)), vec3(1.0, 0.0, 0.0)), None)
      .expect("add front-cull draw");
    let (_, _, px) = ctx.read_texture_by_id(culled).expect("readback cull front");
    expect_color(&px, 74, 53, background, "cull front discards displayed-counter-clockwise faces");

    println!("indexed draw semantics verified");
  });
}

//! Draw targets, asserted on the real GL path: one target holds an ordered,
//! mutable list of draws sharing one depth buffer. Asserts cross-entry
//! occlusion (a later entry drawn behind an earlier one loses in the
//! overlap), per-entry params driving a re-render (moving an entry nearer
//! flips the overlap), list order for a no-depth entry (lands over
//! everything), removal, the depth-compatibility rejection, the fixed-list
//! rejection on single-draw targets, and the zero-entry clear; then the
//! ordering verbs - insert-before placement, setDrawOrder as the draw
//! order, and the full-permutation guard rails.
//!
//! Run: cargo test -p alloy --test draw_list

mod common;

use alloy::renderer::ISize;
use alloy::TextureBinding;

const W: u32 = 128;
const H: u32 = 128;

// Three quads in one interleaved buffer, 6 vertices each: A (left), B
// (right, overlapping A in the center), C (small center square).
fn quad(x0: f32, x1: f32, y0: f32, y1: f32) -> [[f32; 2]; 6] {
  [[x0, y0], [x1, y0], [x1, y1], [x0, y0], [x1, y1], [x0, y1]]
}

fn vertex_bytes() -> Vec<u8> {
  let mut bytes = Vec::new();
  for q in [quad(-0.75, 0.25, -0.5, 0.5), quad(-0.25, 0.75, -0.5, 0.5), quad(-0.25, 0.25, -0.25, 0.25)] {
    for [x, y] in q {
      bytes.extend_from_slice(&x.to_ne_bytes());
      bytes.extend_from_slice(&y.to_ne_bytes());
    }
  }
  bytes
}

// Depth arrives per entry through uZ, color through uColor: two programs so
// entries prove different programs share one pass and one depth buffer.
const VERTEX_SRC: &str = r"
in vec2 pos;
uniform float uZ;
void main() {
  gl_Position = vec4(pos, uZ, 1.0);
}
";

const FRAGMENT_COLOR_SRC: &str = r"
uniform vec3 uColor;
void main() {
  fragColor = vec4(uColor, 1.0);
}
";

const FRAGMENT_GREEN_SRC: &str = r"
void main() {
  fragColor = vec4(0.0, 1.0, 0.0, 1.0);
}
";

// The shared-binding case: paints whatever its (shared or per-entry) uTex
// source holds, sampled at a fixed point so no varyings are needed.
const FRAGMENT_TEX_SRC: &str = r"
uniform sampler2D uTex;
void main() {
  fragColor = texture(uTex, vec2(0.5, 0.5));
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

fn scalar(v: f32) -> alloy::ParamValue {
  alloy::ParamValue::Scalar(v)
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
    "draw list probe",
    ISize::new(400, 300),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let buffer = ctx.create_gpu_buffer(&vertex_bytes(), None).expect("create vertex buffer");

    let vs = ctx.compile_shader_stage(alloy::ShaderStage::Vertex, VERTEX_SRC, true).expect("compile vertex stage");
    let fs_color =
      ctx.compile_shader_stage(alloy::ShaderStage::Fragment, FRAGMENT_COLOR_SRC, true).expect("compile color stage");
    let fs_green =
      ctx.compile_shader_stage(alloy::ShaderStage::Fragment, FRAGMENT_GREEN_SRC, true).expect("compile green stage");
    let prog_color = ctx.link_shader_program(vs, fs_color, None).expect("link color program");
    let prog_green = ctx.link_shader_program(vs, fs_green, None).expect("link green program");

    let attrs = vec![("pos".to_string(), alloy::AttrFormat::Float32x2)];
    let depth_desc = alloy::PipelineDesc {
      buffers: vec![alloy::BufferLayout::vertex(attrs.clone())],
      depth: Some(alloy::DepthState { write: true }),
      ..alloy::PipelineDesc::default()
    };
    let p_color_depth = ctx.create_render_pipeline(prog_color, depth_desc.clone(), None).expect("color pipeline");
    let p_green_depth = ctx.create_render_pipeline(prog_green, depth_desc, None).expect("green pipeline");
    let p_color_flat = ctx
      .create_render_pipeline(
        prog_color,
        alloy::PipelineDesc { buffers: vec![alloy::BufferLayout::vertex(attrs)], ..alloy::PipelineDesc::default() },
        None,
      )
      .expect("flat pipeline");

    let entry = |pipeline: u64, first: i32, params: Vec<(String, alloy::ParamValue)>| alloy::DrawSpec {
      pipeline,
      buffers: [buffer, 0, 0, 0, 0, 0, 0, 0],
      draw: alloy::DrawRange { first_vertex: first, vertex_count: 6, instance_count: 1 },
      params,
      ..alloy::DrawSpec::default()
    };

    // Sample points: (32,64) = A only, (96,64) = B only, (64,64) = A/B
    // overlap and inside C, (64,8) = background above every quad.
    let red = (255, 0, 0, 255);
    let green = (0, 255, 0, 255);
    let blue = (0, 0, 255, 255);
    let background = (0, 0, 0, 255);

    let target = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::Buffer, alloy::TextureFormat::Rgba8)
      .expect("create draw target");
    let a = ctx
      .add_draw(target, entry(p_color_depth, 0, params(&[("uColor", vec3(1.0, 0.0, 0.0)), ("uZ", scalar(-0.5))])), None)
      .expect("add draw A");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after A");
    expect_color(&px, 64, 8, background, "background is the clear color");
    expect_color(&px, 32, 64, red, "A draws red");

    // B is added AFTER A but sits FARTHER (uZ +0.5 vs A's -0.5): the shared
    // depth buffer must reject it in the overlap even though it draws later.
    let b = ctx.add_draw(target, entry(p_green_depth, 6, params(&[("uZ", scalar(0.5))])), None).expect("add draw B");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after B");
    expect_color(&px, 96, 64, green, "B draws green where A is absent");
    expect_color(&px, 64, 64, red, "overlap keeps A: depth occludes the later entry");

    // Per-entry params: move B nearer than A; the overlap flips to green.
    ctx.set_draw_params(target, b, &params(&[("uZ", scalar(-0.9))])).expect("set B params");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after B moved near");
    expect_color(&px, 64, 64, green, "overlap flips to B after its uZ moves nearer");
    expect_color(&px, 32, 64, red, "A keeps its own region");

    // C draws with a no-depth pipeline: it neither tests nor writes, so list
    // order alone puts it on top.
    let c = ctx
      .add_draw(target, entry(p_color_flat, 12, params(&[("uColor", vec3(0.0, 0.0, 1.0))])), None)
      .expect("add draw C");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after C");
    expect_color(&px, 64, 64, blue, "no-depth entry lands over everything, in list order");

    ctx.remove_draw(target, c).expect("remove draw C");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after C removed");
    expect_color(&px, 64, 64, green, "removal restores the entries beneath");
    let err = ctx.set_draw_params(target, c, &params(&[("uZ", scalar(0.0))])).expect_err("removed id must error");
    assert!(err.contains("not found"), "stale draw id error names the miss: {err}");
    println!("ok: removed draw id errors ({err})");

    // Depth compatibility: a depth-testing pipeline cannot join a target
    // without depth storage.
    let flat_target = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create depthless draw target");
    let err = ctx
      .add_draw(
        flat_target,
        entry(p_color_depth, 0, params(&[("uColor", vec3(1.0, 1.0, 1.0)), ("uZ", scalar(0.0))])),
        None,
      )
      .expect_err("depth pipeline into depthless target must error");
    assert!(err.contains("depth"), "depth-compat error names depth: {err}");
    println!("ok: depth-compat rejection ({err})");

    // A zero-entry draw target renders its clear color.
    let (_, _, px) = ctx.read_texture_by_id(flat_target).expect("empty target readback");
    expect_color(&px, 64, 64, background, "zero-entry target is the clear alone");

    // Single-draw targets are fixed lists: add/remove reject.
    let fixed = ctx
      .create_shader_target(
        p_color_flat,
        target_spec(),
        alloy::DrawSpec {
          pipeline: 0,
          buffers: [buffer, 0, 0, 0, 0, 0, 0, 0],
          draw: alloy::DrawRange { first_vertex: 0, vertex_count: 6, instance_count: 1 },
          params: params(&[("uColor", vec3(1.0, 0.0, 0.0))]),
          ..alloy::DrawSpec::default()
        },
      )
      .expect("create fixed target");
    let err =
      ctx.add_draw(fixed, entry(p_color_flat, 0, Vec::new()), None).expect_err("adding to a fixed target must error");
    assert!(err.contains("not a draw target"), "fixed-list error says so: {err}");
    println!("ok: fixed-list rejection ({err})");

    // Stage 2: ordering. Re-add the blue square INSERTED BEFORE A: it draws
    // first, so the depth entries land over it and it stays hidden.
    let c2 = ctx
      .add_draw(target, entry(p_color_flat, 12, params(&[("uColor", vec3(0.0, 0.0, 1.0))])), Some(a))
      .expect("insert C before A");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after insert-before");
    expect_color(&px, 64, 64, green, "an entry inserted first draws first and is covered");

    // setDrawOrder moves it last: same entries, new order, blue on top.
    ctx.set_draw_order(target, &[a, b, c2]).expect("reorder C last");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after reorder");
    expect_color(&px, 64, 64, blue, "setDrawOrder makes list order the draw order");
    ctx.set_draw_order(target, &[c2, a, b]).expect("reorder C first");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after reorder back");
    expect_color(&px, 64, 64, green, "reordering back hides the no-depth entry again");

    // Ordering guard rails: the order must be a full permutation.
    let err = ctx.set_draw_order(target, &[a, b]).expect_err("short order must error");
    assert!(err.contains("has 3"), "short order names the count: {err}");
    println!("ok: short order errors ({err})");
    let err = ctx.set_draw_order(target, &[a, b, b]).expect_err("duplicate order must error");
    assert!(err.contains("more than once"), "duplicate order says so: {err}");
    println!("ok: duplicate order errors ({err})");
    let err = ctx.set_draw_order(target, &[a, b, 999]).expect_err("unknown id must error");
    assert!(err.contains("missing"), "unknown id leaves a live entry missing: {err}");
    println!("ok: unknown id in order errors ({err})");
    let err = ctx
      .add_draw(target, entry(p_color_flat, 12, Vec::new()), Some(999))
      .expect_err("before with unknown id must error");
    assert!(err.contains("before"), "bad before names the option: {err}");
    println!("ok: unknown before target errors ({err})");

    // Stage 3: shared target state. A params value written once at the
    // target applies to every entry whose program declares it; an entry's
    // own value wins. D is a flat color entry with NO uColor of its own, on
    // a FRESHLY linked program (a program shared with A would leak A's
    // last-applied uniforms into D - GL uniform state lives on the program
    // object, which is exactly why entry params re-apply every pass), so it
    // draws the link-time zero default until the shared write lands.
    let prog_color2 = ctx.link_shader_program(vs, fs_color, None).expect("link second color program");
    let p_color_flat2 = ctx
      .create_render_pipeline(
        prog_color2,
        alloy::PipelineDesc {
          buffers: vec![alloy::BufferLayout::vertex(vec![("pos".to_string(), alloy::AttrFormat::Float32x2)])],
          ..alloy::PipelineDesc::default()
        },
        None,
      )
      .expect("second flat pipeline");
    let d = ctx.add_draw(target, entry(p_color_flat2, 12, Vec::new()), None).expect("add draw D");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after D");
    expect_color(&px, 64, 64, background, "an entry with unset uColor draws the zero default");
    ctx.set_target_params(target, &params(&[("uColor", vec3(1.0, 1.0, 0.0))])).expect("set shared uColor");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after shared uColor");
    expect_color(&px, 64, 64, (255, 255, 0, 255), "the shared value reaches the entry without its own");
    expect_color(&px, 32, 64, red, "an entry's own uColor overrides the shared value");
    expect_color(&px, 96, 64, green, "a program without uColor skips it (partial coverage)");
    ctx.remove_draw(target, d).expect("remove draw D");

    // Shared params tolerate ZERO coverage: a name no current entry declares
    // is stored and skips everywhere (write order does not matter - the same
    // state is legal as a create seed), while arity still validates in every
    // program that declares the name. The stored shared uColor from above
    // then applies to a declaring entry added later.
    ctx.set_target_params(target, &params(&[("uNope", scalar(1.0))])).expect("zero-coverage shared name is stored");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after zero-coverage write");
    expect_color(&px, 32, 64, red, "a zero-coverage shared name changes nothing");
    let err = ctx
      .set_target_params(target, &params(&[("uColor", scalar(1.0))]))
      .expect_err("wrong arity where declared must still error");
    assert!(err.contains("component"), "arity error says so: {err}");
    println!("ok: zero-coverage shared param stored, arity still validated ({err})");
    let d2 = ctx.add_draw(target, entry(p_color_flat2, 12, Vec::new()), None).expect("re-add declaring entry");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after late declaring entry");
    expect_color(&px, 64, 64, (255, 255, 0, 255), "stored shared params apply to entries added later");
    ctx.remove_draw(target, d2).expect("remove draw D2");

    // On a single-program target the same verb routes to the one pass's
    // params (target-level params ARE entry 0's), with strict validation.
    let (_, _, px) = ctx.read_texture_by_id(fixed).expect("fixed target readback");
    expect_color(&px, 32, 64, red, "the fixed target draws its create-time uColor");
    ctx
      .set_target_params(fixed, &params(&[("uColor", vec3(1.0, 1.0, 1.0))]))
      .expect("set_target_params routes to the fixed target's pass params");
    let (_, _, px) = ctx.read_texture_by_id(fixed).expect("fixed target readback after write");
    expect_color(&px, 32, 64, (255, 255, 255, 255), "the routed write re-renders the fixed target");
    let err = ctx
      .set_target_params(fixed, &params(&[("uNope", scalar(1.0))]))
      .expect_err("an unknown name on a fixed target must error");
    assert!(err.contains("no active uniform"), "strict validation says so: {err}");
    println!("ok: fixed-target routing validates strictly ({err})");

    // Shared state is accepted on an empty target (the create-seed case) and
    // applies to entries added later - and never errors an add whose program
    // lacks the name.
    ctx
      .set_target_params(flat_target, &params(&[("uColor", vec3(0.0, 1.0, 1.0))]))
      .expect("seed shared params on an empty target");
    ctx.add_draw(flat_target, entry(p_color_flat, 0, Vec::new()), None).expect("add entry after seed");
    let (_, _, px) = ctx.read_texture_by_id(flat_target).expect("readback after seeded add");
    expect_color(&px, 32, 64, (0, 255, 255, 255), "a seeded shared param applies to entries added later");

    // Shared sampler bindings: one source every entry reads, same precedence
    // and coverage rules as shared params. Seeded before any entry exists,
    // consumed by e1 (no bindings of its own), overridden by e2's own uTex.
    let fs_tex =
      ctx.compile_shader_stage(alloy::ShaderStage::Fragment, FRAGMENT_TEX_SRC, true).expect("compile tex stage");
    let prog_tex = ctx.link_shader_program(vs, fs_tex, None).expect("link tex program");
    let p_tex_flat = ctx
      .create_render_pipeline(
        prog_tex,
        alloy::PipelineDesc {
          buffers: vec![alloy::BufferLayout::vertex(vec![("pos".to_string(), alloy::AttrFormat::Float32x2)])],
          ..alloy::PipelineDesc::default()
        },
        None,
      )
      .expect("tex pipeline");
    let pixel = |rgba: [u8; 4]| {
      ctx
        .create_texture_from_pixels(1, 1, &rgba, alloy::SamplerState::default(), alloy::TextureFormat::Rgba8, None)
        .expect("create 1x1 source")
    };
    let magenta_tex = pixel([255, 0, 255, 255]);
    let orange_tex = pixel([255, 128, 0, 255]);
    let white_tex = pixel([255, 255, 255, 255]);

    let t2 = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create shared-binding target");
    ctx
      .set_target_textures(t2, &[TextureBinding::new("uTex", magenta_tex)])
      .expect("seed shared binding on an empty target");
    ctx.add_draw(t2, entry(p_tex_flat, 0, Vec::new()), None).expect("add e1 without bindings");
    let e2 = alloy::DrawSpec {
      pipeline: p_tex_flat,
      buffers: [buffer, 0, 0, 0, 0, 0, 0, 0],
      draw: alloy::DrawRange { first_vertex: 6, vertex_count: 6, instance_count: 1 },
      textures: vec![TextureBinding::new("uTex", orange_tex)],
      ..alloy::DrawSpec::default()
    };
    ctx.add_draw(t2, e2, None).expect("add e2 with its own binding");
    let (_, _, px) = ctx.read_texture_by_id(t2).expect("readback after shared binding");
    expect_color(&px, 32, 64, (255, 0, 255, 255), "e1 samples the shared source");
    expect_color(&px, 96, 64, (255, 128, 0, 255), "e2's own binding overrides the shared one");

    // Rebinding the shared name switches every consumer that does not
    // override it; a pixel update to the shared source is a live dependency
    // and re-renders the target.
    ctx.set_target_textures(t2, &[TextureBinding::new("uTex", white_tex)]).expect("rebind shared source");
    let (_, _, px) = ctx.read_texture_by_id(t2).expect("readback after rebind");
    expect_color(&px, 32, 64, (255, 255, 255, 255), "rebinding the shared name switches e1");
    expect_color(&px, 96, 64, (255, 128, 0, 255), "e2 keeps its own binding across the rebind");
    ctx.update_texture(white_tex, &[0, 0, 255, 255], 0).expect("update shared source pixels");
    let (_, _, px) = ctx.read_texture_by_id(t2).expect("readback after source update");
    expect_color(&px, 32, 64, blue, "a shared source is a live dependency");

    // Shared-binding guard rails: self-bind stays an error, a name that is
    // declared but not a sampler2D stays an error, and zero coverage is
    // stored-and-skipped exactly like shared params.
    let err = ctx.set_target_textures(t2, &[TextureBinding::new("uTex", t2)]).expect_err("shared self-bind must error");
    assert!(err.contains("feedback"), "self-bind error says so: {err}");
    println!("ok: shared self-bind errors ({err})");
    ctx
      .set_target_textures(target, &[TextureBinding::new("uTex", magenta_tex)])
      .expect("zero-coverage shared binding is stored");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after zero-coverage binding");
    expect_color(&px, 32, 64, red, "a zero-coverage shared binding changes nothing");
    println!("ok: zero-coverage shared binding stored");
    let err = ctx
      .set_target_textures(target, &[TextureBinding::new("uColor", magenta_tex)])
      .expect_err("shared binding to a non-sampler uniform must error");
    assert!(err.contains("not a sampler"), "kind mismatch error says so: {err}");
    println!("ok: non-sampler shared binding errors ({err})");

    println!("draw list semantics verified");
  });
}

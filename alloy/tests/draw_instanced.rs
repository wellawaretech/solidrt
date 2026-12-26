//! Per-instance attributes, asserted on the real GL path. One quad drawn as
//! 4 instances whose offset and color arrive as instance-step attributes
//! from an instance buffer (no gl_InstanceID arithmetic), combined with an
//! index buffer; the derived instance count (one instance per record), its
//! bounds guard, the pipeline/entry pairing contracts (a buffer per declared
//! layout, in order), instance-buffer writes re-rendering the target, the
//! single-draw create, the attributeless + instanced combination, and the
//! introspection fields.
//!
//! Run: cargo test -p alloy --test draw_instanced

mod common;

use alloy::renderer::ISize;

const W: u32 = 128;
const H: u32 = 128;

// The shared quad from the indexed probe: 4 corner vertices, two triangles
// wound counter-clockwise as displayed.
fn quad_vertices() -> Vec<u8> {
  let mut bytes = Vec::new();
  for [x, y] in [[-0.5f32, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]] {
    bytes.extend_from_slice(&x.to_ne_bytes());
    bytes.extend_from_slice(&y.to_ne_bytes());
  }
  bytes
}

fn quad_indices() -> Vec<u8> {
  [0u16, 2, 1, 0, 3, 2].iter().flat_map(|i| i.to_ne_bytes()).collect()
}

// One record per instance: iOffset (vec2) + iColor (vec3), 20 bytes. Four
// instances at the quarter points, each its own color.
const INSTANCES: [[f32; 5]; 4] =
  [[-0.5, -0.5, 1.0, 0.0, 0.0], [0.5, -0.5, 0.0, 1.0, 0.0], [0.5, 0.5, 0.0, 0.0, 1.0], [-0.5, 0.5, 1.0, 1.0, 0.0]];

fn instance_records() -> Vec<u8> {
  INSTANCES.iter().flatten().flat_map(|v| v.to_ne_bytes()).collect()
}

// Where each instance's center lands: clip (+-0.5, +-0.5) in a 128x128
// target, clip y = -1 being the displayed top row.
const CENTERS: [(u32, u32); 4] = [(32, 32), (96, 32), (96, 96), (32, 96)];
const COLORS: [(u8, u8, u8, u8); 4] = [(255, 0, 0, 255), (0, 255, 0, 255), (0, 0, 255, 255), (255, 255, 0, 255)];

const VERTEX_SRC: &str = r"
in vec2 pos;
in vec2 iOffset;
in vec3 iColor;
out vec3 vColor;
void main() {
  vColor = iColor;
  gl_Position = vec4(pos * 0.4 + iOffset, 0.0, 1.0);
}
";

// The attributeless variant: geometry from gl_VertexID, state still from the
// per-instance records - a divisor-1 fetch with no divisor-0 attributes.
const VERTEX_ID_SRC: &str = r"
in vec2 iOffset;
in vec3 iColor;
out vec3 vColor;
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2)) - 0.5;
  vColor = iColor;
  gl_Position = vec4(p * 0.4 + iOffset, 0.0, 1.0);
}
";

const FRAGMENT_SRC: &str = r"
in vec3 vColor;
void main() {
  fragColor = vec4(vColor, 1.0);
}
";

// A vertex stage with no instance inputs, for the plain (non-instanced)
// pipeline: the coverage check rejects a pipeline whose program reads
// attributes its layouts do not declare, so the plain pipeline needs a
// program that only reads `pos`.
const VERTEX_PLAIN_SRC: &str = r"
in vec2 pos;
out vec3 vColor;
void main() {
  vColor = vec3(1.0);
  gl_Position = vec4(pos * 0.4, 0.0, 1.0);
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

// The entry's buffer slots in layout order, the rest unbound.
fn slots(ids: &[u64]) -> [u64; alloy::MAX_BUFFERS] {
  let mut out = [0; alloy::MAX_BUFFERS];
  out[..ids.len()].copy_from_slice(ids);
  out
}

fn pos_layout() -> alloy::BufferLayout {
  alloy::BufferLayout::packed(alloy::StepMode::Vertex, vec![("pos".to_string(), alloy::AttrFormat::Float32x2)])
}

fn instance_layout(attributes: &[(&str, alloy::AttrFormat)]) -> alloy::BufferLayout {
  alloy::BufferLayout::packed(
    alloy::StepMode::Instance,
    attributes.iter().map(|(name, format)| (name.to_string(), *format)).collect(),
  )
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

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "draw instanced probe",
    ISize::new(400, 300),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let background = (0, 0, 0, 255);
    let vertices = ctx.create_gpu_buffer(&quad_vertices(), None).expect("create vertex buffer");
    let indices = ctx.create_gpu_buffer(&quad_indices(), None).expect("create index buffer");
    let instances = ctx.create_gpu_buffer(&instance_records(), None).expect("create instance buffer");

    let vs = ctx.compile_shader_stage(alloy::ShaderStage::Vertex, VERTEX_SRC, true).expect("compile vertex stage");
    let fs =
      ctx.compile_shader_stage(alloy::ShaderStage::Fragment, FRAGMENT_SRC, true).expect("compile fragment stage");
    let prog = ctx.link_shader_program(vs, fs, None).expect("link program");

    let records = [("iOffset", alloy::AttrFormat::Float32x2), ("iColor", alloy::AttrFormat::Float32x3)];
    let instanced = ctx
      .create_render_pipeline(
        prog,
        alloy::PipelineDesc {
          buffers: vec![pos_layout(), instance_layout(&records)],
          ..alloy::PipelineDesc::default()
        },
        None,
      )
      .expect("instanced pipeline");
    let vs_plain =
      ctx.compile_shader_stage(alloy::ShaderStage::Vertex, VERTEX_PLAIN_SRC, true).expect("compile plain stage");
    let prog_plain = ctx.link_shader_program(vs_plain, fs, None).expect("link plain program");
    let plain = ctx
      .create_render_pipeline(
        prog_plain,
        alloy::PipelineDesc { buffers: vec![pos_layout()], ..alloy::PipelineDesc::default() },
        None,
      )
      .expect("plain pipeline");

    // A name in two layouts contradicts itself and fails at creation.
    let err = ctx
      .create_render_pipeline(
        prog,
        alloy::PipelineDesc {
          buffers: vec![pos_layout(), instance_layout(&[("pos", alloy::AttrFormat::Float32x2)])],
          ..alloy::PipelineDesc::default()
        },
        None,
      )
      .expect_err("a name in two layouts must error");
    assert!(err.contains("declared twice"), "collision error names the attribute: {err}");
    println!("ok: attribute name collision errors ({err})");

    let entry = |pipeline: u64, instance_buffer: u64| alloy::DrawSpec {
      pipeline,
      buffers: slots(&[vertices, instance_buffer]),
      index: Some((indices, alloy::IndexFormat::U16)),
      ..alloy::DrawSpec::default()
    };

    // 4 instances from 4 records, indexed and instanced in one draw; the
    // instance count is derived (one instance per record), never spelled.
    let target = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create draw target");
    let a = ctx.add_draw(target, entry(instanced, instances), None).expect("add instanced draw");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback instanced quads");
    expect_color(&px, 64, 64, background, "between the instances is the clear color");
    for (i, (&(x, y), &color)) in CENTERS.iter().zip(COLORS.iter()).enumerate() {
      expect_color(&px, x, y, color, &format!("instance {i} draws its own record"));
    }

    // The instance count is a plain range field: shrink to the first two
    // records, then overrun the buffer.
    ctx
      .set_draw_range(target, a, alloy::DrawUpdate { instance_count: Some(2), ..alloy::DrawUpdate::default() })
      .expect("shrink the population");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after shrink");
    expect_color(&px, CENTERS[1].0, CENTERS[1].1, COLORS[1], "instance 1 survives the shrink");
    expect_color(&px, CENTERS[2].0, CENTERS[2].1, background, "instance 2 is gone after the shrink");
    let err = ctx
      .set_draw_range(target, a, alloy::DrawUpdate { instance_count: Some(5), ..alloy::DrawUpdate::default() })
      .expect_err("an instance count past the buffer must error");
    assert!(err.contains("instance buffer holds"), "bounds error speaks instances: {err}");
    println!("ok: instance count past the buffer errors ({err})");
    ctx
      .set_draw_range(target, a, alloy::DrawUpdate { instance_count: Some(4), ..alloy::DrawUpdate::default() })
      .expect("restore the population");

    // The pairing contracts, both ways, plus the unknown id.
    let err = ctx.add_draw(target, entry(instanced, 0), None).expect_err("missing instance buffer must error");
    assert!(err.contains("binds no buffer there"), "missing-buffer error says so: {err}");
    println!("ok: instanced pipeline without instance buffer errors ({err})");
    let err = ctx.add_draw(target, entry(plain, instances), None).expect_err("unread instance buffer must error");
    assert!(err.contains("declares no layout there"), "unread-buffer error says so: {err}");
    println!("ok: instance buffer on a plain pipeline errors ({err})");
    let err = ctx.add_draw(target, entry(instanced, 999), None).expect_err("unknown instance buffer must error");
    assert!(err.contains("buffer 999 not found"), "unknown-buffer error names it: {err}");
    println!("ok: unknown instance buffer errors ({err})");

    // Writing the instance buffer re-renders the target: recolor record 0
    // red -> cyan in place.
    let cyan: Vec<u8> = [0.0f32, 1.0, 1.0].iter().flat_map(|v| v.to_ne_bytes()).collect();
    ctx.write_gpu_buffer(instances, &cyan, 8).expect("recolor record 0");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback after instance write");
    expect_color(&px, CENTERS[0].0, CENTERS[0].1, (0, 255, 255, 255), "an instance-buffer write re-renders");
    let red: Vec<u8> = [1.0f32, 0.0, 0.0].iter().flat_map(|v| v.to_ne_bytes()).collect();
    ctx.write_gpu_buffer(instances, &red, 8).expect("restore record 0");

    // The single-draw create takes the same binding and derives the same
    // count.
    let fixed = ctx.create_shader_target(instanced, target_spec(), entry(0, instances)).expect("create fixed target");
    let (_, _, px) = ctx.read_texture_by_id(fixed).expect("readback fixed target");
    expect_color(&px, CENTERS[3].0, CENTERS[3].1, COLORS[3], "single-draw instanced target draws");

    // Attributeless + instanced: no vertex buffer at all, geometry from
    // gl_VertexID, state from the records (the count is explicit - nothing
    // derives a vertex count when nothing is fetched per vertex).
    let vs2 = ctx.compile_shader_stage(alloy::ShaderStage::Vertex, VERTEX_ID_SRC, true).expect("compile id stage");
    let prog2 = ctx.link_shader_program(vs2, fs, None).expect("link id program");
    let id_pipeline = ctx
      .create_render_pipeline(
        prog2,
        alloy::PipelineDesc { buffers: vec![instance_layout(&records)], ..alloy::PipelineDesc::default() },
        None,
      )
      .expect("attributeless instanced pipeline");
    ctx
      .add_draw(
        target,
        alloy::DrawSpec {
          pipeline: id_pipeline,
          buffers: slots(&[instances]),
          draw: alloy::DrawRange { first_vertex: 0, vertex_count: 3, instance_count: -1 },
          ..alloy::DrawSpec::default()
        },
        None,
      )
      .expect("add attributeless instanced draw");
    let (_, _, px) = ctx.read_texture_by_id(target).expect("readback attributeless instanced");
    for (i, (&(x, y), &color)) in CENTERS.iter().zip(COLORS.iter()).enumerate() {
      expect_color(&px, x, y, color, &format!("attributeless instance {i} draws over its quad"));
    }

    // Introspection: the pipeline reports its layouts, the entry its
    // buffers.
    let res = ctx.gpu_resources();
    let rp = res.render_pipelines.iter().find(|p| p.id == instanced).expect("instanced pipeline listed");
    assert_eq!(rp.buffers.len(), 2, "pipeline reports both layouts");
    assert_eq!(rp.buffers[1].step, "instance", "the second layout steps per instance");
    assert_eq!(
      rp.buffers[1].attributes,
      vec![("iOffset".to_string(), "float32x2".to_string(), 0), ("iColor".to_string(), "float32x3".to_string(), 8)],
      "pipeline reports its instance layout"
    );
    let info = res.pipelines.iter().find(|p| p.texture_id == target).expect("draw target listed");
    let draw = info.draws.iter().find(|d| d.id == a).expect("instanced entry listed");
    assert_eq!(draw.buffer_ids, vec![vertices, instances], "entry reports its buffers in layout order");
    assert_eq!(draw.instance_count, 4, "entry reports the derived instance count");
    let flat = res.pipelines.iter().find(|p| p.texture_id == fixed).expect("fixed target listed");
    assert_eq!(flat.buffer_ids, vec![vertices, instances], "fixed target reports its buffers");
    assert_eq!(flat.instance_count, Some(4), "fixed target derived the instance count");
    println!("ok: introspection reports layouts, buffers, and derived count");

    // Two instance buffer slots: offsets in slot 0, colors in slot 1, each
    // its own stride and writer. The derived count is the tightest slot.
    let offsets: Vec<u8> = INSTANCES.iter().flat_map(|r| &r[..2]).flat_map(|v| v.to_ne_bytes()).collect();
    let colors: Vec<u8> = INSTANCES.iter().flat_map(|r| &r[2..]).flat_map(|v| v.to_ne_bytes()).collect();
    let offset_buffer = ctx.create_gpu_buffer(&offsets, None).expect("create offset buffer");
    let color_buffer = ctx.create_gpu_buffer(&colors[..3 * 12], None).expect("create color buffer");
    let split = ctx
      .create_render_pipeline(
        prog,
        alloy::PipelineDesc {
          buffers: vec![
            pos_layout(),
            instance_layout(&[("iOffset", alloy::AttrFormat::Float32x2)]),
            instance_layout(&[("iColor", alloy::AttrFormat::Float32x3)]),
          ],
          ..alloy::PipelineDesc::default()
        },
        None,
      )
      .expect("split pipeline");
    let split_target = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create split target");
    let split_entry = |slot0: u64, slot1: u64| alloy::DrawSpec {
      pipeline: split,
      buffers: slots(&[vertices, slot0, slot1]),
      index: Some((indices, alloy::IndexFormat::U16)),
      ..alloy::DrawSpec::default()
    };
    let b = ctx.add_draw(split_target, split_entry(offset_buffer, color_buffer), None).expect("add split draw");
    let (_, _, px) = ctx.read_texture_by_id(split_target).expect("readback split slots");
    for (i, (&(x, y), &color)) in CENTERS.iter().zip(COLORS.iter()).enumerate().take(3) {
      expect_color(&px, x, y, color, &format!("split-slot instance {i} draws"));
    }
    expect_color(&px, CENTERS[3].0, CENTERS[3].1, background, "count derives from the tightest slot (3 colors)");
    let res = ctx.gpu_resources();
    let split_info = res.pipelines.iter().find(|p| p.texture_id == split_target).expect("split target listed");
    let split_draw = split_info.draws.iter().find(|d| d.id == b).expect("split entry listed");
    assert_eq!(split_draw.buffer_ids, vec![vertices, offset_buffer, color_buffer], "entry reports both slots");
    assert_eq!(split_draw.instance_count, 3, "derived count is the tightest slot");

    // Writing either slot's buffer re-renders; a full-slot swap through
    // setDrawBuffers rebinds both.
    let cyan: Vec<u8> = [0.0f32, 1.0, 1.0].iter().flat_map(|v| v.to_ne_bytes()).collect();
    ctx.write_gpu_buffer(color_buffer, &cyan, 0).expect("recolor split record 0");
    let (_, _, px) = ctx.read_texture_by_id(split_target).expect("readback after slot-1 write");
    expect_color(&px, CENTERS[0].0, CENTERS[0].1, (0, 255, 255, 255), "a slot-1 buffer write re-renders");
    let color_buffer2 = ctx.create_gpu_buffer(&colors, None).expect("create full color buffer");
    ctx
      .set_draw_range(
        split_target,
        b,
        alloy::DrawUpdate {
          buffers: alloy::BufferUpdate {
            buffers: Some(slots(&[vertices, offset_buffer, color_buffer2])),
            ..alloy::BufferUpdate::default()
          },
          ..alloy::DrawUpdate::default()
        },
      )
      .expect("swap slot-1 buffer");
    ctx
      .set_draw_range(split_target, b, alloy::DrawUpdate { instance_count: Some(4), ..alloy::DrawUpdate::default() })
      .expect("grow to the swapped slot's records");
    let (_, _, px) = ctx.read_texture_by_id(split_target).expect("readback after slot swap");
    expect_color(&px, CENTERS[3].0, CENTERS[3].1, COLORS[3], "the swapped slot-1 buffer feeds instance 3");

    // Slot contract: a declared layout without a buffer errors.
    let err =
      ctx.add_draw(split_target, split_entry(offset_buffer, 0), None).expect_err("a missing slot buffer must error");
    assert!(err.contains("layout 2"), "missing-slot error names the layout: {err}");
    println!("ok: missing slot-2 buffer errors ({err})");

    println!("per-instance attribute semantics verified");
  });
}

//! Stand-in entries (`DrawSpec::stand_in`), asserted on the real GL path. A
//! host draws three overlapping instanced quads; a stand-in with its own
//! pipeline and vertices draws in place of the middle record, at that
//! record's place in the host's order (slot order, then a key order), on
//! the host's record (its offset), while the host skips its own quad for
//! it. A record past the host's count draws no stand-in, removing the
//! stand-in gives the record back with the host's pixels as before it
//! came, a host buffer swap carries the stand-in along, removing the host
//! removes it, and every validation error names its problem.
//!
//! Run: cargo test -p alloy --test stand_in

mod common;

use alloy::renderer::ISize;
use alloy::spatial::Lattice;

const W: u32 = 128;
const H: u32 = 128;

// The unit quad, wound counter-clockwise as displayed, as two triangles.
fn quad_vertices() -> Vec<u8> {
  let corners = [[-0.5f32, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]];
  corners.iter().flatten().flat_map(|v| v.to_ne_bytes()).collect()
}

// Floats per host record: iOffset (vec2), iColor (vec3), the order key.
const RECORD_FLOATS: usize = 6;
// The key's float offset within a record.
const KEY_FLOAT: usize = 5;

// Three records side by side across the middle, overlapping: red at
// x -0.2, green at 0, blue at 0.2 (clip space), keyed 0, 1, 2.
const RECORDS: [[f32; RECORD_FLOATS]; 3] =
  [[-0.2, 0.0, 1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0, 0.0, 1.0], [0.2, 0.0, 0.0, 0.0, 1.0, 2.0]];
// The same records keyed the other way round: drawn blue, green, red.
const REVERSED_KEYS: [f32; 3] = [2.0, 1.0, 0.0];

fn records_bytes(records: &[[f32; RECORD_FLOATS]]) -> Vec<u8> {
  records.iter().flatten().flat_map(|v| v.to_ne_bytes()).collect()
}

// The host quads are 0.6 wide in clip space, the stand-in's 0.3.
const HOST_VERTEX_SRC: &str = r"
in vec2 pos;
in vec2 iOffset;
in vec3 iColor;
out vec3 vColor;
void main() {
  vColor = iColor;
  gl_Position = vec4(pos * 0.6 + iOffset, 0.0, 1.0);
}
";

const STAND_IN_VERTEX_SRC: &str = r"
in vec2 pos;
in vec2 iOffset;
uniform vec3 uColor;
out vec3 vColor;
void main() {
  vColor = uColor;
  gl_Position = vec4(pos * 0.3 + iOffset, 0.0, 1.0);
}
";

const FRAGMENT_SRC: &str = r"
in vec3 vColor;
void main() {
  fragColor = vec4(vColor, 1.0);
}
";

// The probe pixels on the middle row: left of the middle record, where
// red and the stand-in overlap; right of it, where the stand-in and blue
// overlap; and further left, where only red and the middle record's own
// quad reach (the stand-in is smaller).
const ROW: u32 = 64;
const LEFT_OVERLAP: u32 = 56;
const RIGHT_OVERLAP: u32 = 72;
const HOST_ONLY: u32 = 48;

const BLACK: (u8, u8, u8, u8) = (0, 0, 0, 255);
const RED: (u8, u8, u8, u8) = (255, 0, 0, 255);
const GREEN: (u8, u8, u8, u8) = (0, 255, 0, 255);
const BLUE: (u8, u8, u8, u8) = (0, 0, 255, 255);
const WHITE: (u8, u8, u8, u8) = (255, 255, 255, 255);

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

fn slots(ids: &[u64]) -> [u64; alloy::MAX_BUFFERS] {
  let mut out = [0; alloy::MAX_BUFFERS];
  out[..ids.len()].copy_from_slice(ids);
  out
}

fn pos_layout() -> alloy::BufferLayout {
  alloy::BufferLayout::packed(alloy::StepMode::Vertex, vec![("pos".to_string(), alloy::AttrFormat::Float32x2)])
}

fn record_layout() -> alloy::BufferLayout {
  alloy::BufferLayout::packed(
    alloy::StepMode::Instance,
    vec![
      ("iOffset".to_string(), alloy::AttrFormat::Float32x2),
      ("iColor".to_string(), alloy::AttrFormat::Float32x3),
      ("iKey".to_string(), alloy::AttrFormat::Float32),
    ],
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

// The culled cases: a record of [center x, center y, w, h, r, g, b, key]
// in clip units, drawn by the view's identity matrix, cut into cells of
// CULL_CELL clip units.
const CULLED_KEY_FLOAT: f64 = 7.0;
const CULLED_SIZE_FLOAT: f64 = 2.0;
const CULL_CELL: f64 = 0.5;
// Clip units: a record's size, and a place far outside the view.
const CULLED_SIZE: f32 = 0.4;
const FAR: f32 = 5.0;
// Records a growing list holds: past a draw list's first capacity (256).
const GROWN: usize = 300;
const IDENTITY: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

const CULLED_VERTEX_SRC: &str = r"
in vec2 pos;
in vec2 iCenter;
in vec2 iSize;
in vec3 iColor;
out vec3 vColor;
void main() {
  vColor = iColor;
  gl_Position = vec4(pos * iSize + iCenter, 0.0, 1.0);
}
";

const CULLED_STAND_IN_SRC: &str = r"
in vec2 pos;
in vec2 iCenter;
uniform vec3 uColor;
out vec3 vColor;
void main() {
  vColor = uColor;
  gl_Position = vec4(pos * 0.2 + iCenter, 0.0, 1.0);
}
";

// A host stage that reads gl_InstanceID: a stand-in's runs would restart it.
const INSTANCE_ID_SRC: &str = r"
in vec2 pos;
in vec2 iOffset;
in vec3 iColor;
out vec3 vColor;
void main() {
  vColor = iColor * float(gl_InstanceID + 1);
  gl_Position = vec4(pos * 0.6 + iOffset, 0.0, 1.0);
}
";

fn culled_layout() -> alloy::BufferLayout {
  alloy::BufferLayout::packed(
    alloy::StepMode::Instance,
    vec![
      ("iCenter".to_string(), alloy::AttrFormat::Float32x2),
      ("iSize".to_string(), alloy::AttrFormat::Float32x2),
      ("iColor".to_string(), alloy::AttrFormat::Float32x3),
      ("iKey".to_string(), alloy::AttrFormat::Float32),
    ],
  )
}

fn culled_record(x: f32, y: f32, color: [f32; 3], key: f32) -> Vec<u8> {
  [x, y, CULLED_SIZE, CULLED_SIZE, color[0], color[1], color[2], key].iter().flat_map(|v| v.to_ne_bytes()).collect()
}

// Pixel coordinates of a clip point on the W x H target (clip y -1 the top row).
fn clip_px(x: f32, y: f32) -> (u32, u32) {
  (((x + 1.0) * 0.5 * W as f32) as u32, ((y + 1.0) * 0.5 * H as f32) as u32)
}

// A target's render facts from the inventory: (full renders, damage renders).
fn renders(ctx: &alloy::Context, target: u64) -> (u64, u64) {
  let res = ctx.gpu_resources();
  let info = res.pipelines.iter().find(|p| p.texture_id == target).expect("target listed");
  (info.full_renders, info.damage_renders)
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
    "stand-in probe",
    ISize::new(400, 300),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  app.run(|ctx, _cmd_tx, _event_rx| {
    let read = |target: u64| -> Vec<u8> {
      ctx.flush_draw_lists();
      ctx.read_texture_by_id(target).expect("readback").2
    };
    let vertices = ctx.create_gpu_buffer(&quad_vertices(), None).expect("create host vertices");
    let own_vertices = ctx.create_gpu_buffer(&quad_vertices(), None).expect("create stand-in vertices");
    let records = ctx.create_gpu_buffer(&records_bytes(&RECORDS), None).expect("create the records");

    let fs = ctx.compile_shader_stage(alloy::ShaderStage::Fragment, FRAGMENT_SRC, true).expect("compile fragment");
    let host_vs = ctx.compile_shader_stage(alloy::ShaderStage::Vertex, HOST_VERTEX_SRC, true).expect("compile host");
    let host_program = ctx.link_shader_program(host_vs, fs, None).expect("link host");
    let host_pipeline = ctx
      .create_render_pipeline(
        host_program,
        alloy::PipelineDesc { buffers: vec![pos_layout(), record_layout()], ..alloy::PipelineDesc::default() },
        None,
      )
      .expect("host pipeline");
    let si_vs =
      ctx.compile_shader_stage(alloy::ShaderStage::Vertex, STAND_IN_VERTEX_SRC, true).expect("compile stand-in");
    let si_program = ctx.link_shader_program(si_vs, fs, None).expect("link stand-in");
    let si_pipeline = ctx
      .create_render_pipeline(
        si_program,
        alloy::PipelineDesc { buffers: vec![pos_layout(), record_layout()], ..alloy::PipelineDesc::default() },
        None,
      )
      .expect("stand-in pipeline");
    // A stand-in pipeline that reads the records at another index.
    let swapped_pipeline = ctx
      .create_render_pipeline(
        si_program,
        alloy::PipelineDesc { buffers: vec![record_layout(), pos_layout()], ..alloy::PipelineDesc::default() },
        None,
      )
      .expect("swapped stand-in pipeline");

    let host_entry = |order: Option<alloy::InstanceOrder>| alloy::DrawSpec {
      pipeline: host_pipeline,
      buffers: slots(&[vertices, records]),
      order,
      ..alloy::DrawSpec::default()
    };
    let white = vec![("uColor".to_string(), alloy::ParamValue::Array(vec![1.0, 1.0, 1.0]))];
    let stand_in_entry = |draw: u64, record: u32| alloy::DrawSpec {
      pipeline: si_pipeline,
      buffers: slots(&[own_vertices]),
      params: white.clone(),
      stand_in: Some(alloy::StandIn { draw, record }),
      ..alloy::DrawSpec::default()
    };

    // Slot order: red, stand-in, blue.
    let target = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create the target");
    let host = ctx.add_draw(target, host_entry(None), None).expect("add the host");
    let before = read(target);
    expect_color(&before, HOST_ONLY, ROW, GREEN, "the middle record draws its own quad");
    expect_color(&before, RIGHT_OVERLAP, ROW, BLUE, "blue lands over green");
    let si = ctx.add_draw(target, stand_in_entry(host, 1), None).expect("add the stand-in");
    let px = read(target);
    expect_color(&px, LEFT_OVERLAP, ROW, WHITE, "the stand-in lands over the record before it");
    expect_color(&px, RIGHT_OVERLAP, ROW, BLUE, "the record after it lands over the stand-in");
    expect_color(&px, HOST_ONLY, ROW, RED, "the host skips its own quad for the record");
    expect_color(&px, 8, ROW, BLACK, "nothing else draws");

    // A record past the host's count draws no stand-in: the host keeps
    // records 0 and 1, then 0 alone.
    let count = |n: i32| alloy::DrawUpdate { instance_count: Some(n), ..alloy::DrawUpdate::default() };
    ctx.set_draw_range(target, host, count(2)).expect("two records");
    let px = read(target);
    expect_color(&px, RIGHT_OVERLAP, ROW, WHITE, "the stand-in draws while its record does");
    ctx.set_draw_range(target, host, count(1)).expect("one record");
    let px = read(target);
    expect_color(&px, LEFT_OVERLAP, ROW, RED, "no stand-in past the host's count");
    ctx.set_draw_range(target, host, count(3)).expect("three records again");

    // The stand-in's own writes reach the picture.
    let cyan = vec![("uColor".to_string(), alloy::ParamValue::Array(vec![0.0, 1.0, 1.0]))];
    ctx.set_draw_params(target, si, &cyan).expect("recolor the stand-in");
    let px = read(target);
    expect_color(&px, LEFT_OVERLAP, ROW, (0, 255, 255, 255), "a stand-in params write re-renders");
    ctx.set_draw_params(target, si, &white).expect("white again");

    // The validation errors, each naming its problem.
    let err = ctx.add_draw(target, stand_in_entry(999, 0), None).expect_err("an unknown host");
    assert!(err.contains("draw 999 not found"), "{err}");
    let err = ctx.add_draw(target, stand_in_entry(si, 0), None).expect_err("a stand-in as a host");
    assert!(err.contains("itself a stand-in"), "{err}");
    let err = ctx.add_draw(target, stand_in_entry(host, 1), None).expect_err("a second stand-in on a record");
    assert!(err.contains("already has a stand-in"), "{err}");
    let err = ctx.add_draw(target, stand_in_entry(host, 0), Some(host)).expect_err("a stand-in with before");
    assert!(err.contains("'before'"), "{err}");
    let swapped =
      alloy::DrawSpec { pipeline: swapped_pipeline, buffers: slots(&[0, own_vertices]), ..stand_in_entry(host, 0) };
    let err = ctx.add_draw(target, swapped, None).expect_err("another layout");
    assert!(err.contains("layout 0"), "{err}");
    let bound = alloy::DrawSpec { buffers: slots(&[own_vertices, records]), ..stand_in_entry(host, 0) };
    let err = ctx.add_draw(target, bound, None).expect_err("a bound record buffer");
    assert!(err.contains("leave it unbound"), "{err}");
    // The draw order permutes the entries that draw in their own place.
    ctx.set_draw_order(target, &[host]).expect("the host alone is the full order");
    println!("ok: every validation error names its problem");

    // Removing the stand-in gives the record back: the host's pixels as
    // before it came, byte for byte.
    ctx.remove_draw(target, si).expect("remove the stand-in");
    let after = read(target);
    assert!(after == before, "the host draws the same pixels as before the stand-in");
    println!("ok: a host without stand-ins draws as before");

    // A key order (blue, green, red): the stand-in sits between them the
    // other way round.
    let reversed: Vec<[f32; RECORD_FLOATS]> = RECORDS
      .iter()
      .zip(REVERSED_KEYS)
      .map(|(r, k)| {
        let mut r = *r;
        r[KEY_FLOAT] = k;
        r
      })
      .collect();
    ctx.write_gpu_buffer(records, &records_bytes(&reversed), 0).expect("reverse the keys");
    let order =
      alloy::InstanceOrder::parse(Some(KEY_FLOAT as f64), None, None, false, None, None).expect("the key parses");
    let keyed = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create the keyed target");
    let keyed_host = ctx.add_draw(keyed, host_entry(Some(order)), None).expect("add the keyed host");
    let keyed_si = ctx.add_draw(keyed, stand_in_entry(keyed_host, 1), None).expect("add the keyed stand-in");
    let px = read(keyed);
    expect_color(&px, LEFT_OVERLAP, ROW, RED, "under the key, red lands over the stand-in");
    expect_color(&px, RIGHT_OVERLAP, ROW, WHITE, "under the key, the stand-in lands over blue");
    expect_color(&px, HOST_ONLY, ROW, RED, "the keyed host skips its own quad for the record");

    // A key write that moves the record to the front moves its stand-in.
    let front: Vec<u8> = [-1.0f32].iter().flat_map(|v| v.to_ne_bytes()).collect();
    ctx.write_gpu_buffer(records, &front, (RECORD_FLOATS + KEY_FLOAT) * 4).expect("key record 1 first");
    let px = read(keyed);
    expect_color(&px, LEFT_OVERLAP, ROW, RED, "drawn first, the stand-in is under red");
    expect_color(&px, RIGHT_OVERLAP, ROW, BLUE, "drawn first, the stand-in is under blue");

    // The host's records move to another buffer: the stand-in reads them
    // there (record 1 moved down by a quarter of the target).
    let mut moved = RECORDS;
    moved[1][1] = 0.5;
    let moved_buffer = ctx.create_gpu_buffer(&records_bytes(&moved), None).expect("create the moved records");
    let swap = alloy::DrawUpdate {
      buffers: alloy::BufferUpdate { buffers: Some(slots(&[vertices, moved_buffer])), index: None },
      ..alloy::DrawUpdate::default()
    };
    let host2 = ctx.add_draw(target, host_entry(None), None).expect("a second host");
    ctx.remove_draw(target, host).expect("drop the first host");
    let si2 = ctx.add_draw(target, stand_in_entry(host2, 1), None).expect("a stand-in on the second host");
    ctx.set_draw_range(target, host2, swap).expect("swap the host's records");
    let px = read(target);
    let moved_row = ROW + H / 4;
    expect_color(&px, 64, moved_row, WHITE, "the stand-in follows the host's swapped records");
    expect_color(&px, LEFT_OVERLAP, ROW, RED, "the swapped record left the middle row");

    // Removing the host removes its stand-ins.
    ctx.remove_draw(target, host2).expect("remove the host");
    let err = ctx.set_draw_params(target, si2, &white).expect_err("the stand-in went with its host");
    assert!(err.contains("not found"), "{err}");
    ctx.remove_draw(keyed, keyed_si).expect("remove the keyed stand-in");
    println!("ok: a host takes its stand-ins with it");

    // A culled list with two stand-ins: each draws at its record while the
    // view meets it and not at all once the record leaves the view; a
    // write to a stand-in re-renders its record's box, never the target.
    let culled_vs =
      ctx.compile_shader_stage(alloy::ShaderStage::Vertex, CULLED_VERTEX_SRC, true).expect("compile culled host");
    let culled_program = ctx.link_shader_program(culled_vs, fs, None).expect("link culled host");
    let culled_pipeline = ctx
      .create_render_pipeline(
        culled_program,
        alloy::PipelineDesc { buffers: vec![pos_layout(), culled_layout()], ..alloy::PipelineDesc::default() },
        None,
      )
      .expect("culled host pipeline");
    let culled_si_vs =
      ctx.compile_shader_stage(alloy::ShaderStage::Vertex, CULLED_STAND_IN_SRC, true).expect("compile culled stand-in");
    let culled_si_program = ctx.link_shader_program(culled_si_vs, fs, None).expect("link culled stand-in");
    let culled_si_pipeline = ctx
      .create_render_pipeline(
        culled_si_program,
        alloy::PipelineDesc { buffers: vec![pos_layout(), culled_layout()], ..alloy::PipelineDesc::default() },
        None,
      )
      .expect("culled stand-in pipeline");
    let mut culled_bytes = Vec::new();
    for (x, color, key) in [(-0.5, [1.0, 0.0, 0.0], 0.0), (0.0, [0.0, 1.0, 0.0], 1.0), (0.5, [0.0, 0.0, 1.0], 2.0)] {
      culled_bytes.extend(culled_record(x, 0.0, color, key));
    }
    let culled_records = ctx.create_gpu_buffer(&culled_bytes, None).expect("create the culled records");
    let extent = alloy::RecordExtent::parse(0.0, CULLED_SIZE_FLOAT, None, None).expect("the extent parses");
    let culled_order = alloy::InstanceOrder::parse(Some(CULLED_KEY_FLOAT), None, None, false, None, None)
      .expect("the key parses")
      .with_cells(Lattice { origin: [0.0; 3], cell: [CULL_CELL, CULL_CELL, 0.0] }, Some(extent), Some(true))
      .expect("the cells parse");
    let culled_target = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create the culled target");
    let culled_host = ctx
      .add_draw(
        culled_target,
        alloy::DrawSpec {
          pipeline: culled_pipeline,
          buffers: slots(&[vertices, culled_records]),
          order: Some(culled_order),
          ..alloy::DrawSpec::default()
        },
        None,
      )
      .expect("add the culled host");
    let view = alloy::DrawUpdate { view: Some(alloy::OrderView { clip: IDENTITY }), ..alloy::DrawUpdate::default() };
    ctx.set_draw_range(culled_target, culled_host, view).expect("feed the view");
    let culled_stand_in = |record: u32, color: [f32; 3]| alloy::DrawSpec {
      pipeline: culled_si_pipeline,
      buffers: slots(&[own_vertices]),
      params: vec![("uColor".to_string(), alloy::ParamValue::Array(color.to_vec()))],
      stand_in: Some(alloy::StandIn { draw: culled_host, record }),
      ..alloy::DrawSpec::default()
    };
    let first = ctx.add_draw(culled_target, culled_stand_in(0, [1.0, 1.0, 1.0]), None).expect("a first stand-in");
    ctx.add_draw(culled_target, culled_stand_in(2, [0.0, 1.0, 1.0]), None).expect("a second stand-in on the host");
    let px_a = clip_px(-0.5, 0.0);
    let px_b = clip_px(0.0, 0.0);
    let px_c = clip_px(0.5, 0.0);
    let culled = read(culled_target);
    expect_color(&culled, px_a.0, px_a.1, WHITE, "the first stand-in at its record");
    expect_color(&culled, px_b.0, px_b.1, GREEN, "the host's own record between them");
    expect_color(&culled, px_c.0, px_c.1, (0, 255, 255, 255), "the second stand-in at its record");
    let (full, damage) = renders(&ctx, culled_target);
    ctx
      .set_draw_params(culled_target, first, &[("uColor".to_string(), alloy::ParamValue::Array(vec![1.0, 1.0, 0.0]))])
      .expect("recolor the first stand-in");
    let recolored = read(culled_target);
    expect_color(&recolored, px_a.0, px_a.1, (255, 255, 0, 255), "a stand-in write shows");
    let (full_after, damage_after) = renders(&ctx, culled_target);
    assert_eq!(full_after, full, "a stand-in write renders no full pass");
    assert_eq!(damage_after, damage + 1, "a stand-in write renders its record's box");
    println!("ok: a stand-in write damages its record's box");
    // Record 0 leaves the view: its stand-in draws nothing, and a write to
    // the stand-in then renders nothing.
    ctx.write_gpu_buffer(culled_records, &culled_record(FAR, FAR, [1.0, 0.0, 0.0], 0.0), 0).expect("move record 0 out");
    let left = read(culled_target);
    expect_color(&left, px_a.0, px_a.1, BLACK, "a culled record draws no stand-in");
    let (full, damage) = renders(&ctx, culled_target);
    ctx
      .set_draw_params(culled_target, first, &[("uColor".to_string(), alloy::ParamValue::Array(vec![1.0, 1.0, 1.0]))])
      .expect("recolor the culled stand-in");
    read(culled_target);
    assert_eq!(renders(&ctx, culled_target), (full, damage), "a write to a culled stand-in renders nothing");
    println!("ok: a culled stand-in costs its view nothing");

    // A list that grows past its first buffers, with a stand-in: it draws
    // at its record before and after, and its own buffers swap after the
    // growth and after a host swap (its mirror holds its own ids alone).
    let mut many = Vec::new();
    for i in 0..GROWN {
      let x = if i == 1 { 0.0 } else { FAR };
      many.extend(culled_record(x, 0.0, [0.0, 1.0, 0.0], i as f32));
    }
    let many_records = ctx.create_gpu_buffer(&many, None).expect("create the many records");
    let grow_target = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create the growth target");
    let keyed =
      alloy::InstanceOrder::parse(Some(CULLED_KEY_FLOAT), None, None, false, None, None).expect("the key parses");
    let grow_host = ctx
      .add_draw(
        grow_target,
        alloy::DrawSpec {
          pipeline: culled_pipeline,
          buffers: slots(&[vertices, many_records]),
          order: Some(keyed),
          ..alloy::DrawSpec::default()
        },
        None,
      )
      .expect("add the growing host");
    let grown_si = ctx
      .add_draw(
        grow_target,
        alloy::DrawSpec {
          stand_in: Some(alloy::StandIn { draw: grow_host, record: 1 }),
          ..culled_stand_in(0, [1.0, 1.0, 1.0])
        },
        None,
      )
      .expect("a stand-in on the growing host");
    let grown = read(grow_target);
    expect_color(&grown, px_b.0, px_b.1, WHITE, "the stand-in draws after the list grew");
    let other_vertices = ctx.create_gpu_buffer(&quad_vertices(), None).expect("create other stand-in vertices");
    let own_swap = |id: u64| alloy::DrawUpdate {
      buffers: alloy::BufferUpdate { buffers: Some(slots(&[id])), index: None },
      ..alloy::DrawUpdate::default()
    };
    ctx
      .set_draw_range(grow_target, grown_si, own_swap(other_vertices))
      .expect("swap the stand-in's own buffer after a growth");
    let swapped = read(grow_target);
    expect_color(&swapped, px_b.0, px_b.1, WHITE, "the swapped stand-in draws at its record");
    let more_records = ctx.create_gpu_buffer(&many, None).expect("create the host's next records");
    let host_swap = alloy::DrawUpdate {
      buffers: alloy::BufferUpdate { buffers: Some(slots(&[vertices, more_records])), index: None },
      ..alloy::DrawUpdate::default()
    };
    ctx.set_draw_range(grow_target, grow_host, host_swap).expect("swap the host's records");
    ctx
      .set_draw_range(grow_target, grown_si, own_swap(own_vertices))
      .expect("swap the stand-in's own buffer after a host swap");
    let after_swaps = read(grow_target);
    expect_color(&after_swaps, px_b.0, px_b.1, WHITE, "the stand-in draws after both swaps");
    let err =
      ctx.set_draw_range(grow_target, grown_si, own_swap(0)).expect_err("a stand-in swap must name its own buffer");
    assert!(err.contains("cannot be dropped"), "{err}");
    println!("ok: a stand-in's own buffers swap after a growth and a host swap");

    // Left out: a host whose vertex stage reads gl_InstanceID, and a host
    // drawn through an index stream.
    let id_vs = ctx.compile_shader_stage(alloy::ShaderStage::Vertex, INSTANCE_ID_SRC, true).expect("compile id host");
    let id_program = ctx.link_shader_program(id_vs, fs, None).expect("link id host");
    let id_pipeline = ctx
      .create_render_pipeline(
        id_program,
        alloy::PipelineDesc { buffers: vec![pos_layout(), record_layout()], ..alloy::PipelineDesc::default() },
        None,
      )
      .expect("id host pipeline");
    let id_target = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create the id target");
    let id_host = ctx
      .add_draw(id_target, alloy::DrawSpec { pipeline: id_pipeline, ..host_entry(None) }, None)
      .expect("add the id host");
    let err = ctx.add_draw(id_target, stand_in_entry(id_host, 0), None).expect_err("a gl_InstanceID host");
    assert!(err.contains("gl_InstanceID"), "{err}");
    println!("ok: a host that reads gl_InstanceID takes no stand-in ({err})");
    let indexed =
      alloy::InstanceOrder::parse(Some(KEY_FLOAT as f64), None, None, false, None, Some((RECORD_FLOATS * 4) as f64))
        .expect("the indexed order parses");
    let indexed_target = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create the indexed target");
    let ids = ctx.create_gpu_buffer(&records_bytes(&RECORDS), None).expect("create the id stream");
    let indexed_entry = alloy::DrawSpec { buffers: slots(&[vertices, ids]), ..host_entry(Some(indexed)) };
    match ctx.add_draw(indexed_target, indexed_entry, None) {
      Ok(indexed_host) => {
        let err =
          ctx.add_draw(indexed_target, stand_in_entry(indexed_host, 0), None).expect_err("an index-stream host");
        assert!(err.contains("index stream"), "{err}");
        println!("ok: a host drawn through an index stream takes no stand-in ({err})");
      }
      Err(e) => panic!("the indexed host: {e}"),
    }

    // A target that goes takes its stand-ins out of the context's
    // registry (the content notes' fast-path test).
    let before = ctx.stand_in_count();
    let gone_target = ctx
      .create_draw_target(target_spec(), alloy::DepthStorage::None, alloy::TextureFormat::Rgba8)
      .expect("create the target that goes");
    let gone_host = ctx.add_draw(gone_target, host_entry(None), None).expect("add its host");
    ctx.add_draw(gone_target, stand_in_entry(gone_host, 0), None).expect("add its first stand-in");
    ctx.add_draw(gone_target, stand_in_entry(gone_host, 2), None).expect("add its second stand-in");
    assert_eq!(ctx.stand_in_count(), before + 2, "the target's stand-ins are registered");
    ctx.destroy_texture(gone_target);
    // The reclaim the paint loop runs after a frame (nothing displays it).
    ctx.reclaim_destroyed(&std::collections::HashSet::new());
    assert_eq!(ctx.stand_in_count(), before, "the destroyed target's stand-ins leave the registry");
    println!("ok: a destroyed target's stand-ins leave the registry ({before} left, the other targets')");

    println!("stand-in semantics verified");
  });
}

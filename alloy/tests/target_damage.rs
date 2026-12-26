//! Damage rectangles for flush-rendered draw targets, asserted on the real
//! GL path (okf/done/gpu-target-damage-draw-lists.md). A culled draw list's
//! write renders only the rectangles its records covered before and after;
//! every other pixel keeps what it held. The core assertion is the purity
//! invariant: every scenario runs twice, once as it is and once under the
//! force-full switch (`Context::set_force_full_renders`), and the whole
//! target's readback must be byte-identical after every step. Beside it,
//! each step asserts the facts (`full_renders`, `damage_renders`,
//! `damaged_pixels`) and pixels inside and outside the damage:
//!
//! 1. Overlapping alpha-blended sprites: a move (old place restored, new
//!    place drawn), a hide, a key change that re-sorts a sprite over its
//!    neighbours, a pan out of the view and back.
//! 2. A sprite near the top edge only: a vertically mirrored rectangle
//!    would miss it.
//! 3. Two rebuild points before one render: both changes appear.
//! 4. The fallbacks, each a full render: the first render, a params write
//!    beside a record write, a view change, a bulk write over half the
//!    target (packed into a corner, the same write is damage), damage over
//!    the full ratio, a multisampled target, a resize, a re-rendered source.
//! 5. Depth: damage wipes depth to the far plane, so depth-tested sprites
//!    come out as in a full render.
//! 6. Sub-targets: a list on a tile at an origin whose x and y differ (its
//!    sibling and its parent untouched), and a parent's own list whose
//!    rectangle crosses a tile (the tile's pixels come back).
//! 7. A population that grows and shrinks: a damage render each time.
//! 8. Clear colors with no exact byte, on a target and a translucent tile.
//! 9. A target sampling a damaged one (it renders in full), and a manual
//!    target sampling one across two scoped flushes.
//! 10. A plain entry beside the list with depth, a key change moving a
//!    sprite behind it.
//! 11. Rectangles pending at a resize and at a tile's rectangle move.
//! 12. A mipmapped target and a depth-texture target.
//! 13. A perspective view, and an oversampled list whose records have a
//!    screen reach.
//! 14. A seeded random sequence of writes, one to three rebuild points per
//!    render.
//! 15. A list crossing the slicing floor by a damage-sized growth: its
//!    unmeasured draw renders in full once, then damage resumes.
//!
//! Scenario 7 also swaps the listed entry's geometry buffer (the content
//! is noted) and changes its population alone (the rebuild point notes it).
//!
//! The forced run goes first, so a cleared pixel of the damaged run is
//! compared with the forced run's pixel, not with a rounded clear color.
//!
//! The view is the y-down orthographic matrix of the pixel contract: world
//! y 0 at clip y -1, the target's top row; one world unit per pixel.
//!
//! Run: cargo test -p alloy --test target_damage

mod common;

use alloy::renderer::ISize;
use alloy::spatial::Lattice;
use alloy::{ParamValue, TextureBinding};

const W: u32 = 128;
const H: u32 = 128;

// One instance record: [iCenter (vec2), iSize (vec2), iColor (vec4,
// premultiplied), iKey (f32)].
const RECORD_FLOATS: usize = 9;
const STRIDE: usize = RECORD_FLOATS * 4;
// The float offsets of the record's fields the order and the cells read.
const CENTER_FLOAT: f64 = 0.0;
const SIZE_FLOAT: f64 = 2.0;
const KEY_FLOAT: f64 = 8.0;

// The cull lattice's cell side, in world units.
const CELL: f64 = 32.0;

// Clip z per unit of key on the depth pipeline: a higher key is farther.
const DEPTH_PER_KEY: f32 = 0.01;

// The alpha every sprite of the blended cases is drawn at.
const HALF: f32 = 0.5;

// Clear colors of exact bytes (k / 255): they serve the example's own byte
// expectations, not the mechanism (scenario 8 clears to inexact ones).
const BYTE: f32 = 1.0 / 255.0;
const CLEAR: [f32; 4] = [51.0 * BYTE, 102.0 * BYTE, 153.0 * BYTE, 1.0];
const TILE_CLEAR_A: [f32; 4] = [204.0 * BYTE, 51.0 * BYTE, 0.0, 1.0];
const TILE_CLEAR_B: [f32; 4] = [0.0, 153.0 * BYTE, 102.0 * BYTE, 1.0];
// Clear colors with no exact byte, the tile's translucent (premultiplied).
const INEXACT_CLEAR: [f32; 4] = [0.5, 0.1, 0.3, 1.0];
const INEXACT_TILE_CLEAR: [f32; 4] = [0.25, 0.05, 0.15, 0.5];

// The perspective case: the eye's height over the sprite plane, its focal
// length, and the near and far planes.
const EYE_HEIGHT: f32 = 128.0;
const FOCAL: f32 = 2.5;
const NEAR: f32 = 1.0;
const FAR: f32 = 1000.0;

// The oversampled list's viewport: half the target's pixels.
const OVERSAMPLED: f32 = 64.0;

// The random sequence: its seed, sprites, renders, rebuild points per
// render and writes per point at most.
const RANDOM_SEED: u64 = 41;
const RANDOM_SPRITES: usize = 12;
const RANDOM_RENDERS: usize = 40;
const RANDOM_POINTS: usize = 3;
const RANDOM_WRITES: usize = 3;
const RANDOM_MAX_SIZE: f32 = 30.0;
const RANDOM_KEYS: f32 = 6.0;

// The sprites of the bulk writes: a square grid of `BULK_COLUMNS` columns,
// every sprite moved at once.
const BULK: usize = 100;
const BULK_COLUMNS: usize = 10;
// The spread grid's pitch in world units: its sprites span about 115 x 115
// of the W x H target, so the moved sprites' bounding rectangle covers more
// than half of it and the write renders in full.
const BULK_PITCH: f32 = 12.0;
// The compact grid's pitch: the same sprites packed into a corner, about
// 52 x 52, well under half the target, so the write is a damage render.
const BULK_COMPACT_PITCH: f32 = 5.0;

// The multisampled fallback's sample count.
const MSAA_SAMPLES: u32 = 4;

// The resize fallback's new edge.
const RESIZED: u32 = 120;

// The size of the fragment target the source fallback samples.
const SOURCE_EDGE: u32 = 4;

// The unit quad the sprites are drawn from: two triangles over [0, 1]^2.
fn quad_bytes() -> Vec<u8> {
  [[0.0f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
    .iter()
    .flat_map(|[x, y]| [x.to_ne_bytes(), y.to_ne_bytes()].concat())
    .collect()
}

const VERTEX_SRC: &str = r"
in vec2 pos;
in vec2 iCenter;
in vec2 iSize;
in vec4 iColor;
in float iKey;
uniform mat4 uView;
uniform float uDepthPerKey;
out vec4 vColor;
void main() {
  vColor = iColor;
  vec2 world = iCenter + (pos - 0.5) * iSize;
  gl_Position = uView * vec4(world, -iKey * uDepthPerKey, 1.0);
}
";

const FRAGMENT_SRC: &str = r"
in vec4 vColor;
uniform sampler2D uTex;
void main() {
  fragColor = vColor * texture(uTex, vec2(0.5));
}
";

const SOURCE_SRC: &str = "uniform vec4 uColor;\nvoid main() { fragColor = uColor; }";

// The y-down orthographic view of the `w` x `h` world rectangle at (x, y):
// clip x = 2 (p.x - x) / w - 1, clip y = 2 (p.y - y) / h - 1.
fn view_matrix(x: f32, y: f32, w: f32, h: f32) -> [f32; 16] {
  let mut m = [0.0f32; 16];
  m[0] = 2.0 / w;
  m[5] = 2.0 / h;
  m[10] = -1.0;
  m[12] = -2.0 * x / w - 1.0;
  m[13] = -2.0 * y / h - 1.0;
  m[15] = 1.0;
  m
}

// A sprite centered at (cx, cy), `w` x `h`, of straight color `rgb` at
// alpha `a` (premultiplied here), sorted by `key`.
fn sprite(cx: f32, cy: f32, w: f32, h: f32, rgb: [f32; 3], a: f32, key: f32) -> [f32; RECORD_FLOATS] {
  [cx, cy, w, h, rgb[0] * a, rgb[1] * a, rgb[2] * a, a, key]
}

fn bytes(floats: &[f32]) -> Vec<u8> {
  floats.iter().flat_map(|f| f.to_ne_bytes()).collect()
}

fn spec(width: u32, height: u32, clear: [f32; 4], samples: u32, label: &str) -> alloy::TargetSpec {
  alloy::TargetSpec {
    width,
    height,
    clear_color: clear,
    sampler: alloy::SamplerState::default(),
    manual: false,
    load: false,
    samples,
    label: Some(label.to_string()),
  }
}

// What the example shares: the quad, the two pipelines (blended, depth
// tested) and the white source every sprite multiplies by.
struct Rig {
  quad: u64,
  blended: u64,
  depth: u64,
  white: u64,
}

impl Rig {
  fn new(ctx: &alloy::Context) -> Rig {
    let quad = ctx.create_gpu_buffer(&quad_bytes(), None).expect("create quad buffer");
    let vs = ctx.compile_shader_stage(alloy::ShaderStage::Vertex, VERTEX_SRC, true).expect("compile vertex stage");
    let fs = ctx.compile_shader_stage(alloy::ShaderStage::Fragment, FRAGMENT_SRC, true).expect("compile fragment");
    let program = ctx.link_shader_program(vs, fs, None).expect("link sprite program");
    let layouts = || {
      vec![
        alloy::BufferLayout::packed(alloy::StepMode::Vertex, vec![("pos".to_string(), alloy::AttrFormat::Float32x2)]),
        alloy::BufferLayout::packed(
          alloy::StepMode::Instance,
          vec![
            ("iCenter".to_string(), alloy::AttrFormat::Float32x2),
            ("iSize".to_string(), alloy::AttrFormat::Float32x2),
            ("iColor".to_string(), alloy::AttrFormat::Float32x4),
            ("iKey".to_string(), alloy::AttrFormat::Float32),
          ],
        ),
      ]
    };
    let blended = ctx
      .create_render_pipeline(
        program,
        alloy::PipelineDesc {
          buffers: layouts(),
          blend: Some(alloy::BlendMode::Alpha),
          ..alloy::PipelineDesc::default()
        },
        None,
      )
      .expect("blended pipeline");
    let depth = ctx
      .create_render_pipeline(
        program,
        alloy::PipelineDesc {
          buffers: layouts(),
          depth: Some(alloy::DepthState { write: true }),
          ..alloy::PipelineDesc::default()
        },
        None,
      )
      .expect("depth pipeline");
    let white = ctx
      .create_texture_from_pixels(
        1,
        1,
        &[255, 255, 255, 255],
        alloy::SamplerState::default(),
        alloy::TextureFormat::Rgba8,
        None,
      )
      .expect("white source");
    Rig { quad, blended, depth, white }
  }
}

// One culled, key-ordered draw list of sprites on `target`.
struct List {
  target: u64,
  draw: u64,
  buffer: u64,
}

impl List {
  // The list over `sprites`, viewed through the y-down view of the
  // `view_w` x `view_h` world rectangle at the origin (the target's own
  // pixels, one unit each, unless the caller moves the view).
  fn new(
    ctx: &alloy::Context,
    rig: &Rig,
    target: u64,
    pipeline: u64,
    sprites: &[[f32; RECORD_FLOATS]],
    view_w: f32,
    view_h: f32,
  ) -> List {
    List::with_view(ctx, rig, target, pipeline, sprites, view_matrix(0.0, 0.0, view_w, view_h), false)
  }

  // The list over `sprites` drawn and culled through `view`; with `reach`
  // each record's key is also its screen-size floor in pixels (the cull
  // box carries the reach; the vertex stage draws no floor).
  fn with_view(
    ctx: &alloy::Context,
    rig: &Rig,
    target: u64,
    pipeline: u64,
    sprites: &[[f32; RECORD_FLOATS]],
    view: [f32; 16],
    reach: bool,
  ) -> List {
    let buffer = ctx.create_gpu_buffer(&bytes(&sprites.concat()), None).expect("create sprite buffer");
    let floor = reach.then_some(KEY_FLOAT);
    let extent = alloy::RecordExtent::parse(CENTER_FLOAT, SIZE_FLOAT, None, floor).expect("extent parses");
    let order = alloy::InstanceOrder::parse(Some(KEY_FLOAT), None, None, false, None, None)
      .expect("key parses")
      .with_cells(Lattice { origin: [0.0; 3], cell: [CELL, CELL, 0.0] }, Some(extent), Some(true))
      .expect("cells parse");
    ctx
      .set_target_params(
        target,
        &[
          ("uView".to_string(), ParamValue::Array(view.to_vec())),
          ("uDepthPerKey".to_string(), ParamValue::Scalar(DEPTH_PER_KEY)),
        ],
      )
      .expect("set the view params");
    ctx.set_target_textures(target, &[TextureBinding::new("uTex", rig.white)]).expect("bind the white source");
    let mut buffers = [0u64; alloy::MAX_BUFFERS];
    buffers[0] = rig.quad;
    buffers[1] = buffer;
    let entry = alloy::DrawSpec {
      pipeline,
      buffers,
      draw: alloy::DrawRange { first_vertex: 0, vertex_count: 6, instance_count: sprites.len() as i32 },
      order: Some(order),
      ..alloy::DrawSpec::default()
    };
    let draw = ctx.add_draw(target, entry, None).expect("add the sprite list");
    let list = List { target, draw, buffer };
    list.set_view(ctx, view);
    list
  }

  // The view the list culls by (and its damage projects through).
  fn set_view(&self, ctx: &alloy::Context, clip: [f32; 16]) {
    let update = alloy::DrawUpdate { view: Some(alloy::OrderView { clip }), ..alloy::DrawUpdate::default() };
    ctx.set_draw_range(self.target, self.draw, update).expect("set the list's view");
  }

  fn write(&self, ctx: &alloy::Context, slot: usize, record: [f32; RECORD_FLOATS]) {
    ctx.write_gpu_buffer(self.buffer, &bytes(&record), slot * STRIDE).expect("write a sprite");
  }

  // The population: the first `count` records draw.
  fn set_count(&self, ctx: &alloy::Context, count: i32) {
    let update = alloy::DrawUpdate { instance_count: Some(count), ..alloy::DrawUpdate::default() };
    ctx.set_draw_range(self.target, self.draw, update).expect("set the population");
  }

  // The pixels the list measures screen reach in.
  fn set_viewport(&self, ctx: &alloy::Context, viewport: [f32; 2]) {
    let update = alloy::DrawUpdate { viewport: Some(viewport), ..alloy::DrawUpdate::default() };
    ctx.set_draw_range(self.target, self.draw, update).expect("set the list's viewport");
  }
}

// A plain entry (no list: drawn as written) of `sprites` on `target`,
// whose params and bindings a list on it, or the caller, sets.
fn plain_entry(ctx: &alloy::Context, rig: &Rig, target: u64, pipeline: u64, sprites: &[[f32; RECORD_FLOATS]]) -> u64 {
  let buffer = ctx.create_gpu_buffer(&bytes(&sprites.concat()), None).expect("create plain buffer");
  let mut buffers = [0u64; alloy::MAX_BUFFERS];
  buffers[0] = rig.quad;
  buffers[1] = buffer;
  let entry = alloy::DrawSpec {
    pipeline,
    buffers,
    draw: alloy::DrawRange { first_vertex: 0, vertex_count: 6, instance_count: sprites.len() as i32 },
    ..alloy::DrawSpec::default()
  };
  ctx.add_draw(target, entry, None).expect("add the plain entry")
}

// The view params and the white source of a target without a list.
fn plain_params(ctx: &alloy::Context, target: u64, source: u64) {
  let view = view_matrix(0.0, 0.0, W as f32, H as f32);
  let params = [
    ("uView".to_string(), ParamValue::Array(view.to_vec())),
    ("uDepthPerKey".to_string(), ParamValue::Scalar(DEPTH_PER_KEY)),
  ];
  ctx.set_target_params(target, &params).expect("set the view params");
  ctx.set_target_textures(target, &[TextureBinding::new("uTex", source)]).expect("bind the source");
}

// One target's facts as the inventory reports them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Facts {
  passes: u64,
  full: u64,
  damage: u64,
  pixels: u64,
}

// A new target's facts: nothing rendered yet.
const NEW: Facts = Facts { passes: 0, full: 0, damage: 0, pixels: 0 };

fn facts(ctx: &alloy::Context, id: u64) -> Facts {
  let info = ctx.gpu_resources().pipelines.into_iter().find(|p| p.texture_id == id).expect("target in the inventory");
  Facts { passes: info.passes, full: info.full_renders, damage: info.damage_renders, pixels: info.damaged_pixels }
}

// What a step should have rendered of one owner.
#[derive(Clone, Copy, Debug)]
enum Render {
  Full,
  // Rendered from rectangles covering this many pixels; `None` = any.
  Damage(Option<u64>),
  Untouched,
}

// One run of the scenarios: forced or not, the readbacks it took, and
// (the damaged run) the forced run's readbacks of the same steps.
struct Run<'a> {
  ctx: &'a alloy::Context,
  force: bool,
  shots: Vec<(String, Vec<u8>)>,
  reference: Option<&'a [(String, Vec<u8>)]>,
}

impl Run<'_> {
  // The rebuild point and the readback of `id`, kept for the purity check.
  fn step(&mut self, id: u64, what: &str) -> Vec<u8> {
    self.ctx.flush_draw_lists();
    self.read(id, what)
  }

  // The readback of `id` alone, kept for the purity check.
  fn read(&mut self, id: u64, what: &str) -> Vec<u8> {
    let (_, _, px) = self.ctx.read_texture_by_id(id).expect("readback");
    self.shots.push((what.to_string(), px.clone()));
    px
  }

  // Pixel (x, y) of the latest readback `px` shows `clear` (the owner's
  // clear as its first full render stored it) and, in the damaged run,
  // the forced run's pixel there.
  fn cleared(&self, px: &[u8], width: u32, x: u32, y: u32, clear: [u8; 4], what: &str) {
    assert_eq!(pixel(px, width, x, y), clear, "{what} at ({x},{y})");
    if let Some(reference) = self.reference {
      let (_, forced) = &reference[self.shots.len() - 1];
      assert_eq!(pixel(px, width, x, y), pixel(forced, width, x, y), "{what} at ({x},{y}) against the forced run");
    }
  }

  // Assert what owner `id` rendered since `before` (under the switch a
  // damage render is a full one) and return its facts now.
  fn expect(&self, id: u64, before: Facts, want: Render, what: &str) -> Facts {
    let now = facts(self.ctx, id);
    let want = match (want, self.force) {
      (Render::Damage(_), true) => Render::Full,
      (want, _) => want,
    };
    let (full, damage, pixels) = (now.full - before.full, now.damage - before.damage, now.pixels - before.pixels);
    match want {
      Render::Full => {
        assert!(full == 1 && damage == 0, "{what}: want one full render, got {full} full, {damage} damage")
      }
      Render::Damage(expected) => {
        assert!(full == 0 && damage == 1, "{what}: want one damage render, got {full} full, {damage} damage");
        if let Some(expected) = expected {
          assert_eq!(pixels, expected, "{what}: damaged pixels");
        }
      }
      Render::Untouched => {
        assert!(full == 0 && damage == 0, "{what}: want untouched, got {full} full, {damage} damage")
      }
    }
    if self.force {
      assert_eq!(now.damage, 0, "{what}: the force-full switch renders nothing from rectangles");
    }
    println!(
      "ok: {what}: {want:?} (+{full} full, +{damage} damage, +{pixels} px){}",
      if self.force { " [forced]" } else { "" }
    );
    now
  }
}

fn pixel(px: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
  let i = ((y * width + x) * 4) as usize;
  [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

fn same(a: &[u8], b: &[u8], width: u32, x: u32, y: u32, what: &str) {
  assert_eq!(pixel(a, width, x, y), pixel(b, width, x, y), "{what} at ({x},{y})");
}

fn differs(a: &[u8], b: &[u8], width: u32, x: u32, y: u32, what: &str) {
  assert_ne!(pixel(a, width, x, y), pixel(b, width, x, y), "{what} at ({x},{y})");
}

fn draw_target(ctx: &alloy::Context, clear: [f32; 4], samples: u32, depth: alloy::DepthStorage, label: &str) -> u64 {
  ctx.create_draw_target(spec(W, H, clear, samples, label), depth, alloy::TextureFormat::Rgba8).expect("draw target")
}

const RED: [f32; 3] = [1.0, 0.0, 0.0];
const GREEN: [f32; 3] = [0.0, 1.0, 0.0];
const BLUE: [f32; 3] = [0.0, 0.0, 1.0];
const YELLOW: [f32; 3] = [1.0, 1.0, 0.0];
const WHITE: [f32; 3] = [1.0, 1.0, 1.0];

// The pixels of a sprite's damage rectangle fully inside the target: its
// box grown by the edge pixel on every side.
fn rect_px(w: u32, h: u32) -> u64 {
  let edge = 2 * alloy::DAMAGE_EDGE_PX as u32;
  (w + edge) as u64 * (h + edge) as u64
}

// 1. Overlapping alpha-blended sprites.
fn scenario_sprites(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "sprites");
  let sprites = [
    sprite(40.0, 40.0, 40.0, 40.0, RED, HALF, 1.0),
    sprite(60.0, 50.0, 40.0, 40.0, GREEN, HALF, 2.0),
    sprite(50.0, 70.0, 30.0, 30.0, BLUE, HALF, 3.0),
    sprite(100.0, 100.0, 20.0, 20.0, YELLOW, HALF, 4.0),
    sprite(100.0, 30.0, 16.0, 16.0, WHITE, HALF, 5.0),
  ];
  let list = List::new(ctx, rig, t, rig.blended, &sprites, W as f32, H as f32);
  let first = run.step(t, "sprites: first render");
  let clear = pixel(&first, W, 0, H - 1);
  let mut f = run.expect(t, NEW, Render::Full, "sprites: the first render is full");

  // A move: the old place shows the clear again, the new one the sprite.
  list.write(ctx, 3, sprite(100.0, 70.0, 20.0, 20.0, YELLOW, HALF, 4.0));
  let moved = run.step(t, "sprites: move");
  f = run.expect(t, f, Render::Damage(Some(2 * rect_px(20, 20))), "sprites: a move renders its old and new place");
  run.cleared(&moved, W, 100, 100, clear, "sprites: the old place is restored");
  differs(&moved, &first, W, 100, 70, "sprites: the new place is drawn");
  same(&moved, &first, W, 10, 120, "sprites: outside the damage nothing moved");
  same(&moved, &first, W, 55, 45, "sprites: the overlap outside the damage is kept");

  // A hide: the empty box damages the old place only.
  list.write(ctx, 4, sprite(100.0, 30.0, 0.0, 0.0, WHITE, HALF, 5.0));
  let hidden = run.step(t, "sprites: hide");
  f = run.expect(t, f, Render::Damage(Some(rect_px(16, 16))), "sprites: a hide renders the old place");
  run.cleared(&hidden, W, 100, 30, clear, "sprites: the hidden sprite is gone");
  same(&hidden, &moved, W, 100, 70, "sprites: the moved sprite is kept");

  // A key change: sprite 0 sorts over its neighbours, only inside its box.
  list.write(ctx, 0, sprite(40.0, 40.0, 40.0, 40.0, RED, HALF, 10.0));
  let resorted = run.step(t, "sprites: key change");
  f = run.expect(t, f, Render::Damage(Some(rect_px(40, 40))), "sprites: a key change renders its own box");
  differs(&resorted, &hidden, W, 55, 45, "sprites: red now draws over green in their overlap");
  same(&resorted, &hidden, W, 75, 50, "sprites: green outside red's box is kept");

  // A pan out of the view and back in.
  list.write(ctx, 3, sprite(200.0, 70.0, 20.0, 20.0, YELLOW, HALF, 4.0));
  let out = run.step(t, "sprites: pan out");
  f =
    run.expect(t, f, Render::Damage(Some(rect_px(20, 20))), "sprites: a sprite leaving the view renders where it was");
  run.cleared(&out, W, 100, 70, clear, "sprites: the sprite left the view");
  list.write(ctx, 3, sprite(100.0, 100.0, 20.0, 20.0, YELLOW, HALF, 4.0));
  let back = run.step(t, "sprites: pan back");
  run.expect(t, f, Render::Damage(Some(rect_px(20, 20))), "sprites: a sprite joining the view renders where it lands");
  same(&back, &first, W, 100, 100, "sprites: the sprite is back where it started");
  same(&back, &resorted, W, 30, 30, "sprites: the rest is kept");
}

// 2. A sprite near the top edge only: the damage lands at the top.
fn scenario_top_edge(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "top edge");
  let list = List::new(ctx, rig, t, rig.blended, &[sprite(30.0, 6.0, 10.0, 4.0, RED, 1.0, 1.0)], W as f32, H as f32);
  let first = run.step(t, "top edge: first render");
  let clear = pixel(&first, W, 0, H - 1);
  let f = run.expect(t, NEW, Render::Full, "top edge: the first render is full");
  list.write(ctx, 0, sprite(90.0, 6.0, 10.0, 4.0, RED, 1.0, 1.0));
  let moved = run.step(t, "top edge: move");
  run.expect(t, f, Render::Damage(Some(2 * rect_px(10, 4))), "top edge: the move renders near the top");
  run.cleared(&moved, W, 30, 6, clear, "top edge: the old place at the top is restored");
  assert_eq!(pixel(&moved, W, 90, 6), [255, 0, 0, 255], "top edge: the new place at the top is drawn");
  same(&moved, &first, W, 90, H - 7, "top edge: the mirrored place is untouched");
}

// 3. Two rebuild points before one render: both changes land.
fn scenario_two_points(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "two points");
  let sprites = [sprite(20.0, 20.0, 10.0, 10.0, RED, 1.0, 1.0), sprite(100.0, 100.0, 10.0, 10.0, GREEN, 1.0, 2.0)];
  let list = List::new(ctx, rig, t, rig.blended, &sprites, W as f32, H as f32);
  let first = run.step(t, "two points: first render");
  let clear = pixel(&first, W, 0, H - 1);
  let f = facts(ctx, t);
  list.write(ctx, 0, sprite(20.0, 60.0, 10.0, 10.0, RED, 1.0, 1.0));
  ctx.flush_draw_lists();
  list.write(ctx, 1, sprite(60.0, 100.0, 10.0, 10.0, GREEN, 1.0, 2.0));
  ctx.flush_draw_lists();
  let px = run.step(t, "two points: both moves");
  run.expect(t, f, Render::Damage(Some(4 * rect_px(10, 10))), "two points: one render takes both points' damage");
  run.cleared(&px, W, 20, 20, clear, "two points: the first sprite left");
  assert_eq!(pixel(&px, W, 20, 60), [255, 0, 0, 255], "two points: the first sprite landed");
  run.cleared(&px, W, 100, 100, clear, "two points: the second sprite left");
  assert_eq!(pixel(&px, W, 60, 100), [0, 255, 0, 255], "two points: the second sprite landed");
}

// 4. Every fallback renders in full and is counted so.
fn scenario_fallbacks(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "fallbacks");
  let sprites = [
    sprite(20.0, 20.0, 10.0, 10.0, RED, HALF, 1.0),
    sprite(100.0, 100.0, 10.0, 10.0, GREEN, HALF, 2.0),
    sprite(64.0, 64.0, 100.0, 100.0, BLUE, HALF, 0.0),
  ];
  let list = List::new(ctx, rig, t, rig.blended, &sprites, W as f32, H as f32);
  run.step(t, "fallbacks: first render");
  let mut f = run.expect(t, NEW, Render::Full, "fallbacks: the first render is full");

  // A params write in the same frame as a record write.
  let view = view_matrix(0.0, 0.0, W as f32, H as f32);
  ctx.set_target_params(t, &[("uView".to_string(), ParamValue::Array(view.to_vec()))]).expect("rewrite the view");
  list.write(ctx, 0, sprite(24.0, 20.0, 10.0, 10.0, RED, HALF, 1.0));
  run.step(t, "fallbacks: params beside a record");
  f = run.expect(t, f, Render::Full, "fallbacks: a params write beside a record write is full");

  // A view change (the drawing stays: every sprite is in both views).
  list.set_view(ctx, view_matrix(-8.0, -8.0, W as f32 + 16.0, H as f32 + 16.0));
  run.step(t, "fallbacks: view change");
  f = run.expect(t, f, Render::Full, "fallbacks: a view change is full");
  list.set_view(ctx, view);
  run.step(t, "fallbacks: view back");
  f = run.expect(t, f, Render::Full, "fallbacks: the view back is full");

  // Damage over the full ratio: the big sprite moves.
  list.write(ctx, 2, sprite(66.0, 64.0, 100.0, 100.0, BLUE, HALF, 0.0));
  run.step(t, "fallbacks: big move");
  f = run.expect(t, f, Render::Full, "fallbacks: damage over the full ratio is full");

  // A small move renders from rectangles again.
  list.write(ctx, 1, sprite(100.0, 104.0, 10.0, 10.0, GREEN, HALF, 2.0));
  run.step(t, "fallbacks: small move");
  f = run.expect(t, f, Render::Damage(Some(rect_px(10, 14))), "fallbacks: a small move after them is damage");

  // A resize, then a move at the new size.
  ctx.resize_target(t, RESIZED, RESIZED).expect("resize");
  run.step(t, "fallbacks: resize");
  f = run.expect(t, f, Render::Full, "fallbacks: a resize is full");
  list.write(ctx, 0, sprite(30.0, 20.0, 10.0, 10.0, RED, HALF, 1.0));
  run.step(t, "fallbacks: move after the resize");
  run.expect(t, f, Render::Damage(None), "fallbacks: a move at the new size is damage");

  // A bulk write: every sprite of a big population moves at once. Spread
  // over the target, its damage covers more than half and renders in
  // full; packed into a corner, the same write is a damage render.
  let grid = |pitch: f32, shift: f32| -> Vec<[f32; RECORD_FLOATS]> {
    (0..BULK)
      .map(|i| {
        let (col, row) = ((i % BULK_COLUMNS) as f32, (i / BULK_COLUMNS) as f32);
        sprite(6.0 + col * pitch + shift, 6.0 + row * pitch, 4.0, 4.0, WHITE, 1.0, 1.0)
      })
      .collect()
  };
  for (pitch, label, want, what) in [
    (BULK_PITCH, "bulk", Render::Full, "fallbacks: a bulk write over half the target is full"),
    (BULK_COMPACT_PITCH, "compact bulk", Render::Damage(None), "fallbacks: a compact bulk write is damage"),
  ] {
    let bulk_target = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, label);
    let bulk = List::new(ctx, rig, bulk_target, rig.blended, &grid(pitch, 0.0), W as f32, H as f32);
    run.step(bulk_target, &format!("{label}: first render"));
    let b = facts(ctx, bulk_target);
    ctx.write_gpu_buffer(bulk.buffer, &bytes(&grid(pitch, 1.0).concat()), 0).expect("bulk write");
    run.step(bulk_target, &format!("{label}: every sprite moved"));
    run.expect(bulk_target, b, want, what);
  }

  // A multisampled target.
  let msaa = draw_target(ctx, CLEAR, MSAA_SAMPLES, alloy::DepthStorage::None, "msaa");
  let msaa_list = List::new(ctx, rig, msaa, rig.blended, &sprites[..2], W as f32, H as f32);
  run.step(msaa, "msaa: first render");
  let samples = ctx.gpu_resources().pipelines.iter().find(|p| p.texture_id == msaa).map_or(1, |p| p.samples);
  let m = facts(ctx, msaa);
  msaa_list.write(ctx, 0, sprite(40.0, 20.0, 10.0, 10.0, RED, HALF, 1.0));
  run.step(msaa, "msaa: move");
  if samples > 1 {
    run.expect(msaa, m, Render::Full, "fallbacks: a multisampled target is full");
  } else {
    println!("note: {MSAA_SAMPLES}x multisampling unavailable here; the target is single-sample");
    run.expect(msaa, m, Render::Damage(None), "fallbacks: a single-sample fallback target is damage");
  }

  // A target whose source re-rendered: its sprites sample a fragment
  // target, rewritten in the same frame as a record.
  let white = [("uColor".to_string(), ParamValue::Array(vec![1.0, 1.0, 1.0, 1.0]))];
  let source = ctx
    .create_shader_texture(
      SOURCE_EDGE,
      SOURCE_EDGE,
      SOURCE_SRC,
      true,
      &white,
      &[],
      alloy::SamplerState::default(),
      None,
    )
    .expect("source target");
  let sampled = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "sampled");
  let sampled_list = List::new(ctx, rig, sampled, rig.blended, &sprites[..2], W as f32, H as f32);
  ctx.set_target_textures(sampled, &[TextureBinding::new("uTex", source)]).expect("bind the source");
  run.step(sampled, "sampled: first render");
  let s = facts(ctx, sampled);
  ctx.set_target_params(source, &white).expect("re-render the source");
  sampled_list.write(ctx, 0, sprite(20.0, 40.0, 10.0, 10.0, RED, HALF, 1.0));
  run.step(sampled, "sampled: source re-rendered");
  run.expect(sampled, s, Render::Full, "fallbacks: a target whose source re-rendered is full");
}

// 5. Depth: the wipe takes depth to the far plane.
fn scenario_depth(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::Buffer, "depth");
  // Red sorts first and is nearer; green draws after it, farther, and
  // loses their overlap to the depth test.
  let sprites = [sprite(40.0, 40.0, 40.0, 40.0, RED, 1.0, 1.0), sprite(55.0, 55.0, 40.0, 40.0, GREEN, 1.0, 2.0)];
  let list = List::new(ctx, rig, t, rig.depth, &sprites, W as f32, H as f32);
  run.step(t, "depth: first render");
  let f = facts(ctx, t);
  list.write(ctx, 1, sprite(65.0, 55.0, 40.0, 40.0, GREEN, 1.0, 2.0));
  let px = run.step(t, "depth: move");
  // Old and new rectangle overlap: one bounding rectangle of both, the
  // sprite's 40 plus its 10 of travel wide.
  let edge = 2 * alloy::DAMAGE_EDGE_PX as u64;
  let merged = (40 + 10 + edge) * (40 + edge);
  run.expect(t, f, Render::Damage(Some(merged)), "depth: a move of a depth-tested sprite is damage");
  assert_eq!(pixel(&px, W, 50, 50), [255, 0, 0, 255], "depth: the nearer sprite keeps the overlap");
  assert_eq!(pixel(&px, W, 80, 50), [0, 255, 0, 255], "depth: the farther sprite drew where it moved");
}

// 6. Sub-targets.
fn scenario_tiles(run: &mut Run, rig: &Rig) {
  const TILE: u32 = 64;
  let ctx = run.ctx;
  // A list on a tile whose origin's x and y differ (a swapped translation
  // would miss it), beside a sibling with its own.
  let parent = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "atlas");
  let a = ctx.create_sub_target(parent, 0, 0, spec(TILE, TILE, TILE_CLEAR_A, 1, "tile a")).expect("tile a");
  let (bx, by) = (64, 24);
  let b = ctx.create_sub_target(parent, bx, by, spec(TILE, TILE, TILE_CLEAR_B, 1, "tile b")).expect("tile b");
  let (bx, by) = (bx as u32, by as u32);
  let tile = TILE as f32;
  List::new(ctx, rig, a, rig.blended, &[sprite(32.0, 32.0, 20.0, 20.0, RED, 1.0, 1.0)], tile, tile);
  let b_sprites = [sprite(16.0, 16.0, 10.0, 10.0, GREEN, 1.0, 1.0), sprite(48.0, 48.0, 10.0, 10.0, BLUE, 1.0, 2.0)];
  let b_list = List::new(ctx, rig, b, rig.blended, &b_sprites, tile, tile);
  let first = run.step(parent, "tiles: first render");
  let b_clear = pixel(&first, W, bx + 60, by + 60);
  let (fp, fa, fb) = (facts(ctx, parent), facts(ctx, a), facts(ctx, b));
  ctx.take_content_changes();
  b_list.write(ctx, 0, sprite(40.0, 16.0, 10.0, 10.0, GREEN, 1.0, 1.0));
  // What the frame takes for its window damage: the parent's id, with the
  // tile's two rectangles (the sprite's box and the edge pixel, before and
  // after) moved by the tile's origin; in full under the switch.
  ctx.flush_draw_lists();
  let changes = ctx.take_content_changes();
  assert!(!changes.contains(&b), "tiles: a tile's content is its parent's");
  if run.force {
    assert!(changes.is_full(&parent), "tiles: the switch notes the content in full");
  } else {
    let edge = alloy::DAMAGE_EDGE_PX as i32;
    let side = 10 + 2 * edge as u32;
    let at =
      |cx: i32, cy: i32| alloy::PxRect { x: bx as i32 + cx - 5 - edge, y: by as i32 + cy - 5 - edge, w: side, h: side };
    let mut noted = changes.rects(&parent).expect("tiles: the content is noted inside rectangles").rects().to_vec();
    noted.sort_by_key(|r| r.x);
    assert_eq!(noted, vec![at(16, 16), at(40, 16)], "tiles: the rectangles in the parent's pixels");
  }
  let moved = run.step(parent, "tiles: move on tile b");
  run.expect(b, fb, Render::Damage(Some(2 * rect_px(10, 10))), "tiles: the tile renders from rectangles");
  run.expect(a, fa, Render::Untouched, "tiles: the sibling tile is untouched");
  run.expect(parent, fp, Render::Untouched, "tiles: the parent's own part is untouched");
  assert_eq!(facts(ctx, parent).passes, fp.passes + 1, "tiles: one parent pass");
  run.cleared(&moved, W, bx + 16, by + 16, b_clear, "tiles: the old place in tile b is its clear");
  assert_eq!(pixel(&moved, W, bx + 40, by + 16), [0, 255, 0, 255], "tiles: the new place at tile b's origin");
  same(&moved, &first, W, 32, 32, "tiles: tile a keeps its pixels");
  same(&moved, &first, W, 100, 20, "tiles: the parent's free area keeps its pixels");

  // A parent's own list under a tile: its rectangle crosses the tile,
  // whose pixels there come back.
  let host = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "host");
  let host_list =
    List::new(ctx, rig, host, rig.blended, &[sprite(40.0, 64.0, 20.0, 20.0, RED, 1.0, 1.0)], W as f32, H as f32);
  let (tile_w, tile_h) = (48, 64);
  let over = ctx.create_sub_target(host, 64, 32, spec(tile_w, tile_h, TILE_CLEAR_A, 1, "over")).expect("over tile");
  List::new(
    ctx,
    rig,
    over,
    rig.blended,
    &[sprite(24.0, 32.0, 10.0, 10.0, BLUE, 1.0, 1.0)],
    tile_w as f32,
    tile_h as f32,
  );
  let first = run.step(host, "host: first render");
  let (host_clear, over_clear) = (pixel(&first, W, 0, H - 1), pixel(&first, W, 64 + 2, 32 + 60));
  let (fh, fo) = (facts(ctx, host), facts(ctx, over));
  host_list.write(ctx, 0, sprite(70.0, 64.0, 20.0, 20.0, RED, 1.0, 1.0));
  let moved = run.step(host, "host: move across the tile");
  run.expect(host, fh, Render::Damage(Some(2 * rect_px(20, 20))), "host: the parent renders from rectangles");
  // The new rectangle (59..81 x 53..75) cut to the tile (from x 64).
  let edge = alloy::DAMAGE_EDGE_PX as u64;
  let crossed = (70 + 10 + edge - 64) * (20 + 2 * edge);
  run.expect(over, fo, Render::Damage(Some(crossed)), "host: the crossed tile renders its part");
  run.cleared(&moved, W, 40, 64, host_clear, "host: the old place is the parent's clear");
  assert_eq!(pixel(&moved, W, 62, 64), [255, 0, 0, 255], "host: the sprite outside the tile is drawn");
  run.cleared(&moved, W, 70, 64, over_clear, "host: inside the tile the tile's pixels came back");
  same(&moved, &first, W, 64 + 24, 32 + 32, "host: the tile's own sprite is kept");
}

// 7. A population that grows and shrinks: the list's own command carries
// the range and the damage of the slots added or removed.
fn scenario_population(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "population");
  let sprites: Vec<[f32; RECORD_FLOATS]> =
    (0..6).map(|i| sprite(10.0 + 20.0 * i as f32, 20.0, 10.0, 10.0, RED, 1.0, i as f32)).collect();
  let list = List::new(ctx, rig, t, rig.blended, &sprites, W as f32, H as f32);
  list.set_count(ctx, 4);
  let first = run.step(t, "population: first render");
  let clear = pixel(&first, W, 0, H - 1);
  let mut f = run.expect(t, NEW, Render::Full, "population: the first render is full");
  run.cleared(&first, W, 90, 20, clear, "population: a slot past the population draws nothing");
  list.set_count(ctx, 6);
  let grown = run.step(t, "population: grown");
  f = run.expect(t, f, Render::Damage(Some(2 * rect_px(10, 10))), "population: growing renders the slots it adds");
  assert_eq!(pixel(&grown, W, 90, 20), [255, 0, 0, 255], "population: an added slot draws");
  assert_eq!(pixel(&grown, W, 110, 20), [255, 0, 0, 255], "population: the last added slot draws");
  list.set_count(ctx, 3);
  let shrunk = run.step(t, "population: shrunk");
  f = run.expect(t, f, Render::Damage(Some(3 * rect_px(10, 10))), "population: shrinking renders the slots it removes");
  run.cleared(&shrunk, W, 70, 20, clear, "population: a removed slot is gone");
  same(&shrunk, &grown, W, 50, 20, "population: a kept slot is kept");

  // A geometry-buffer swap on the listed entry, its range unchanged: the
  // target re-renders in full and its content is noted, so a snapshot
  // that baked it bakes again.
  let small = ctx.create_gpu_buffer(&small_quad_bytes(), None).expect("create the small quad");
  ctx.take_content_changes();
  let mut buffers = [0u64; alloy::MAX_BUFFERS];
  buffers[0] = small;
  buffers[1] = list.buffer;
  let swap = alloy::BufferUpdate { buffers: Some(buffers), index: None };
  ctx.set_draw_range(t, list.draw, alloy::DrawUpdate { buffers: swap, ..alloy::DrawUpdate::default() }).expect("swap");
  assert!(ctx.take_content_changes().contains(&t), "population: a geometry swap notes the target's content");
  let swapped = run.step(t, "population: geometry swap");
  f = run.expect(t, f, Render::Full, "population: a geometry swap is full");
  differs(&swapped, &shrunk, W, 6, 20, "population: the sprites draw from the new geometry");

  // A population-only update notes nothing itself: the list's own command
  // at the rebuild point notes the content beside its damage.
  ctx.take_content_changes();
  list.set_count(ctx, 4);
  assert!(!ctx.take_content_changes().contains(&t), "population: the count alone sends and notes nothing");
  ctx.flush_draw_lists();
  assert!(ctx.take_content_changes().contains(&t), "population: the rebuild point notes the target's content");
  run.step(t, "population: grown after the swap");
  run.expect(t, f, Render::Damage(Some(rect_px(10, 10))), "population: the growth after the swap is damage");
}

// The quad's inner half: the sprites drawn at half their size, inside
// their boxes.
fn small_quad_bytes() -> Vec<u8> {
  [[0.25f32, 0.25], [0.75, 0.25], [0.75, 0.75], [0.25, 0.25], [0.75, 0.75], [0.25, 0.75]]
    .iter()
    .flat_map(|[x, y]| [x.to_ne_bytes(), y.to_ne_bytes()].concat())
    .collect()
}

// The work (vertices times instances) from which the submission budget
// plans a draw: gl::slicing's SLICE_MIN_WORK, which alloy does not export.
const SLICE_FLOOR_WORK: usize = 1 << 16;
// Vertices per sprite instance.
const QUAD_VERTICES: usize = 6;
// The budget case's populations: the larger crosses the floor, the
// smaller sits under it, the step between them damage-sized.
const BUDGET_OVER: usize = SLICE_FLOOR_WORK / QUAD_VERTICES + 8;
const BUDGET_UNDER: usize = BUDGET_OVER - 16;
// Its sprites: a grid of this many columns at this pitch, this size.
const BUDGET_COLUMNS: usize = 100;
const BUDGET_PITCH: f32 = 1.1;
const BUDGET_SIZE: f32 = 0.5;

// 15. A list whose drawn count crosses the slicing floor by a growth that
// derives rectangles: its draw was never measured (under the floor
// nothing is), so it renders in full once, which measures it, and damage
// renders resume.
fn scenario_budget(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "budget");
  let grid: Vec<[f32; RECORD_FLOATS]> = (0..BUDGET_OVER)
    .map(|i| {
      let (col, row) = ((i % BUDGET_COLUMNS) as f32, (i / BUDGET_COLUMNS) as f32);
      let (x, y) = (2.0 + col * BUDGET_PITCH, 2.0 + row * BUDGET_PITCH);
      sprite(x, y, BUDGET_SIZE, BUDGET_SIZE, WHITE, HALF, 1.0)
    })
    .collect();
  let list = List::new(ctx, rig, t, rig.blended, &grid, W as f32, H as f32);
  list.set_count(ctx, BUDGET_UNDER as i32);
  run.step(t, "budget: first render");
  let mut f = run.expect(t, NEW, Render::Full, "budget: the first render is full");
  let moved = |i: usize| sprite(grid[i][0] + BUDGET_PITCH * 0.5, grid[i][1], BUDGET_SIZE, BUDGET_SIZE, RED, 1.0, 1.0);
  list.write(ctx, 0, moved(0));
  run.step(t, "budget: a move under the floor");
  f = run.expect(t, f, Render::Damage(None), "budget: under the floor a move is damage");
  list.set_count(ctx, BUDGET_OVER as i32);
  run.step(t, "budget: grown over the floor");
  f = run.expect(t, f, Render::Full, "budget: an unmeasured draw over the floor renders in full once");
  list.write(ctx, 1, moved(1));
  run.step(t, "budget: a move after the measurement");
  run.expect(t, f, Render::Damage(None), "budget: once measured, a move is damage again");
}

// 8. Clear colors with no exact byte: a target's, and a translucent tile's.
fn scenario_inexact(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let parent = draw_target(ctx, INEXACT_CLEAR, 1, alloy::DepthStorage::None, "inexact");
  let parent_list =
    List::new(ctx, rig, parent, rig.blended, &[sprite(20.0, 100.0, 16.0, 16.0, GREEN, HALF, 1.0)], W as f32, H as f32);
  let (tx, ty, tw, th) = (72, 16, 48, 40);
  let tile = ctx.create_sub_target(parent, tx, ty, spec(tw, th, INEXACT_TILE_CLEAR, 1, "inexact tile")).expect("tile");
  let tile_list =
    List::new(ctx, rig, tile, rig.blended, &[sprite(12.0, 12.0, 8.0, 8.0, RED, HALF, 1.0)], tw as f32, th as f32);
  let (tx, ty) = (tx as u32, ty as u32);
  let first = run.step(parent, "inexact: first render");
  let (parent_clear, tile_clear) = (pixel(&first, W, 0, H - 1), pixel(&first, W, tx + 40, ty + 30));
  let fp = facts(ctx, parent);
  parent_list.write(ctx, 0, sprite(50.0, 100.0, 16.0, 16.0, GREEN, HALF, 1.0));
  let moved = run.step(parent, "inexact: parent move");
  run.expect(parent, fp, Render::Damage(Some(2 * rect_px(16, 16))), "inexact: the parent renders from rectangles");
  run.cleared(&moved, W, 20, 100, parent_clear, "inexact: the wipe stores the clear's bytes");
  let ft = facts(ctx, tile);
  tile_list.write(ctx, 0, sprite(30.0, 20.0, 8.0, 8.0, RED, HALF, 1.0));
  let moved = run.step(parent, "inexact: tile move");
  run.expect(tile, ft, Render::Damage(Some(2 * rect_px(8, 8))), "inexact: the tile renders from rectangles");
  run.cleared(&moved, W, tx + 12, ty + 12, tile_clear, "inexact: the tile's translucent wipe");
}

// 9. A target sampling a damaged one, and a manual one across two scoped
// flushes.
fn scenario_sampling(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "sampled list");
  let sprites = [sprite(64.0, 64.0, 20.0, 20.0, RED, 1.0, 1.0), sprite(20.0, 20.0, 10.0, 10.0, GREEN, 1.0, 2.0)];
  let list = List::new(ctx, rig, t, rig.blended, &sprites, W as f32, H as f32);
  // The sampler draws one sprite over its whole area, tinted by the
  // sampled target's center.
  let cover = [sprite(64.0, 64.0, W as f32, H as f32, WHITE, 1.0, 1.0)];
  let sampler = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "sampler");
  plain_entry(ctx, rig, sampler, rig.blended, &cover);
  plain_params(ctx, sampler, t);
  run.step(t, "sampling: first render");
  let before = run.read(sampler, "sampling: sampler first render");
  let (ft, fs) = (facts(ctx, t), facts(ctx, sampler));
  list.write(ctx, 0, sprite(100.0, 100.0, 20.0, 20.0, RED, 1.0, 1.0));
  run.step(t, "sampling: the sampled target moved");
  let after = run.read(sampler, "sampling: the sampler after");
  let ft = run.expect(t, ft, Render::Damage(Some(2 * rect_px(20, 20))), "sampling: the sampled target is damage");
  run.expect(sampler, fs, Render::Full, "sampling: a target sampling it renders in full");
  differs(&after, &before, W, 64, 64, "sampling: the sampler sees the new center");

  // A manual target sampling the list target: each render's scoped flush
  // renders the list target's pending rectangles first.
  let mut manual_spec = spec(W, H, CLEAR, 1, "manual");
  manual_spec.manual = true;
  let manual =
    ctx.create_draw_target(manual_spec, alloy::DepthStorage::None, alloy::TextureFormat::Rgba8).expect("manual");
  plain_entry(ctx, rig, manual, rig.blended, &cover);
  plain_params(ctx, manual, t);
  list.write(ctx, 0, sprite(64.0, 64.0, 20.0, 20.0, RED, 1.0, 1.0));
  ctx.render_target(manual, None, None).expect("first manual render");
  let ft = run.expect(t, ft, Render::Damage(Some(2 * rect_px(20, 20))), "sampling: the first scoped flush is damage");
  list.write(ctx, 1, sprite(40.0, 20.0, 10.0, 10.0, GREEN, 1.0, 2.0));
  ctx.render_target(manual, None, None).expect("second manual render");
  run.expect(t, ft, Render::Damage(Some(2 * rect_px(10, 10))), "sampling: the second scoped flush is damage");
  let shown = run.read(manual, "sampling: the manual target");
  run.read(t, "sampling: the list target after the scoped flushes");
  assert_eq!(pixel(&shown, W, 10, 10), [255, 0, 0, 255], "sampling: the manual target sampled the red center");
}

// 10. A plain entry beside the list, with depth: a key change moves a list
// sprite behind it.
fn scenario_mixed(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::Buffer, "mixed");
  let sprites = [sprite(40.0, 40.0, 20.0, 20.0, RED, 1.0, 1.0), sprite(90.0, 90.0, 10.0, 10.0, GREEN, 1.0, 1.0)];
  let list = List::new(ctx, rig, t, rig.depth, &sprites, W as f32, H as f32);
  plain_entry(ctx, rig, t, rig.depth, &[sprite(50.0, 40.0, 30.0, 30.0, BLUE, 1.0, 3.0)]);
  let first = run.step(t, "mixed: first render");
  let f = facts(ctx, t);
  assert_eq!(pixel(&first, W, 45, 40), [255, 0, 0, 255], "mixed: red is in front of the plain entry");
  list.write(ctx, 0, sprite(40.0, 40.0, 20.0, 20.0, RED, 1.0, 5.0));
  let behind = run.step(t, "mixed: key change behind");
  run.expect(t, f, Render::Damage(Some(rect_px(20, 20))), "mixed: a key change is damage");
  assert_eq!(pixel(&behind, W, 45, 40), [0, 0, 255, 255], "mixed: the plain entry now covers red");
  assert_eq!(pixel(&behind, W, 32, 40), [255, 0, 0, 255], "mixed: red outside the plain entry still draws");
  same(&behind, &first, W, 90, 90, "mixed: the other sprite is kept");
}

// 11. Rectangles pending when the target resizes, and when a tile moves.
fn scenario_pending(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "pending resize");
  let sprites = [sprite(20.0, 20.0, 10.0, 10.0, RED, HALF, 1.0), sprite(80.0, 80.0, 10.0, 10.0, GREEN, HALF, 2.0)];
  let list = List::new(ctx, rig, t, rig.blended, &sprites, W as f32, H as f32);
  run.step(t, "pending: first render");
  let f = facts(ctx, t);
  list.write(ctx, 0, sprite(30.0, 20.0, 10.0, 10.0, RED, HALF, 1.0));
  ctx.flush_draw_lists();
  ctx.resize_target(t, RESIZED, RESIZED).expect("resize");
  run.step(t, "pending: resized");
  run.expect(t, f, Render::Full, "pending: rectangles pending at a resize render in full");

  const TILE: u32 = 48;
  let parent = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "pending rect");
  let tile = ctx.create_sub_target(parent, 8, 40, spec(TILE, TILE, TILE_CLEAR_A, 1, "pending tile")).expect("tile");
  let tile_list =
    List::new(ctx, rig, tile, rig.blended, &[sprite(12.0, 12.0, 8.0, 8.0, BLUE, 1.0, 1.0)], TILE as f32, TILE as f32);
  run.step(parent, "pending: tile first render");
  let (fp, ft) = (facts(ctx, parent), facts(ctx, tile));
  tile_list.write(ctx, 0, sprite(30.0, 12.0, 8.0, 8.0, BLUE, 1.0, 1.0));
  ctx.flush_draw_lists();
  ctx.set_target_rect(tile, 40, 8, TILE, TILE).expect("move the tile");
  run.step(parent, "pending: tile moved");
  run.expect(parent, fp, Render::Full, "pending: a tile move with rectangles pending renders the parent in full");
  run.expect(tile, ft, Render::Full, "pending: and the moved tile in full");
}

// 12. A mipmapped target, and one with its depth as a texture.
fn scenario_storage(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let mut mip_spec = spec(W, H, CLEAR, 1, "mipmapped");
  mip_spec.sampler = alloy::SamplerState { mipmap: true, ..alloy::SamplerState::default() };
  let mip = ctx.create_draw_target(mip_spec, alloy::DepthStorage::None, alloy::TextureFormat::Rgba8).expect("mip");
  let sprites = [sprite(30.0, 30.0, 16.0, 16.0, RED, HALF, 1.0), sprite(90.0, 60.0, 16.0, 16.0, GREEN, HALF, 2.0)];
  let list = List::new(ctx, rig, mip, rig.blended, &sprites, W as f32, H as f32);
  run.step(mip, "storage: mipmapped first render");
  let f = facts(ctx, mip);
  list.write(ctx, 0, sprite(30.0, 50.0, 16.0, 16.0, RED, HALF, 1.0));
  run.step(mip, "storage: mipmapped move");
  run.expect(mip, f, Render::Damage(Some(2 * rect_px(16, 16))), "storage: a mipmapped target is damage");

  let depth_target = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::Texture, "depth texture");
  let list = List::new(ctx, rig, depth_target, rig.depth, &sprites, W as f32, H as f32);
  run.step(depth_target, "storage: depth texture first render");
  let f = facts(ctx, depth_target);
  list.write(ctx, 1, sprite(90.0, 80.0, 16.0, 16.0, GREEN, 1.0, 2.0));
  run.step(depth_target, "storage: depth texture move");
  run.expect(depth_target, f, Render::Damage(None), "storage: a depth-texture target is damage");
}

// A GL perspective matrix with its eye at `eye` looking down -z, y-down
// like the orthographic views: the projection times the translation by
// -eye, column-major.
fn perspective_matrix(eye: [f32; 3]) -> [f32; 16] {
  let mut m = [0.0f32; 16];
  m[0] = FOCAL;
  m[5] = FOCAL;
  m[10] = -(FAR + NEAR) / (FAR - NEAR);
  m[11] = -1.0;
  m[14] = -2.0 * FAR * NEAR / (FAR - NEAR);
  for r in 0..4 {
    m[12 + r] -= m[r] * eye[0] + m[4 + r] * eye[1] + m[8 + r] * eye[2];
  }
  m
}

// 13. A perspective view, and an oversampled list with a screen reach.
fn scenario_projection(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "perspective");
  let sprites = [sprite(50.0, 60.0, 12.0, 12.0, RED, HALF, 1.0), sprite(80.0, 70.0, 12.0, 12.0, GREEN, HALF, 2.0)];
  let view = perspective_matrix([60.0, 70.0, EYE_HEIGHT]);
  let list = List::with_view(ctx, rig, t, rig.blended, &sprites, view, false);
  // The sprites lie in the plane the boxes do: the drawn matrix is the
  // projected one.
  ctx.set_target_params(t, &[("uDepthPerKey".to_string(), ParamValue::Scalar(0.0))]).expect("flat sprites");
  run.step(t, "projection: perspective first render");
  let f = facts(ctx, t);
  list.write(ctx, 0, sprite(40.0, 50.0, 12.0, 12.0, RED, HALF, 1.0));
  run.step(t, "projection: perspective move");
  run.expect(t, f, Render::Damage(None), "projection: a move under a perspective view is damage");

  // The list measures reach in half the target's pixels; each record's
  // key is its screen-size floor.
  let o = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "oversampled");
  let reach = [sprite(30.0, 30.0, 6.0, 6.0, RED, HALF, 4.0), sprite(90.0, 90.0, 6.0, 6.0, GREEN, HALF, 3.0)];
  let list = List::with_view(ctx, rig, o, rig.blended, &reach, view_matrix(0.0, 0.0, W as f32, H as f32), true);
  list.set_viewport(ctx, [OVERSAMPLED, OVERSAMPLED]);
  run.step(o, "projection: oversampled first render");
  let f = facts(ctx, o);
  list.write(ctx, 0, sprite(50.0, 30.0, 6.0, 6.0, RED, HALF, 4.0));
  run.step(o, "projection: oversampled move");
  run.expect(o, f, Render::Damage(None), "projection: an oversampled move with a reach is damage");
}

// A seeded LCG: the same sequence in both runs.
struct Lcg(u64);

impl Lcg {
  fn unit(&mut self) -> f32 {
    self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (self.0 >> 40) as f32 / (1u64 << 24) as f32
  }

  fn below(&mut self, n: usize) -> usize {
    ((self.unit() * n as f32) as usize).min(n - 1)
  }
}

// 14. A seeded random sequence on a blended target.
fn scenario_random(run: &mut Run, rig: &Rig) {
  let ctx = run.ctx;
  let mut rng = Lcg(RANDOM_SEED);
  let colours = [RED, GREEN, BLUE, YELLOW, WHITE];
  let mut sprites: Vec<[f32; RECORD_FLOATS]> = (0..RANDOM_SPRITES)
    .map(|_| {
      let size = 4.0 + rng.unit() * RANDOM_MAX_SIZE;
      let colour = colours[rng.below(colours.len())];
      sprite(
        rng.unit() * W as f32,
        rng.unit() * H as f32,
        size,
        size,
        colour,
        HALF,
        rng.below(RANDOM_KEYS as usize) as f32,
      )
    })
    .collect();
  let t = draw_target(ctx, CLEAR, 1, alloy::DepthStorage::None, "random");
  let list = List::new(ctx, rig, t, rig.blended, &sprites, W as f32, H as f32);
  run.step(t, "random: first render");
  let f = facts(ctx, t);
  for render in 0..RANDOM_RENDERS {
    for _ in 0..1 + rng.below(RANDOM_POINTS) {
      for _ in 0..1 + rng.below(RANDOM_WRITES) {
        let slot = rng.below(RANDOM_SPRITES);
        let s = &mut sprites[slot];
        match rng.below(5) {
          0 => {
            s[0] = rng.unit() * W as f32;
            s[1] = rng.unit() * H as f32;
          }
          1 => s[2] = 0.0,
          2 => s[8] = rng.below(RANDOM_KEYS as usize) as f32,
          3 => {
            let c = colours[rng.below(colours.len())];
            *s = sprite(s[0], s[1], s[2], s[3], c, HALF, s[8]);
          }
          _ => {
            s[2] = 4.0 + rng.unit() * RANDOM_MAX_SIZE;
            s[3] = 4.0 + rng.unit() * RANDOM_MAX_SIZE;
          }
        }
        list.write(ctx, slot, *s);
      }
      ctx.flush_draw_lists();
    }
    run.step(t, &format!("random: render {render}"));
  }
  let now = facts(ctx, t);
  let (full, damage) = (now.full - f.full, now.damage - f.damage);
  println!("ok: random: {full} full and {damage} damage renders over {RANDOM_RENDERS} renders");
  if !run.force {
    assert!(damage > 0, "random: the sequence rendered from rectangles");
  }
}

type Scenario = fn(&mut Run, &Rig);

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "target damage probe",
    ISize::new(400, 300),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let rig = Rig::new(&ctx);
    let scenarios: [(&str, Scenario); 15] = [
      ("sprites", scenario_sprites),
      ("top edge", scenario_top_edge),
      ("two points", scenario_two_points),
      ("fallbacks", scenario_fallbacks),
      ("depth", scenario_depth),
      ("tiles", scenario_tiles),
      ("population", scenario_population),
      ("inexact clear", scenario_inexact),
      ("sampling", scenario_sampling),
      ("mixed entries", scenario_mixed),
      ("pending", scenario_pending),
      ("storage", scenario_storage),
      ("projection", scenario_projection),
      ("random", scenario_random),
      ("budget", scenario_budget),
    ];
    for (name, scenario) in scenarios {
      ctx.set_force_full_renders(true);
      let mut forced = Run { ctx: &ctx, force: true, shots: Vec::new(), reference: None };
      scenario(&mut forced, &rig);
      let forced = forced.shots;
      ctx.set_force_full_renders(false);
      let mut damaged = Run { ctx: &ctx, force: false, shots: Vec::new(), reference: Some(&forced) };
      scenario(&mut damaged, &rig);
      assert_eq!(damaged.shots.len(), forced.len(), "{name}: both runs took the same steps");
      for ((what, a), (_, b)) in damaged.shots.iter().zip(forced.iter()) {
        assert!(a == b, "{name}: {what}: the damage render differs from the full render");
      }
      println!("ok: {name}: {} readbacks byte-identical to the forced full renders", forced.len());
    }
    println!("target damage verified");
  });
}

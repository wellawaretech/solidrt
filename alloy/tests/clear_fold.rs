//! The clear fold on the real GL path (anvil's walk.rs `clear_color`): an
//! opaque plain rect over the whole target as a list's first draw becomes
//! the target's clear color and draws no instance, and the pixels are
//! exactly those of the unfolded draw. Every case renders one list twice,
//! with the fold on and with it off (anvil's test-only
//! `walk::set_clear_fold`), into the offscreen rig both multisampled and
//! single-sample (`render_display_list_to_texture`'s `aa`), reads both
//! back and compares every byte. The instances each draw issued
//! (`Context::raster_counters`, `renderer_instances`) say whether the fold
//! happened: one fewer folded.
//!
//! Folded: a background with content after it (rounded rects, an oval, a
//! stroke, a translucent rect, a stencil clip, a faded group, a multiply
//! blend that reads the destination), and a background alone (a draw with
//! no instance left). Not folded, the same pixels and instances: a
//! background below alpha 1, one a pixel short of the target, one under a
//! rounded clip, one after another draw, and one inside a layer.
//!
//! Bounded by the target: the folded clear colors no pixel outside the
//! target where the framebuffer's storage is larger (a window surface
//! wider than the size it was given, the rig's aligned storage). The
//! folded cases draw again through `Context::test_draw_in_storage` into
//! storage larger than the target, cleared to transparent black as the
//! callers clear, and every byte of the whole storage is compared, folded
//! against drawn, and outside the target against the caller's clear.
//!
//! The walk's decision itself is anvil's unit test
//! (anvil/src/tests/clear_fold.rs).
//!
//! Run: cargo test -p alloy --test clear_fold

mod common;

use alloy::renderer::prelude::*;
use alloy::renderer::{
  BlendMode, ClipOperation, Color, DisplayList, DisplayListBuilder, DrawStyle, ISize, Paint, Point, Rect,
  RoundingRadii, Size,
};
use alloy::Context;

// The target, in pixels: not a multiple of a tile, so the edges are drawn
// partly covered tiles.
const WIDTH: u32 = 203;
const HEIGHT: u32 = 151;
// The content's corner radius, a stroke width, and the alpha of the
// translucent draws and the faded group.
const RADIUS: f32 = 14.0;
const STROKE: f32 = 3.0;
const TRANSLUCENT: f32 = 0.5;

// The storage the bounded cases draw into: the target rounded up to the
// rig's 64 px allocation step, so the storage holds a margin on two sides.
const STORAGE_W: u32 = 256;
const STORAGE_H: u32 = 192;
// What a caller clears a framebuffer to before the draw: transparent black.
const CALLER_CLEAR: [f32; 4] = [0.0; 4];

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
  Rect::new(Point::new(x, y), Size::new(w, h))
}

fn target() -> Rect {
  rect(0.0, 0.0, WIDTH as f32, HEIGHT as f32)
}

fn solid(r: f32, g: f32, b: f32, a: f32) -> Paint {
  let mut paint = Paint::default();
  paint.set_color(Color::new_srgba(r, g, b, a));
  paint
}

// A background color whose channels are no boundary value, so a clear
// rounded another way than a fragment would show.
fn background() -> Paint {
  solid(0.13, 0.57, 0.81, 1.0)
}

fn list(build: impl FnOnce(&mut DisplayListBuilder)) -> DisplayList {
  let mut b = DisplayListBuilder::new(None);
  build(&mut b);
  b.build().expect("build the list")
}

// The content drawn after the background in the folded cases.
fn content(b: &mut DisplayListBuilder) {
  let radii = RoundingRadii::circular([RADIUS; 4]);
  b.draw_rounded_rect(&rect(10.0, 10.0, 90.0, 60.0), &radii, &solid(1.0, 1.0, 1.0, 1.0));
  b.draw_oval(&rect(110.0, 12.0, 70.0, 50.0), &solid(0.9, 0.2, 0.1, 1.0));
  let mut stroked = solid(0.0, 0.0, 0.0, 1.0);
  stroked.set_draw_style(DrawStyle::Stroke).set_stroke_width(STROKE);
  b.draw_rect(&rect(20.5, 85.5, 60.0, 40.0), &stroked);
  b.draw_rect(&rect(60.0, 40.0, 80.0, 60.0), &solid(0.0, 0.8, 0.2, TRANSLUCENT));
  b.save().clip_oval(&rect(100.0, 70.0, 90.0, 70.0), ClipOperation::Intersect);
  b.draw_rect(&rect(90.0, 60.0, 110.0, 90.0), &solid(0.95, 0.85, 0.1, 1.0));
  b.restore();
  b.save_layer(&Rect::zero(), Some(&solid(0.0, 0.0, 0.0, TRANSLUCENT)));
  b.draw_rounded_rect(&rect(30.0, 100.0, 60.0, 40.0), &radii, &solid(0.5, 0.0, 0.7, 1.0));
  b.restore();
  let mut multiply = solid(0.8, 0.4, 0.2, 1.0);
  multiply.set_blend_mode(BlendMode::Multiply);
  b.draw_rect(&rect(150.0, 90.0, 45.0, 55.0), &multiply);
}

// `list` drawn with the fold on or off: its pixels and the instances the
// draw issued.
fn render(ctx: &Context, list: &DisplayList, aa: bool, fold: bool) -> (Vec<u8>, u64) {
  anvil::walk::set_clear_fold(fold);
  let before = ctx.raster_counters().renderer_instances;
  let texture = ctx.render_display_list_to_texture(list, WIDTH, HEIGHT, aa).expect("rasterize the list");
  let instances = ctx.raster_counters().renderer_instances - before;
  let pixels = ctx.read_texture(&texture, WIDTH, HEIGHT).expect("read the target back");
  anvil::walk::set_clear_fold(true);
  (pixels, instances)
}

// A pixel where two pictures differ: where, and both values.
type Difference = ((u32, u32), [u8; 4], [u8; 4]);

// The first pixel where two pictures differ.
fn first_difference(a: &[u8], b: &[u8]) -> Option<Difference> {
  let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
  a.iter().zip(b).enumerate().find(|(_, (p, q))| p != q).map(|(i, (p, q))| {
    let i = i as u32;
    ((i % WIDTH, i / WIDTH), *p, *q)
  })
}

// Render `list` both ways on both targets: every pixel the same, and the
// folded draw one instance fewer exactly when `folds`.
fn check(ctx: &Context, name: &str, list: &DisplayList, folds: bool) {
  for aa in [true, false] {
    let target = if aa { "multisampled" } else { "single-sample" };
    let (folded, folded_instances) = render(ctx, list, aa, true);
    let (drawn, drawn_instances) = render(ctx, list, aa, false);
    common::save_png(&format!("clear_fold_{name}_{target}_folded"), &folded, WIDTH, HEIGHT);
    common::save_png(&format!("clear_fold_{name}_{target}_drawn"), &drawn, WIDTH, HEIGHT);
    assert_eq!(folded.len(), drawn.len(), "{name}, {target}: the two readbacks differ in size");
    if let Some((at, a, b)) = first_difference(&folded, &drawn) {
      panic!("{name}, {target}: pixel {at:?} is {a:?} folded and {b:?} drawn");
    }
    let fewer = if folds { 1 } else { 0 };
    assert_eq!(
      drawn_instances - folded_instances,
      fewer,
      "{name}, {target}: {folded_instances} instances folded, {drawn_instances} drawn"
    );
  }
  let verdict = if folds { "folds" } else { "does not fold" };
  println!("ok: {name} {verdict}, the same pixels on a multisampled and a single-sample target");
}

// `list` drawn with the fold on or off into storage larger than the target:
// the whole storage's pixels (rows bottom-up, the target at the bottom-left)
// and the instances the draw issued.
fn render_in_storage(ctx: &Context, list: &DisplayList, aa: bool, fold: bool) -> (Vec<u8>, u64) {
  anvil::walk::set_clear_fold(fold);
  let before = ctx.raster_counters().renderer_instances;
  let pixels = ctx
    .test_draw_in_storage(list, (WIDTH, HEIGHT), (STORAGE_W, STORAGE_H), CALLER_CLEAR, aa)
    .expect("draw into the larger storage");
  let instances = ctx.raster_counters().renderer_instances - before;
  anvil::walk::set_clear_fold(true);
  (pixels, instances)
}

// Render a folding `list` both ways into storage larger than the target, on
// both sample counts: every byte of the whole storage the same, the folded
// draw one instance fewer, and every pixel outside the target still the
// caller's clear.
fn check_bounded(ctx: &Context, name: &str, list: &DisplayList) {
  let clear = CALLER_CLEAR.map(|c| (c * 255.0).round() as u8);
  for aa in [true, false] {
    let target = if aa { "multisampled" } else { "single-sample" };
    let (folded, folded_instances) = render_in_storage(ctx, list, aa, true);
    let (drawn, drawn_instances) = render_in_storage(ctx, list, aa, false);
    common::save_png(&format!("clear_fold_{name}_{target}_storage_folded"), &folded, STORAGE_W, STORAGE_H);
    common::save_png(&format!("clear_fold_{name}_{target}_storage_drawn"), &drawn, STORAGE_W, STORAGE_H);
    assert_eq!(folded.len(), drawn.len(), "{name}, {target}: the two readbacks differ in size");
    let pixels = |p: &[u8]| p.as_chunks::<4>().0.to_vec();
    let (a, b) = (pixels(&folded), pixels(&drawn));
    for (i, (p, q)) in a.iter().zip(&b).enumerate() {
      let i = i as u32;
      // Bottom-up rows: the target holds the bottom HEIGHT rows' first
      // WIDTH columns.
      let (x, y) = (i % STORAGE_W, i / STORAGE_W);
      assert_eq!(p, q, "{name}, {target}: storage pixel ({x}, {y}) bottom-up is {p:?} folded and {q:?} drawn");
      if x >= WIDTH || y >= HEIGHT {
        assert_eq!(
          *p, clear,
          "{name}, {target}: storage pixel ({x}, {y}) outside the target is not the caller's clear"
        );
      }
    }
    assert_eq!(
      drawn_instances - folded_instances,
      1,
      "{name}, {target}: {folded_instances} instances folded, {drawn_instances} drawn"
    );
  }
  println!("ok: {name} folds bounded by the target, the whole larger storage the same on both sample counts");
}

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "clear fold probe",
    ISize::new(400, 300),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  app.run(|ctx, _cmd_tx, _event_rx| {
    let folded = list(|b| {
      b.draw_rect(&target(), &background());
      content(b);
    });
    check(&ctx, "background_then_content", &folded, true);
    check_bounded(&ctx, "background_then_content", &folded);

    let alone = list(|b| {
      b.draw_rect(&target(), &background());
    });
    check(&ctx, "background_alone", &alone, true);
    check_bounded(&ctx, "background_alone", &alone);

    // Past the target on every side, under a translate and a scale.
    let mapped = list(|b| {
      b.save().translate(-4.0, -4.0).scale(2.0, 2.0);
      b.draw_rect(&rect(0.0, 0.0, WIDTH as f32 / 2.0 + 4.0, HEIGHT as f32 / 2.0 + 4.0), &background());
      b.restore();
      content(b);
    });
    check(&ctx, "mapped_background", &mapped, true);
    check_bounded(&ctx, "mapped_background", &mapped);

    let translucent = list(|b| {
      b.draw_rect(&target(), &solid(0.13, 0.57, 0.81, TRANSLUCENT));
      content(b);
    });
    check(&ctx, "translucent_background", &translucent, false);

    let short = list(|b| {
      b.draw_rect(&rect(0.0, 0.0, WIDTH as f32 - 1.0, HEIGHT as f32), &background());
      content(b);
    });
    check(&ctx, "background_a_pixel_short", &short, false);

    let rounded = list(|b| {
      b.save().clip_rounded_rect(&target(), &RoundingRadii::circular([RADIUS; 4]), ClipOperation::Intersect);
      b.draw_rect(&target(), &background());
      b.restore();
      content(b);
    });
    check(&ctx, "background_under_a_rounded_clip", &rounded, false);

    let second = list(|b| {
      b.draw_rect(&rect(5.0, 5.0, 20.0, 20.0), &solid(1.0, 0.0, 0.0, 1.0));
      b.draw_rect(&target(), &background());
      content(b);
    });
    check(&ctx, "background_after_a_draw", &second, false);

    let layered = list(|b| {
      b.save_layer(&Rect::zero(), Some(&solid(0.0, 0.0, 0.0, TRANSLUCENT)));
      b.draw_rect(&target(), &background());
      content(b);
      b.restore();
    });
    check(&ctx, "background_inside_a_layer", &layered, false);

    println!("all clear fold cases verified");
  });
}

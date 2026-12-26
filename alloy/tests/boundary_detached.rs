//! Validates repaint boundaries on DETACHED (d-*) nodes. A detached node has
//! no layout box, so the snapshot path boxes it the way captures do: the
//! kind's local_bounds against the inherited frame, with a non-View's paint
//! offset countered in the raster and restored on the composited quad. A
//! Recording boundary needs no box and must behave exactly as on a laid-out
//! view.
//!
//! Scene (400x300 logical, scale 1.0, flex column):
//!   view P (0,0)-(100,100), laid out, no boundary:
//!     d-view DV (x=10,y=10), Recording boundary:
//!       d-rect green 50x50
//!   view Q (0,100)-(100,200), laid out, no boundary:
//!     d-view SV (x=10,y=10), Snapshot boundary:
//!       d-rect blue 50x50
//!   view R (0,200)-(100,300), laid out, no boundary:
//!     d-rect DR (x=10,y=10,w=50,h=50) magenta, itself a Snapshot boundary
//!     (exercises the non-View paint-offset path).
//!
//! Run: cargo test -p alloy --test boundary_detached

mod common;

use alloy::renderer::prelude::*;
use alloy::renderer::{Color, DisplayListBuilder, ISize};
use alloy::rendertree::composite::{paint_phase, PaintStats};
use alloy::rendertree::{BoundaryMode, Damage, ElementKind, PlatformContext, Rectangle, RenderTree, View, Window};
use taffy::prelude::{length, Size, Style};

const W: u32 = 400;
const H: u32 = 300;

const ROOT: u64 = 1;
const VIEW_P: u64 = 2;
const DV: u64 = 3;
const GREEN: u64 = 4;
const VIEW_Q: u64 = 5;
const SV: u64 = 6;
const BLUE: u64 = 7;
const VIEW_R: u64 = 8;
const DR: u64 = 9;

fn write_view(tree: &mut RenderTree, id: u64, f: impl FnOnce(&mut View) -> Damage) {
  tree.edit(id, |el| match &mut el.kind {
    ElementKind::View(v) => f(v),
    _ => panic!("node {id} is not a view"),
  });
}

fn write_rect(tree: &mut RenderTree, id: u64, f: impl FnOnce(&mut Rectangle) -> Damage) {
  tree.edit(id, |el| match &mut el.kind {
    ElementKind::Rectangle(r) => f(r),
    _ => panic!("node {id} is not a rect"),
  });
}

fn write_color(tree: &mut RenderTree, id: u64, color: Color) {
  tree.edit(id, |el| el.kind.paint_mut().expect("paintable kind").set_color(Some(color)));
}

fn styled(tree: &mut RenderTree, id: u64, f: impl FnOnce(&mut Style)) {
  tree.edit(id, |el| {
    f(el.style_mut().expect("layout"));
    Damage::Layout
  });
}

fn build_scene() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, Window::default().with_layout());
  tree.root = Some(ROOT);

  tree.create_node(VIEW_P, View::default().with_layout());
  tree.create_node(DV, View::default().no_layout());
  tree.create_node(GREEN, Rectangle::default().no_layout());
  tree.create_node(VIEW_Q, View::default().with_layout());
  tree.create_node(SV, View::default().no_layout());
  tree.create_node(BLUE, Rectangle::default().no_layout());
  tree.create_node(VIEW_R, View::default().with_layout());
  tree.create_node(DR, Rectangle::default().no_layout());

  tree.insert_node(ROOT, VIEW_P, None).expect("insert");
  tree.insert_node(VIEW_P, DV, None).expect("insert");
  tree.insert_node(DV, GREEN, None).expect("insert");
  tree.insert_node(ROOT, VIEW_Q, None).expect("insert");
  tree.insert_node(VIEW_Q, SV, None).expect("insert");
  tree.insert_node(SV, BLUE, None).expect("insert");
  tree.insert_node(ROOT, VIEW_R, None).expect("insert");
  tree.insert_node(VIEW_R, DR, None).expect("insert");

  for id in [VIEW_P, VIEW_Q, VIEW_R] {
    styled(&mut tree, id, |s| {
      s.size = Size { width: length(100.0), height: length(100.0) };
    });
  }

  for id in [GREEN, BLUE] {
    write_rect(&mut tree, id, |r| {
      r.set_w(Some(50.0));
      r.set_h(Some(50.0))
    });
  }
  write_rect(&mut tree, DR, |r| {
    r.set_x(Some(10.0));
    r.set_y(Some(10.0));
    r.set_w(Some(50.0));
    r.set_h(Some(50.0))
  });
  write_color(&mut tree, GREEN, Color::new_srgba(0.0, 1.0, 0.0, 1.0));
  write_color(&mut tree, BLUE, Color::new_srgba(0.0, 0.0, 1.0, 1.0));
  write_color(&mut tree, DR, Color::new_srgba(1.0, 0.0, 1.0, 1.0));

  for id in [DV, SV] {
    write_view(&mut tree, id, |v| {
      v.set_x(Some(10.0));
      v.set_y(Some(10.0))
    });
  }

  for (id, mode) in [(DV, BoundaryMode::Recording), (SV, BoundaryMode::Snapshot), (DR, BoundaryMode::Snapshot)] {
    tree.edit(id, |el| {
      el.repaint_boundary = mode;
      Damage::Paint
    });
  }
  tree
}

fn frame(tree: &mut RenderTree, platform: &PlatformContext, ctx: &alloy::Context) -> (Vec<u8>, PaintStats) {
  let mut builder = DisplayListBuilder::new(None);
  let stats = paint_phase(&mut builder, tree, platform, ctx);
  let dl = builder.build().expect("frame display list");
  let texture = ctx.render_display_list_to_texture(&dl, W, H, true).expect("frame rasterization");
  let pixels = ctx.read_texture(&texture, W, H).expect("texture readback");
  (pixels, stats)
}

fn expect_color(pixels: &[u8], x: u32, y: u32, expected: (u8, u8, u8, u8), what: &str) {
  let i = ((y * W + x) * 4) as usize;
  let (r, g, b, a) = (pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]);
  let close = |a: u8, e: u8| (a as i32 - e as i32).abs() <= 2;
  assert!(
    close(r, expected.0) && close(g, expected.1) && close(b, expected.2) && close(a, expected.3),
    "{what} at ({x},{y}): got ({r},{g},{b},{a}), expected {expected:?}"
  );
  println!("ok: {what} at ({x},{y}) = ({r},{g},{b},{a})");
}

const GREEN_PX: (u8, u8, u8, u8) = (0, 255, 0, 255);
const BLUE_PX: (u8, u8, u8, u8) = (0, 0, 255, 255);
const RED_PX: (u8, u8, u8, u8) = (255, 0, 0, 255);
const MAGENTA_PX: (u8, u8, u8, u8) = (255, 0, 255, 255);
const EMPTY_PX: (u8, u8, u8, u8) = (0, 0, 0, 0);

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "boundary detached",
    ISize::new(600, 400),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let platform = PlatformContext::new(Vec::new());
    platform.set_window_size(W as f32, H as f32);
    platform.set_display_scale(1.0);
    let mut tree = build_scene();

    // Frame 1: cache miss. DV records; SV and DR rasterize real textures
    // (the bug this example pins down: a detached snapshot boundary used to
    // fall back to inline paint because it has no layout box).
    let (f1, s1) = frame(&mut tree, &platform, &ctx);
    assert_eq!((s1.boundaries_recorded, s1.snapshots_rasterized), (1, 2), "frame 1 fills all caches");
    expect_color(&f1, 30, 30, GREEN_PX, "DV content (translated by DV's x/y)");
    expect_color(&f1, 30, 130, BLUE_PX, "SV content (translated by SV's x/y)");
    expect_color(&f1, 30, 230, MAGENTA_PX, "DR content (at its own x/y offset)");
    expect_color(&f1, 5, 230, EMPTY_PX, "left of DR is empty (offset not doubled)");
    expect_color(&f1, 65, 230, EMPTY_PX, "right of DR is empty (box is 50 wide)");

    // Frame 2: cache hit, pixel-identical.
    let (f2, s2) = frame(&mut tree, &platform, &ctx);
    assert_eq!((s2.boundaries_reused, s2.snapshots_reused), (1, 2), "frame 2 reuses all caches");
    assert_eq!((s2.boundaries_recorded, s2.snapshots_rasterized), (0, 0), "frame 2 records nothing");
    assert_eq!(f1, f2, "cache-hit frame differs from cache-miss frame");
    println!("ok: cache-hit frame is pixel-identical to the cache-miss frame");

    // Frame 3: x write on the Recording d-view. Damage::Compose keeps its
    // recording; the cache replays at the new translate.
    write_view(&mut tree, DV, |v| v.set_x(Some(20.0)));
    let (f3, s3) = frame(&mut tree, &platform, &ctx);
    assert_eq!((s3.boundaries_reused, s3.boundaries_recorded), (1, 0), "DV x write must not re-record");
    assert_eq!(s3.snapshots_reused, 2, "snapshots untouched by DV write");
    expect_color(&f3, 68, 30, GREEN_PX, "DV content moved right");
    expect_color(&f3, 15, 30, EMPTY_PX, "DV's vacated strip is empty");

    // Frame 4: x write on the Snapshot d-view. Damage::Compose keeps the
    // texture; the same quad composites at the new translate.
    write_view(&mut tree, SV, |v| v.set_x(Some(20.0)));
    let (f4, s4) = frame(&mut tree, &platform, &ctx);
    assert_eq!(
      (s4.snapshots_reused, s4.snapshots_rasterized, s4.snapshots_rerendered),
      (2, 0, 0),
      "SV x write must reuse its texture"
    );
    expect_color(&f4, 68, 130, BLUE_PX, "SV content moved right");
    expect_color(&f4, 15, 130, EMPTY_PX, "SV's vacated strip is empty");

    // Frame 5: content write under the Snapshot d-view invalidates it; the
    // dimensions are unchanged, so the storage re-renders in place.
    write_color(&mut tree, BLUE, Color::new_srgba(1.0, 0.0, 0.0, 1.0));
    let (f5, s5) = frame(&mut tree, &platform, &ctx);
    assert_eq!(
      (s5.snapshots_rerendered, s5.snapshots_reused, s5.boundaries_reused),
      (1, 1, 1),
      "content write re-renders SV in place, DR and DV stay cached"
    );
    expect_color(&f5, 68, 130, RED_PX, "SV content repainted red");

    // Frame 6: x write on the boundary d-rect itself. Rect geometry is baked
    // (Damage::Paint), so the snapshot re-renders in place and the quad
    // follows the new offset.
    write_rect(&mut tree, DR, |r| r.set_x(Some(30.0)));
    let (f6, s6) = frame(&mut tree, &platform, &ctx);
    assert_eq!((s6.snapshots_rerendered, s6.snapshots_reused), (1, 1), "DR x write re-renders in place");
    expect_color(&f6, 75, 230, MAGENTA_PX, "DR content moved right");
    expect_color(&f6, 15, 230, EMPTY_PX, "DR's vacated strip is empty");

    println!("all detached boundary checks passed");
  });
}

//! Validates captureSnapshot (service_captures) on detached (d-*) nodes: a
//! d-* node has no layout entry, so its capture is sized from the kind's
//! painted box - local_bounds(ctx.size), the same size source build() uses -
//! instead of rejecting. Covers okf/backlog/capture-detached-nodes.md:
//!   - own w/h set: an offset d-rect captures at exactly w x h, its x/y paint
//!     offset countered so the content lands at the texture origin.
//!   - no w/h: a full-bleed d-rect captures at the nearest laid-out ancestor's
//!     box (the node's real drawn extent), without its laid-out siblings.
//!   - a d-view captures at the fallback box with its matrix hoisted out
//!     (content unrotated, like a snapshot boundary).
//!   - display scale multiplies the texture's pixel dimensions.
//!   - a zero-size detached box still rejects, with the detached message.
//!   - a laid-out capture is unchanged: its layout box, detached children
//!     composited at their painted offsets.
//!
//! Scene (400x300 logical, flex column):
//!   view PARENT (200x150): GREEN_BG laid-out absolute rect filling it,
//!     D_RECT red d-rect x=10 y=20 w=40 h=40,
//!     D_VIEW d-view rotate 90deg holding D_MARKER yellow 20x20 d-rect,
//!     D_ZERO d-rect w=0 (rejection case).
//!   view PARENT2 (200x150): D_FULL blue full-bleed d-rect.
//!
//! Run: cargo test -p alloy --test capture_detached

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use alloy::renderer::prelude::*;
use alloy::renderer::{Color, DisplayListBuilder, ISize};
use alloy::rendertree::composite::paint_phase;
use alloy::rendertree::{Damage, ElementKind, PlatformContext, Rectangle, RenderTree, View, Window};
use alloy::CaptureInfo;
use taffy::prelude::{length, Size, Style};

const W: u32 = 400;
const H: u32 = 300;

const ROOT: u64 = 1;
const PARENT: u64 = 2;
const GREEN_BG: u64 = 3;
const D_RECT: u64 = 4;
const D_VIEW: u64 = 5;
const D_MARKER: u64 = 6;
const D_ZERO: u64 = 7;
const PARENT2: u64 = 8;
const D_FULL: u64 = 9;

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

fn sized(style: &mut Style, w: f32, h: f32) {
  style.size = Size { width: length(w), height: length(h) };
}

fn build_scene() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, Window::default().with_layout());
  tree.root = Some(ROOT);

  tree.create_node(PARENT, View::default().with_layout());
  tree.create_node(GREEN_BG, Rectangle::default().with_layout());
  tree.create_node(D_RECT, Rectangle::default().no_layout());
  tree.create_node(D_VIEW, View::default().no_layout());
  tree.create_node(D_MARKER, Rectangle::default().no_layout());
  tree.create_node(D_ZERO, Rectangle::default().no_layout());
  tree.create_node(PARENT2, View::default().with_layout());
  tree.create_node(D_FULL, Rectangle::default().no_layout());

  tree.insert_node(ROOT, PARENT, None).expect("insert");
  tree.insert_node(PARENT, GREEN_BG, None).expect("insert");
  tree.insert_node(PARENT, D_RECT, None).expect("insert");
  tree.insert_node(PARENT, D_VIEW, None).expect("insert");
  tree.insert_node(D_VIEW, D_MARKER, None).expect("insert");
  tree.insert_node(PARENT, D_ZERO, None).expect("insert");
  tree.insert_node(ROOT, PARENT2, None).expect("insert");
  tree.insert_node(PARENT2, D_FULL, None).expect("insert");

  styled(&mut tree, PARENT, |s| sized(s, 200.0, 150.0));
  styled(&mut tree, PARENT2, |s| sized(s, 200.0, 150.0));
  styled(&mut tree, GREEN_BG, |s| {
    // Absolute so it fills PARENT from (0,0) without entering the flex flow.
    sized(s, 200.0, 150.0);
    s.position = taffy::style::Position::Absolute;
  });

  write_color(&mut tree, GREEN_BG, Color::new_srgba(0.0, 1.0, 0.0, 1.0));

  write_rect(&mut tree, D_RECT, |r| {
    r.set_x(Some(10.0));
    r.set_y(Some(20.0));
    r.set_w(Some(40.0));
    r.set_h(Some(40.0))
  });
  write_color(&mut tree, D_RECT, Color::new_srgba(1.0, 0.0, 0.0, 1.0));

  tree.edit(D_VIEW, |el| match &mut el.kind {
    ElementKind::View(v) => v.set_rotate(Some(std::f32::consts::FRAC_PI_2)),
    _ => panic!("D_VIEW is not a view"),
  });
  write_rect(&mut tree, D_MARKER, |r| {
    r.set_w(Some(20.0));
    r.set_h(Some(20.0))
  });
  write_color(&mut tree, D_MARKER, Color::new_srgba(1.0, 1.0, 0.0, 1.0));

  write_rect(&mut tree, D_ZERO, |r| {
    r.set_w(Some(0.0));
    r.set_h(Some(10.0))
  });

  write_color(&mut tree, D_FULL, Color::new_srgba(0.0, 0.0, 1.0, 1.0));

  tree
}

type CaptureResult = Rc<RefCell<Option<Result<CaptureInfo, String>>>>;

fn request(ctx: &alloy::Context, node_id: u64) -> CaptureResult {
  let slot: CaptureResult = Rc::new(RefCell::new(None));
  let out = slot.clone();
  ctx.request_capture(node_id, Box::new(move |result| *out.borrow_mut() = Some(result)));
  slot
}

fn frame(tree: &mut RenderTree, platform: &PlatformContext, ctx: &alloy::Context) {
  let mut builder = DisplayListBuilder::new(None);
  paint_phase(&mut builder, tree, platform, ctx);
}

// Takes the delivered capture, asserts its pixel dimensions and returns its
// pixels for content checks.
fn capture(slot: &CaptureResult, expected: (u32, u32), what: &str) -> Vec<u8> {
  let info = slot
    .borrow_mut()
    .take()
    .unwrap_or_else(|| panic!("{what}: capture not delivered"))
    .unwrap_or_else(|e| panic!("{what}: capture rejected: {e}"));
  assert_eq!((info.width, info.height), expected, "{what}: unexpected capture size");
  println!("ok: {what} captured at {}x{}", info.width, info.height);
  info.pixels
}

fn expect_color(pixels: &[u8], tex_w: u32, x: u32, y: u32, expected: (u8, u8, u8, u8), what: &str) {
  let i = ((y * tex_w + x) * 4) as usize;
  let (r, g, b, a) = (pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]);
  let close = |a: u8, e: u8| (a as i32 - e as i32).abs() <= 2;
  assert!(
    close(r, expected.0) && close(g, expected.1) && close(b, expected.2) && close(a, expected.3),
    "{what} at ({x},{y}): got ({r},{g},{b},{a}), expected {expected:?}"
  );
  println!("ok: {what} at ({x},{y}) = ({r},{g},{b},{a})");
}

const RED_PX: (u8, u8, u8, u8) = (255, 0, 0, 255);
const BLUE_PX: (u8, u8, u8, u8) = (0, 0, 255, 255);
const GREEN_PX: (u8, u8, u8, u8) = (0, 255, 0, 255);
const YELLOW_PX: (u8, u8, u8, u8) = (255, 255, 0, 255);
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
    "capture detached",
    ISize::new(600, 400),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let platform = PlatformContext::new(Vec::new());
    platform.set_window_size(W as f32, H as f32);
    platform.set_display_scale(1.0);
    let mut tree = build_scene();

    let rect_slot = request(&ctx, D_RECT);
    let full_slot = request(&ctx, D_FULL);
    let view_slot = request(&ctx, D_VIEW);
    let zero_slot = request(&ctx, D_ZERO);
    let parent_slot = request(&ctx, PARENT);
    frame(&mut tree, &platform, &ctx);

    // Own w/h: 40x40 all red, the (10,20) paint offset countered.
    let px = capture(&rect_slot, (40, 40), "d-rect with w/h");
    expect_color(&px, 40, 1, 1, RED_PX, "d-rect top-left");
    expect_color(&px, 40, 38, 38, RED_PX, "d-rect bottom-right");

    // Full-bleed: the nearest laid-out ancestor's 200x150 box, all blue.
    let px = capture(&full_slot, (200, 150), "full-bleed d-rect");
    expect_color(&px, 200, 1, 1, BLUE_PX, "full-bleed top-left");
    expect_color(&px, 200, 198, 148, BLUE_PX, "full-bleed bottom-right");

    // d-view: fallback box with the rotation hoisted out - the yellow marker
    // sits unrotated at the origin, the rest of the field is undrawn.
    let px = capture(&view_slot, (200, 150), "d-view");
    expect_color(&px, 200, 10, 10, YELLOW_PX, "d-view marker unrotated");
    expect_color(&px, 200, 100, 100, EMPTY_PX, "d-view undrawn field transparent");

    // Zero painted size still rejects, naming the detached case.
    let zero = zero_slot.borrow_mut().take().expect("zero-size capture not delivered");
    let err = zero.err().expect("zero-size detached capture must reject");
    assert!(err.contains("detached"), "rejection must name the detached case, got: {err}");
    println!("ok: zero-size d-rect rejected: {err}");

    // Laid-out capture unchanged: PARENT's layout box, green background with
    // the red d-rect composited at its painted offset. The rotated marker
    // lands above the box (rotation about the 200x150 center), so the
    // bottom-right corner stays green.
    let px = capture(&parent_slot, (200, 150), "laid-out parent");
    expect_color(&px, 200, 30, 40, RED_PX, "parent shows d-rect at its offset");
    expect_color(&px, 200, 195, 145, GREEN_PX, "parent shows green background");

    // Display scale multiplies pixel dimensions: same d-rect at scale 2.
    platform.set_display_scale(2.0);
    let rect2_slot = request(&ctx, D_RECT);
    frame(&mut tree, &platform, &ctx);
    let px = capture(&rect2_slot, (80, 80), "d-rect at scale 2");
    expect_color(&px, 80, 1, 1, RED_PX, "scale-2 top-left");
    expect_color(&px, 80, 78, 78, RED_PX, "scale-2 bottom-right");

    println!("all detached-capture checks passed");
  });
}

//! Validates that an overflow clip on a design size-carrying view clips the
//! element's layout BOX, in both fit directions. The clip rect is emitted in
//! box space, under the user chain but before the design-size fit; emitted after
//! the fit, the box-sized rect lands in design units and clips the wrong
//! rectangle both ways (okf/done/overflow-viewbox-clip.md - one rule,
//! both symptoms):
//!   - minifying fit (design larger than box, s = 0.5): the clip used to cut
//!     at half the box, cropping content to the top-left quadrant;
//!   - magnifying fit (design smaller than box, s = 2): the clip used to sit
//!     past the box's far edge, so overhanging content escaped it entirely.
//!
//! Scene (400x300 logical, display scale 1), PARENT is the capture target:
//!   view PARENT (400x300):
//!     CLIP_MIN view absolute (0,0) 200x100, designSize [400,200], overflow
//!       hidden: GREEN_FILL d-rect 400x200, RED_MIN d-rect x=340 w=60 h=200
//!       (the design right edge).
//!     CLIP_MAG view absolute (0,150) 200x100, designSize [100,50], overflow
//!       hidden: BLUE_FILL d-rect 100x50, RED_MAG d-rect y=10 w=150 h=10
//!       (overhangs the design width; box x 0..300 against a 200-wide box).
//!
//! Run: cargo test -p alloy --test overflow_design_size

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use alloy::renderer::prelude::*;
use alloy::renderer::{Color, DisplayListBuilder, ISize};
use alloy::rendertree::composite::paint_phase;
use alloy::rendertree::{Damage, ElementKind, PlatformContext, Rectangle, RenderTree, View, Window};
use alloy::CaptureInfo;
use taffy::prelude::{length, Size, Style};
use taffy::style::Overflow;

const W: u32 = 400;
const H: u32 = 300;

const ROOT: u64 = 1;
const PARENT: u64 = 2;
const CLIP_MIN: u64 = 3;
const GREEN_FILL: u64 = 4;
const RED_MIN: u64 = 5;
const CLIP_MAG: u64 = 6;
const BLUE_FILL: u64 = 7;
const RED_MAG: u64 = 8;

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

fn write_view(tree: &mut RenderTree, id: u64, f: impl FnOnce(&mut View) -> Damage) {
  tree.edit(id, |el| match &mut el.kind {
    ElementKind::View(v) => f(v),
    _ => panic!("node {id} is not a view"),
  });
}

// Absolute-positioned clipping plate: box w x h at (x, y), overflow hidden.
fn clip_plate(tree: &mut RenderTree, id: u64, x: f32, y: f32, w: f32, h: f32) {
  styled(tree, id, |s| {
    s.size = Size { width: length(w), height: length(h) };
    s.position = taffy::style::Position::Absolute;
    s.inset.left = length(x);
    s.inset.top = length(y);
    s.overflow = taffy::Point { x: Overflow::Hidden, y: Overflow::Hidden };
  });
}

fn build_scene() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, Window::default().with_layout());
  tree.root = Some(ROOT);

  tree.create_node(PARENT, View::default().with_layout());
  tree.create_node(CLIP_MIN, View::default().with_layout());
  tree.create_node(GREEN_FILL, Rectangle::default().no_layout());
  tree.create_node(RED_MIN, Rectangle::default().no_layout());
  tree.create_node(CLIP_MAG, View::default().with_layout());
  tree.create_node(BLUE_FILL, Rectangle::default().no_layout());
  tree.create_node(RED_MAG, Rectangle::default().no_layout());

  tree.insert_node(ROOT, PARENT, None).expect("insert");
  tree.insert_node(PARENT, CLIP_MIN, None).expect("insert");
  tree.insert_node(CLIP_MIN, GREEN_FILL, None).expect("insert");
  tree.insert_node(CLIP_MIN, RED_MIN, None).expect("insert");
  tree.insert_node(PARENT, CLIP_MAG, None).expect("insert");
  tree.insert_node(CLIP_MAG, BLUE_FILL, None).expect("insert");
  tree.insert_node(CLIP_MAG, RED_MAG, None).expect("insert");

  styled(&mut tree, PARENT, |s| {
    s.size = Size { width: length(W as f32), height: length(H as f32) };
  });

  // Minifying: 200x100 box, 400x200 design, fit scale 0.5 (aspect matched, no
  // letterbox). The green fill covers the design space exactly; the red bar
  // sits at the design right edge.
  clip_plate(&mut tree, CLIP_MIN, 0.0, 0.0, 200.0, 100.0);
  write_view(&mut tree, CLIP_MIN, |v| v.set_design_size(Some((400.0, 200.0))));
  write_rect(&mut tree, GREEN_FILL, |r| {
    r.set_w(Some(400.0));
    r.set_h(Some(200.0))
  });
  write_color(&mut tree, GREEN_FILL, Color::new_srgba(0.0, 1.0, 0.0, 1.0));
  write_rect(&mut tree, RED_MIN, |r| {
    r.set_x(Some(340.0));
    r.set_w(Some(60.0));
    r.set_h(Some(200.0))
  });
  write_color(&mut tree, RED_MIN, Color::new_srgba(1.0, 0.0, 0.0, 1.0));

  // Magnifying: 200x100 box, 100x50 design, fit scale 2. The red band
  // overhangs the design width by 50 design units = one whole box width.
  clip_plate(&mut tree, CLIP_MAG, 0.0, 150.0, 200.0, 100.0);
  write_view(&mut tree, CLIP_MAG, |v| v.set_design_size(Some((100.0, 50.0))));
  write_rect(&mut tree, BLUE_FILL, |r| {
    r.set_w(Some(100.0));
    r.set_h(Some(50.0))
  });
  write_color(&mut tree, BLUE_FILL, Color::new_srgba(0.0, 0.0, 1.0, 1.0));
  write_rect(&mut tree, RED_MAG, |r| {
    r.set_y(Some(10.0));
    r.set_w(Some(150.0));
    r.set_h(Some(10.0))
  });
  write_color(&mut tree, RED_MAG, Color::new_srgba(1.0, 0.0, 0.0, 1.0));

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
const GREEN_PX: (u8, u8, u8, u8) = (0, 255, 0, 255);
const BLUE_PX: (u8, u8, u8, u8) = (0, 0, 255, 255);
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
    "overflow viewbox",
    ISize::new(600, 400),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let platform = PlatformContext::new(Vec::new());
    platform.set_window_size(W as f32, H as f32);
    platform.set_display_scale(1.0);
    let mut tree = build_scene();

    let parent_slot = request(&ctx, PARENT);
    frame(&mut tree, &platform, &ctx);
    let px = capture(&parent_slot, (W, H), "parent");

    // Minifying fit: the whole box shows fitted content. Before the fix the
    // clip cut at (200,100) design units = box (100,50), leaving only the
    // top-left quadrant.
    expect_color(&px, W, 50, 25, GREEN_PX, "min: inside old quadrant stays green");
    expect_color(&px, W, 150, 80, GREEN_PX, "min: bottom-right of the box is green");
    expect_color(&px, W, 185, 50, RED_PX, "min: design right edge lands at box right edge");
    expect_color(&px, W, 250, 50, EMPTY_PX, "min: nothing paints past the box");

    // Magnifying fit: overhanging content clips exactly at the box edge.
    // Before the fix the clip sat at (200,100) design units = box (400,200),
    // so the red band escaped the box entirely.
    expect_color(&px, W, 50, 195, BLUE_PX, "mag: design fill is blue");
    expect_color(&px, W, 100, 180, RED_PX, "mag: band inside the box is red");
    expect_color(&px, W, 195, 175, RED_PX, "mag: band reaches the box right edge");
    expect_color(&px, W, 250, 175, EMPTY_PX, "mag: band clipped at the box edge");

    println!("all overflow+design-size clip checks passed");
  });
}

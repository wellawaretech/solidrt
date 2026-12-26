//! Validates the paint-time pixel snap (rendertree/grid.rs,
//! okf/done/pixel-snapped-paint-boxes.md, okf/done/pixel-snap-at-draw.md,
//! okf/done/border-width-device-pixels.md): every axis-aligned box is
//! painted with its device edges on whole pixels, whatever fraction layout,
//! a scroll offset or a translate put it at, and a rect's stroke is floored
//! to whole device pixels, so a frame of nothing but axis-aligned fills and
//! 1 px strokes holds no partially covered pixel at all - at 1x and at
//! 1.5x, where the grid is the device's, not the logical one. The same must hold inside a
//! recording boundary and a snapshot boundary, and a cache-hit frame must
//! equal the frame that filled the caches.
//!
//! A box is rounded once, on its absolute position (the nested scene): a
//! parent at 10.4 with a child at +0.3 lands the child on 11, and a
//! detached rect that fills a view at a fractional position covers the
//! pixels the view's box covers, with no partial pixel. With the rounding
//! off (`pixelSnap={false}`) the same scene does hold partial pixels.
//!
//! A snapshot boundary under a running track (the moving scene): one made
//! at rest is reused as it is when the track starts and when it ends, one
//! re-made in flight for a content change keeps its box and is done, and
//! one made in flight for a new layout size re-rasterizes once when the
//! track ends, for the box it rests at, if that box takes other texels
//! (at 1x it does; at 1.5x it does not, and the snapshot is kept).
//!
//! Scene (400x300 logical, flex column), white on transparent:
//!   spacer 16.98 tall, then a 1 px divider (lands at 17 at 1x);
//!   spacer 16.98, then a 200x16.98 box with an inset stroke;
//!   a 50 px scroller (overflow hidden) scrolled by 0.3, holding a 16.98
//!     spacer and a 1 px divider;
//!   a view translated by (0.5, 0.5) holding a stroked box;
//!   a recording boundary holding a stroked box;
//!   a snapshot boundary holding a stroked box.
//!
//! Run: cargo test -p alloy --test pixel_snap

mod common;

use alloy::renderer::prelude::*;
use alloy::renderer::{Color, DisplayListBuilder, DrawStyle, ISize};
use alloy::rendertree::composite::{paint_phase, PaintStats};
use alloy::rendertree::transitions::AnimValue;
use alloy::rendertree::{
  AnimProp, BoundaryMode, Curve, Damage, ElementKind, PlatformContext, Rectangle, RenderTree, TransitionConfig,
  TransitionSpec, View, Window,
};
use taffy::prelude::{length, Size, Style};
use taffy::style::Overflow;

const W: u32 = 400;
const H: u32 = 300;
// The coverage probe's line box: a 16.98 px row puts its rows at fractions.
const ROW: f32 = 16.98;
const BOX_W: f32 = 200.0;
const SCROLLER_H: f32 = 50.0;
const SCROLL: f32 = 0.3;
const NUDGE: f32 = 0.5;
// The static scale written on the recording boundary: 1.5 and 2.25 device
// pixels per logical pixel at the two display scales, neither a whole one,
// so only a stroke floored at the new scale holds no partial pixel.
const RECORDING_ZOOM: f32 = 1.5;
// Frames enough for a static scale write to come to rest (three looks at
// one scale) and the recording to be made again, with room to spare.
const FRAMES_TO_REST: usize = 6;
// Each scale with the logical stroke width its scene is drawn with: the
// snap puts box edges on the grid, a stroke's inner edge is one stroke
// width in, and the stroke is floored to whole device pixels, so a 1
// logical px stroke at 1.5x is 1 device pixel and its inner edge lands on
// the grid too (okf/done/border-width-device-pixels.md).
const SCALES: [(f32, f32); 2] = [(1.0, 1.0), (1.5, 1.0)];

const ROOT: u64 = 1;
const SPACER_A: u64 = 2;
const DIVIDER: u64 = 3;
const SPACER_B: u64 = 4;
const BORDER: u64 = 5;
const SCROLLER: u64 = 6;
const SCROLL_SPACER: u64 = 7;
const SCROLL_DIVIDER: u64 = 8;
const NUDGED: u64 = 9;
const NUDGED_BORDER: u64 = 10;
const RECORDING: u64 = 11;
const RECORDING_BORDER: u64 = 12;
const SNAPSHOT: u64 = 13;
const SNAPSHOT_BORDER: u64 = 14;

// The nested scene: a holder at (10.4, 10.4) with a filled child 0.3 in,
// and a detached stroked rect filling the holder.
const HOLDER: u64 = 2;
const NESTED: u64 = 3;
const BACKGROUND: u64 = 4;
const HOLDER_AT: f32 = 10.4;
const NESTED_AT: f32 = 0.3;
const HOLDER_SIZE: f32 = 100.3;
const NESTED_SIZE: f32 = 5.0;

fn styled(tree: &mut RenderTree, id: u64, f: impl FnOnce(&mut Style)) {
  tree.edit(id, |el| {
    f(el.style_mut().expect("layout"));
    Damage::Layout
  });
}

fn sized(style: &mut Style, w: f32, h: f32) {
  style.size = Size { width: length(w), height: length(h) };
  style.flex_shrink = 0.0;
}

fn white(tree: &mut RenderTree, id: u64, style: DrawStyle, stroke: f32) {
  tree.edit(id, |el| {
    let paint = el.kind.paint_mut().expect("paintable kind");
    paint.set_color(Some(Color::new_srgba(1.0, 1.0, 1.0, 1.0)));
    paint.set_stroke_width(Some(stroke));
    paint.set_draw_style(Some(style))
  });
}

fn boundary(tree: &mut RenderTree, id: u64, mode: BoundaryMode) {
  tree.edit(id, |el| {
    el.repaint_boundary = mode;
    Damage::Paint
  });
}

fn build_scene(stroke: f32) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, Window::default().with_layout());
  tree.root = Some(ROOT);
  for id in [SPACER_A, SPACER_B, SCROLLER, SCROLL_SPACER, NUDGED, RECORDING, SNAPSHOT] {
    tree.create_node(id, View::default().with_layout());
  }
  for id in [DIVIDER, BORDER, SCROLL_DIVIDER, NUDGED_BORDER, RECORDING_BORDER, SNAPSHOT_BORDER] {
    tree.create_node(id, Rectangle::default().with_layout());
  }
  for id in [SPACER_A, DIVIDER, SPACER_B, BORDER, SCROLLER, NUDGED, RECORDING, SNAPSHOT] {
    tree.insert_node(ROOT, id, None).expect("insert");
  }
  tree.insert_node(SCROLLER, SCROLL_SPACER, None).expect("insert");
  tree.insert_node(SCROLLER, SCROLL_DIVIDER, None).expect("insert");
  tree.insert_node(NUDGED, NUDGED_BORDER, None).expect("insert");
  tree.insert_node(RECORDING, RECORDING_BORDER, None).expect("insert");
  tree.insert_node(SNAPSHOT, SNAPSHOT_BORDER, None).expect("insert");

  for id in [SPACER_A, SPACER_B, SCROLL_SPACER] {
    styled(&mut tree, id, |s| sized(s, W as f32, ROW));
  }
  for id in [DIVIDER, SCROLL_DIVIDER] {
    styled(&mut tree, id, |s| sized(s, W as f32, 1.0));
    white(&mut tree, id, DrawStyle::Fill, stroke);
  }
  for id in [BORDER, NUDGED_BORDER, RECORDING_BORDER, SNAPSHOT_BORDER] {
    styled(&mut tree, id, |s| sized(s, BOX_W, ROW));
    white(&mut tree, id, DrawStyle::Stroke, stroke);
  }
  for id in [NUDGED, RECORDING, SNAPSHOT] {
    styled(&mut tree, id, |s| sized(s, BOX_W, ROW));
  }
  styled(&mut tree, SCROLLER, |s| {
    sized(s, W as f32, SCROLLER_H);
    s.overflow.x = Overflow::Hidden;
    s.overflow.y = Overflow::Hidden;
  });
  tree.edit(SCROLLER, |el| match &mut el.kind {
    ElementKind::View(v) => v.set_scroll_y(Some(SCROLL)),
    _ => panic!("scroller is not a view"),
  });
  tree.edit(NUDGED, |el| match &mut el.kind {
    ElementKind::View(v) => {
      v.set_x(Some(NUDGE));
      v.set_y(Some(NUDGE))
    }
    _ => panic!("nudged is not a view"),
  });
  boundary(&mut tree, RECORDING, BoundaryMode::Recording);
  boundary(&mut tree, SNAPSHOT, BoundaryMode::Snapshot);
  tree
}

// The moving scene: a mover at a fraction of a pixel whose translate
// animates, holding a snapshot boundary of a fractional size around a
// stroked box.
const MOVER: u64 = 2;
const MOVED_SNAPSHOT: u64 = 3;
const MOVED_BORDER: u64 = 4;
const MOVER_AT: f32 = 10.4;
const MOVED_W: f32 = 100.3;
const MOVED_H: f32 = 20.3;
const MOVE_TO: f32 = 30.0;
// How much narrower the snapshot gets when it is resized in flight.
const MOVED_SHRINK: f32 = 10.0;
const MOVE: TransitionSpec = TransitionSpec::Tween { duration_ms: 100.0, curve: Curve::Linear };

fn build_moving(stroke: f32) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, Window::default().with_layout());
  tree.root = Some(ROOT);
  tree.create_node(MOVER, View::default().with_layout());
  tree.create_node(MOVED_SNAPSHOT, View::default().with_layout());
  tree.create_node(MOVED_BORDER, Rectangle::default().with_layout());
  tree.insert_node(ROOT, MOVER, None).expect("insert");
  tree.insert_node(MOVER, MOVED_SNAPSHOT, None).expect("insert");
  tree.insert_node(MOVED_SNAPSHOT, MOVED_BORDER, None).expect("insert");
  styled(&mut tree, MOVER, |s| {
    sized(s, MOVED_W, MOVED_H);
    s.margin.left = length(MOVER_AT);
    s.margin.top = length(MOVER_AT);
  });
  for id in [MOVED_SNAPSHOT, MOVED_BORDER] {
    styled(&mut tree, id, |s| sized(s, MOVED_W, MOVED_H));
  }
  white(&mut tree, MOVED_BORDER, DrawStyle::Stroke, stroke);
  boundary(&mut tree, MOVED_SNAPSHOT, BoundaryMode::Snapshot);
  tree.edit(MOVER, |el| {
    el.transitions = Some(Box::new(TransitionConfig { all: Some(MOVE.into()), ..Default::default() }));
    Damage::None
  });
  tree
}

// The snapshot's (reused, re-rendered or rasterized) counts of a frame.
// The texels a side of a snapshot made under a track takes: its size
// rounded to whole device pixels (boundary::whole_texels).
fn in_flight_texels(side: f32, scale: f32) -> i32 {
  (side * scale).round() as i32
}

// The texels the same side takes at rest, its edges snapped to the device
// grid where it starts at `start`.
fn rest_texels(start: f32, side: f32, scale: f32) -> i32 {
  ((start + side) * scale).round() as i32 - (start * scale).round() as i32
}

fn snapshot_counts(stats: &PaintStats) -> (u32, u32) {
  (stats.snapshots_reused, stats.snapshots_rerendered + stats.snapshots_rasterized)
}

// root > holder (at HOLDER_AT both ways) > [background: a detached stroked
// rect filling the holder, as every stock border is drawn; nested: a fill
// NESTED_AT in]
fn build_nested(stroke: f32) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, Window::default().with_layout());
  tree.root = Some(ROOT);
  tree.create_node(HOLDER, View::default().with_layout());
  tree.create_node(NESTED, Rectangle::default().with_layout());
  tree.create_node(BACKGROUND, Rectangle::default().no_layout());
  tree.insert_node(ROOT, HOLDER, None).expect("insert");
  tree.insert_node(HOLDER, BACKGROUND, None).expect("insert");
  tree.insert_node(HOLDER, NESTED, None).expect("insert");
  styled(&mut tree, HOLDER, |s| {
    sized(s, HOLDER_SIZE, HOLDER_SIZE);
    s.margin.left = length(HOLDER_AT);
    s.margin.top = length(HOLDER_AT);
  });
  styled(&mut tree, NESTED, |s| {
    sized(s, NESTED_SIZE, NESTED_SIZE);
    s.margin.left = length(NESTED_AT);
    s.margin.top = length(NESTED_AT);
  });
  white(&mut tree, NESTED, DrawStyle::Fill, stroke);
  white(&mut tree, BACKGROUND, DrawStyle::Stroke, stroke);
  tree
}

fn frame(tree: &mut RenderTree, platform: &PlatformContext, ctx: &alloy::Context, scale: f32) -> (Vec<u8>, PaintStats) {
  let mut builder = DisplayListBuilder::new(None);
  builder.scale(scale, scale);
  let stats = paint_phase(&mut builder, tree, platform, ctx);
  let dl = builder.build().expect("frame display list");
  let (w, h) = ((W as f32 * scale) as u32, (H as f32 * scale) as u32);
  let texture = ctx.render_display_list_to_texture(&dl, w, h, true).expect("frame rasterization");
  let pixels = ctx.read_texture(&texture, w, h).expect("texture readback");
  (pixels, stats)
}

// Every pixel is fully covered or empty: nothing in the scene landed off
// the grid. Alpha is the coverage of white on transparent.
fn assert_no_partial_pixels(pixels: &[u8], w: u32, what: &str) {
  for (i, px) in pixels.chunks(4).enumerate() {
    let a = px[3];
    assert!(a == 0 || a == 255, "{what}: pixel ({}, {}) has coverage {a}", i as u32 % w, i as u32 / w);
  }
}

fn has_partial_pixels(pixels: &[u8]) -> bool {
  pixels.chunks(4).any(|px| px[3] != 0 && px[3] != 255)
}

// The columns of row `y` that hold ink, in order.
fn inked_columns(pixels: &[u8], w: u32, y: u32) -> Vec<u32> {
  let row = &pixels[(4 * w * y) as usize..(4 * w * (y + 1)) as usize];
  row.chunks(4).enumerate().filter(|(_, px)| px[3] > 0).map(|(x, _)| x as u32).collect()
}

// The rows of column `x` that hold ink, in order.
fn inked_rows_in_column(pixels: &[u8], w: u32, x: u32) -> Vec<u32> {
  pixels
    .chunks(4 * w as usize)
    .enumerate()
    .filter(|(_, row)| row[4 * x as usize + 3] > 0)
    .map(|(y, _)| y as u32)
    .collect()
}

// A stroked box's edges from `near` to `far` on one axis: a run of `px`
// device pixels at each end and nothing between.
fn stroked_span(near: u32, far: u32, px: u32) -> Vec<u32> {
  (near..near + px).chain(far - px..far).collect()
}

// The rows that hold any ink, in order.
fn inked_rows(pixels: &[u8], w: u32) -> Vec<u32> {
  pixels
    .chunks(4 * w as usize)
    .enumerate()
    .filter(|(_, row)| row.iter().skip(3).step_by(4).any(|&a| a > 0))
    .map(|(y, _)| y as u32)
    .collect()
}

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app =
    alloy::setup(platform, "pixel snap", ISize::new(600, 450), alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }));
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    for (scale, stroke) in SCALES {
      let platform = PlatformContext::new(Vec::new());
      platform.set_window_size(W as f32, H as f32);
      platform.set_display_scale(scale);
      let mut tree = build_scene(stroke);
      let w = (W as f32 * scale) as u32;
      // A stroke paints its width floored to whole device pixels, at least
      // one (the engine's rule, grid::stroke_width): 1 at 1.5x for 1 px.
      let stroke_px = ((stroke * scale).floor() as u32).max(1);

      let (f1, s1) = frame(&mut tree, &platform, &ctx, scale);
      assert_eq!((s1.boundaries_recorded, s1.snapshots_rasterized), (1, 1), "frame 1 fills both caches at {scale}x");
      assert_no_partial_pixels(&f1, w, &format!("cache-miss frame at {scale}x"));

      // The divider sits at 16.98 logical: row 17 at 1x, and at 1.5x
      // device rows 25 and 26 (25.47 snaps to 25, its far edge 26.97 to
      // 27) - the first inked rows of the frame either way.
      let rows = inked_rows(&f1, w);
      let divider_top = (ROW * scale).round() as u32;
      assert_eq!(rows.first(), Some(&divider_top), "divider row at {scale}x: {rows:?}");
      // Six boxes of ink in the frame: a divider, a stroked box, the
      // scroller's divider, and three more stroked boxes; nothing else.
      assert!(rows.len() > 6, "the frame has the scene's ink at {scale}x: {rows:?}");

      // The first stroked box, measured: on a row and a column through its
      // middle, each edge is the floored stroke width in device pixels and
      // the interior is empty, so a stroke of the wrong whole width fails
      // as a partial one does.
      let border = tree.try_node(BORDER).expect("the border is in the tree");
      let at = border.placement();
      let size = border.painted_size().expect("the border box is laid out");
      let (left, right) = ((at.x * scale).round() as u32, ((at.x + size.width) * scale).round() as u32);
      let (top, bottom) = ((at.y * scale).round() as u32, ((at.y + size.height) * scale).round() as u32);
      let middle_row = ((at.y + size.height / 2.0) * scale) as u32;
      let middle_column = ((at.x + size.width / 2.0) * scale) as u32;
      let across: Vec<u32> =
        inked_columns(&f1, w, middle_row).into_iter().filter(|&x| x >= left && x < right).collect();
      assert_eq!(across, stroked_span(left, right, stroke_px), "the border's side strokes at {scale}x");
      let down: Vec<u32> =
        inked_rows_in_column(&f1, w, middle_column).into_iter().filter(|&y| y >= top && y < bottom).collect();
      assert_eq!(down, stroked_span(top, bottom, stroke_px), "the border's top and bottom strokes at {scale}x");
      println!("ok: the border's stroke is {stroke_px} device px at {scale}x");

      let (f2, s2) = frame(&mut tree, &platform, &ctx, scale);
      assert_eq!((s2.boundaries_reused, s2.snapshots_reused), (1, 1), "frame 2 reuses both caches at {scale}x");
      assert_eq!(f1, f2, "cache-hit frame differs from the cache-miss frame at {scale}x");

      // A scroll write replays the recording's and the snapshot's siblings
      // unchanged and moves the scroller's divider by a whole pixel.
      tree.edit(SCROLLER, |el| match &mut el.kind {
        ElementKind::View(v) => v.set_scroll_y(Some(SCROLL + 1.0)),
        _ => panic!("scroller is not a view"),
      });
      let (f3, _) = frame(&mut tree, &platform, &ctx, scale);
      assert_no_partial_pixels(&f3, w, &format!("scrolled frame at {scale}x"));
      assert_ne!(f1, f3, "the scroll moved the scroller's divider at {scale}x");
      println!("ok: no partially covered pixel at {scale}x; divider at row {divider_top}");

      // A static scale on the recording boundary: the recording holds a
      // stroke floored for the old scale, so it is made again once the
      // scale is at rest, and that frame holds no partial pixel at the new
      // scale either.
      tree.edit(RECORDING, |el| match &mut el.kind {
        ElementKind::View(v) => {
          v.set_scale_x(Some(RECORDING_ZOOM));
          v.set_scale_y(Some(RECORDING_ZOOM))
        }
        _ => panic!("recording is not a view"),
      });
      let mut remade = 0;
      let mut rested = Vec::new();
      for _ in 0..FRAMES_TO_REST {
        let (pixels, stats) = frame(&mut tree, &platform, &ctx, scale);
        remade += stats.boundaries_recorded;
        rested = pixels;
      }
      assert_eq!(remade, 1, "the recording is made again once for the new scale at {scale}x");
      assert_no_partial_pixels(&rested, w, &format!("recording at rest under a scale at {scale}x"));
      println!("ok: a recording re-made for a static scale holds whole strokes at {scale}x");

      // The nested scene: one rounding per box, on its absolute position.
      let mut nested = build_nested(stroke);
      let (n1, _) = frame(&mut nested, &platform, &ctx, scale);
      assert_no_partial_pixels(&n1, w, &format!("nested scene at {scale}x"));
      // The background's stroke starts where the holder's box does: 10.4
      // rounded, in device pixels. The nested fill starts at 10.7 rounded
      // (11 at 1x, where rounding the holder first gave 10), a stroke
      // width in from the edge or not: read on a row through its middle.
      let holder_left = (HOLDER_AT * scale).round() as u32;
      let nested_left = ((HOLDER_AT + NESTED_AT) * scale).round() as u32;
      let nested_right = ((HOLDER_AT + NESTED_AT + NESTED_SIZE) * scale).round() as u32;
      let middle = ((HOLDER_AT + NESTED_AT + NESTED_SIZE / 2.0) * scale) as u32;
      let columns = inked_columns(&n1, w, middle);
      assert_eq!(columns.first(), Some(&holder_left), "the background covers the holder's box at {scale}x");
      let fill: Vec<u32> =
        columns.iter().copied().filter(|&x| x >= holder_left + stroke_px && x < nested_right).collect();
      let fill_from = nested_left.max(holder_left + stroke_px);
      assert_eq!(
        fill,
        (fill_from..nested_right).collect::<Vec<_>>(),
        "the nested fill lands on its single-rounded pixels at {scale}x"
      );
      // With the rounding off for the holder's subtree the fractions show:
      // the override reaches the draw.
      nested.edit(HOLDER, |el| {
        el.pixel_snap_off = true;
        Damage::Paint
      });
      let (n2, _) = frame(&mut nested, &platform, &ctx, scale);
      assert!(has_partial_pixels(&n2), "pixelSnap off leaves the fractions at {scale}x");
      println!("ok: a nested box rounds once at {scale}x (holder at {holder_left}, child at {nested_left})");

      // The moving scene. A frame is the tracks' advance, then the paint.
      let mut moving = build_moving(stroke);
      let step = |tree: &mut RenderTree, now_ms: f64| {
        tree.set_transition_now(now_ms);
        tree.advance_transitions();
        frame(tree, &platform, &ctx, scale)
      };
      let (m0, s0) = step(&mut moving, 0.0);
      assert_eq!(snapshot_counts(&s0), (0, 1), "the snapshot is made at rest at {scale}x");
      assert_no_partial_pixels(&m0, w, &format!("moving scene at rest at {scale}x"));
      // A track starts above a snapshot made at rest: reused as it is, in
      // flight (drawn off the grid, where the motion puts it) and when the
      // track ends, back on the grid.
      assert!(moving.transition_write(MOVER, AnimProp::X, Some(AnimValue::Scalar(MOVE_TO))));
      let (_, started) = step(&mut moving, 10.0);
      assert_eq!(snapshot_counts(&started), (1, 0), "the start of a track keeps the snapshot at {scale}x");
      let (m1, flying) = step(&mut moving, 55.0);
      assert_eq!(snapshot_counts(&flying), (1, 0), "a running track keeps the snapshot at {scale}x");
      assert!(has_partial_pixels(&m1), "the snapshot moves unrounded under the track at {scale}x");
      let (m2, ended) = step(&mut moving, 200.0);
      assert_eq!(snapshot_counts(&ended), (1, 0), "the end of a track keeps the snapshot at {scale}x");
      assert_no_partial_pixels(&m2, w, &format!("moving scene settled at {scale}x"));
      // Its content changes while a second track runs: the snapshot is
      // re-made in flight, into the box it has cached (its layout size is
      // the same), so nothing is left to do when the track ends.
      assert!(moving.transition_write(MOVER, AnimProp::X, Some(AnimValue::Scalar(0.0))));
      step(&mut moving, 210.0);
      moving.apply_damage(MOVED_BORDER, Damage::Paint);
      let (_, remade) = step(&mut moving, 255.0);
      assert_eq!(snapshot_counts(&remade), (0, 1), "a content change re-makes the snapshot in flight at {scale}x");
      let (_, kept) = step(&mut moving, 265.0);
      assert_eq!(snapshot_counts(&kept), (1, 0), "it is kept while the track runs at {scale}x");
      let (m3, rested) = step(&mut moving, 400.0);
      assert_eq!(snapshot_counts(&rested), (1, 0), "and when the track ends at {scale}x");
      assert_eq!(m0, m3, "the snapshot rests where it started at {scale}x");
      // Its size changes while a third track runs: this snapshot is made
      // for its layout box, the box it has under the track, and re-made
      // once for the snapped box when the track ends.
      assert!(moving.transition_write(MOVER, AnimProp::X, Some(AnimValue::Scalar(MOVE_TO))));
      step(&mut moving, 410.0);
      for id in [MOVED_SNAPSHOT, MOVED_BORDER] {
        styled(&mut moving, id, |s| sized(s, MOVED_W - MOVED_SHRINK, MOVED_H));
      }
      let (_, resized) = step(&mut moving, 455.0);
      assert_eq!(snapshot_counts(&resized), (0, 1), "a resize re-makes the snapshot in flight at {scale}x");
      let (_, kept) = step(&mut moving, 465.0);
      assert_eq!(snapshot_counts(&kept), (1, 0), "it is kept while the track runs at {scale}x");
      // At rest it is re-made once if its snapped box takes other texels
      // than the box it was made for under the track, and kept otherwise.
      let resized_w = MOVED_W - MOVED_SHRINK;
      let other_texels = in_flight_texels(resized_w, scale) != rest_texels(MOVER_AT + MOVE_TO, resized_w, scale)
        || in_flight_texels(MOVED_H, scale) != rest_texels(MOVER_AT, MOVED_H, scale);
      let (m4, rested) = step(&mut moving, 600.0);
      let expected = if other_texels { (0, 1) } else { (1, 0) };
      assert_eq!(snapshot_counts(&rested), expected, "it is re-made at rest only for other texels at {scale}x");
      assert_no_partial_pixels(&m4, w, &format!("moving scene re-made at rest at {scale}x"));
      moving.apply_damage(MOVER, Damage::Compose);
      let (_, idle) = step(&mut moving, 610.0);
      assert_eq!(snapshot_counts(&idle), (1, 0), "and never again at {scale}x");
      println!("ok: a snapshot under a running track is kept, and re-made once when made in flight, at {scale}x");
    }
    println!("ok: axis-aligned boxes land on the device grid at 1x and 1.5x");
  });
}

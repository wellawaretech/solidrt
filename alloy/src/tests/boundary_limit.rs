// A snapshot boundary whose texture would pass the GPU's texture limit
// (boundary::snapshot_node): it paints as if it had no boundary, its
// content culled by the scroller it sits in, with no raster call, no cache
// and `snapshot_inline` set, and the warning latch set (one warning while
// the condition lasts); one that shrinks back under the limit rasterizes
// again; and one that a zoom takes over the limit leaves the walk's owed
// raster (boundary::RasterBudget) to the next candidate. A glass panel
// inside an over-limit snapshot, under a fading ancestor or in a fading
// snapshot, is handled as under a node with no boundary: its backdrop is
// emitted ahead of the fade (Element::snapshot_raster_root), from the frame
// after the one that found the limit. The contexts here
// answer the limits with the GLES 3.0 floor (GpuLimits::FLOOR, its rpc
// refused); one refuses every raster, and a thread behind its channel
// counts the raster calls the paint makes; the other answers every
// snapshot raster with a texture of no renderer.
use crate::gpu::GpuLimits;
use crate::raster::RasterCmd;
use crate::renderer::prelude::*;
use crate::renderer::{test_texture, DisplayListBuilder, ISize};
use crate::rendertree::composite::{apply_content_changes, paint_phase, PaintStats};
use crate::rendertree::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use taffy::prelude::*;
use taffy::style::Overflow;

const ROOT: u64 = 1;
const SCROLLER: u64 = 2;
const CONTENT: u64 = 3;
// The first row's id; the rows follow it.
const FIRST_ROW: u64 = 10;
const ROWS: u64 = 30;

const WINDOW_W: f32 = 400.0;
const WINDOW_H: f32 = 300.0;
const ROW_H: f32 = 100.0;
// The content's height: every row, past the floor's texture limit at
// scale 1; and a height under it, the rows past it overflowing.
const TALL: f32 = ROWS as f32 * ROW_H;
const SHORT: f32 = 1000.0;
// Where the scroller shows the content from: rows in the middle.
const SCROLL_Y: f32 = 1000.0;
// A second offset, for a frame that scrolls.
const SCROLL_Y_LATER: f32 = 1450.0;

// The zoom pair: a wide snapshot under the floor's limit at scale 1 and
// over it at ZOOM, and a small one after it in walk order; the container
// they sit in, and its scale.
const ZOOMED: u64 = 4;
const WIDE: u64 = 5;
const SMALL: u64 = 6;
const WIDE_W: f32 = 1500.0;
const PAIR_H: f32 = 100.0;
const SMALL_W: f32 = 100.0;
const ZOOM: f32 = 2.0;

// The glass scene: a fading view, the snapshot under it, past the limit,
// and a glass panel inside; the fade, the panel's size and its blur.
const FADER: u64 = 7;
const GLASSY: u64 = 8;
const PANEL: u64 = 9;
const FADE: f32 = 0.5;
const PANEL_W: f32 = 200.0;
const PANEL_H: f32 = 100.0;
const BLUR: f32 = 4.0;
// Frames the zoom gets to reach the snapshots' density at rest.
const SETTLE_FRAMES: u32 = 30;

// A context whose channel a thread drains: it counts the snapshot raster
// calls and drops every command, so each rpc is refused as by a raster
// thread that exited. The thread ends with the context.
fn counting() -> (crate::Context, Arc<AtomicUsize>) {
  let stats = Arc::new(crate::raster::RasterStats::new());
  let (tx, rx) = std::sync::mpsc::channel();
  let rasters = Arc::new(AtomicUsize::new(0));
  let seen = rasters.clone();
  std::thread::spawn(move || {
    for cmd in rx {
      use crate::raster::RasterCmd;
      if matches!(
        cmd,
        RasterCmd::RasterizeDl { .. } | RasterCmd::RasterizeDlInto { .. } | RasterCmd::RasterizeDlShaded { .. }
      ) {
        seen.fetch_add(1, Ordering::Relaxed);
      }
    }
  });
  (crate::Context::new(crate::raster::RasterSender::new(tx, stats.clone()), stats, None), rasters)
}

// A context whose stand-in raster thread answers every snapshot raster with
// a texture of no renderer of the asked size and refuses everything else
// (the limits rpc answers the floor). The thread ends with the context.
fn rastering() -> crate::Context {
  let stats = Arc::new(crate::raster::RasterStats::new());
  let (tx, rx) = std::sync::mpsc::channel::<RasterCmd>();
  std::thread::spawn(move || {
    let mut name = 0;
    for cmd in rx {
      match cmd {
        RasterCmd::RasterizeDl { width, height, reply, .. } => {
          name += 1;
          reply.send(Ok(test_texture(name, ISize::new(width as i64, height as i64)))).ok();
        }
        RasterCmd::RasterizeDlInto { reply, .. } => {
          reply.send(Ok(())).ok();
        }
        other => other.refuse("no raster thread in a lib test"),
      }
    }
  });
  crate::Context::new(crate::raster::RasterSender::new(tx, stats.clone()), stats, None)
}

fn size(tree: &mut RenderTree, id: u64, w: f32, h: f32) {
  let style = tree.node_mut(id).style_mut().expect("laid-out node");
  style.size = taffy::Size { width: length(w), height: length(h) };
}

// root(1, the window) > scroller(2, the window, clipped, scrolled to
// SCROLL_Y) > content(3, TALL, `boundary`) > ROWS rows of ROW_H.
fn scene(boundary: BoundaryMode) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, View::default().with_layout());
  tree.create_node(SCROLLER, View::default().with_layout());
  tree.create_node(CONTENT, View::default().with_layout());
  tree.insert_node(ROOT, SCROLLER, None).expect("insert");
  tree.insert_node(SCROLLER, CONTENT, None).expect("insert");
  for row in 0..ROWS {
    let id = FIRST_ROW + row;
    tree.create_node(id, Rectangle::default().with_layout());
    tree.insert_node(CONTENT, id, None).expect("insert");
    size(&mut tree, id, WINDOW_W, ROW_H);
    tree.node_mut(id).style_mut().expect("row").flex_shrink = 0.0;
  }
  tree.root = Some(ROOT);
  size(&mut tree, ROOT, WINDOW_W, WINDOW_H);
  size(&mut tree, SCROLLER, WINDOW_W, WINDOW_H);
  size(&mut tree, CONTENT, WINDOW_W, TALL);
  let scroller = tree.node_mut(SCROLLER).style_mut().expect("scroller");
  scroller.overflow = taffy::Point { x: Overflow::Hidden, y: Overflow::Hidden };
  scroller.flex_direction = FlexDirection::Column;
  let content = tree.node_mut(CONTENT).style_mut().expect("content");
  content.flex_shrink = 0.0;
  content.flex_direction = FlexDirection::Column;
  tree.node_mut(CONTENT).repaint_boundary = boundary;
  scroll(&mut tree, SCROLL_Y);
  tree
}

fn scroll(tree: &mut RenderTree, y: f32) {
  tree.edit(SCROLLER, |el| match &mut el.kind {
    ElementKind::View(v) => v.set_scroll_y(Some(y)),
    _ => unreachable!("the scroller is a view"),
  });
}

fn frame(tree: &mut RenderTree, platform: &PlatformContext, alloy: &crate::Context) -> PaintStats {
  apply_content_changes(tree, platform, alloy);
  paint_phase(&mut DisplayListBuilder::new(None), tree, platform, alloy)
}

fn platform() -> PlatformContext {
  let platform = PlatformContext::new(Vec::new());
  platform.set_window_size(WINDOW_W, WINDOW_H);
  platform
}

#[test]
fn a_snapshot_over_the_texture_limit_paints_as_if_it_had_no_boundary() {
  let platform = platform();
  let (alloy, rasters) = counting();
  assert_eq!(alloy.gpu_limits(), GpuLimits::FLOOR, "the refused rpc answers the floor");
  assert!(TALL as u32 > GpuLimits::FLOOR.max_texture_size, "the content passes the limit");
  // The reference: the same scene with no boundary.
  let mut plain = scene(BoundaryMode::None);
  let culled = frame(&mut plain, &platform, &alloy).nodes_painted;
  assert!(culled < ROWS as u32, "the scroller culls the rows it does not show: {culled}");
  let mut tree = scene(BoundaryMode::Snapshot);
  let painted = frame(&mut tree, &platform, &alloy).nodes_painted;
  assert_eq!(painted, culled, "the over-limit snapshot paints the nodes the cull lets through");
  assert_eq!(rasters.load(Ordering::Relaxed), 0, "no raster call");
  let content = tree.node(CONTENT);
  assert!(content.snapshot_drawn_inline(), "the tree record says it drew inline");
  assert!(content.snapshot_over_limit.get(), "warned, latched while the condition lasts");
  assert!(content.paint_cache.borrow().is_none(), "no cache");
  // A scroll paints it the same way again, with no raster either.
  scroll(&mut plain, SCROLL_Y_LATER);
  scroll(&mut tree, SCROLL_Y_LATER);
  let culled = frame(&mut plain, &platform, &alloy).nodes_painted;
  assert_eq!(frame(&mut tree, &platform, &alloy).nodes_painted, culled);
  assert_eq!(rasters.load(Ordering::Relaxed), 0, "no raster call after the scroll");
}

#[test]
fn a_snapshot_that_shrinks_under_the_limit_rasterizes_again() {
  let platform = platform();
  let (alloy, rasters) = counting();
  let mut tree = scene(BoundaryMode::Snapshot);
  frame(&mut tree, &platform, &alloy);
  assert_eq!(rasters.load(Ordering::Relaxed), 0);
  tree.edit(CONTENT, |el| {
    el.style_mut().expect("content").size.height = length(SHORT);
    Damage::Layout
  });
  let stats = frame(&mut tree, &platform, &alloy);
  assert_eq!(rasters.load(Ordering::Relaxed), 1, "the raster is attempted again");
  // The refused raster drew it inline, unculled: the whole subtree.
  assert_eq!(stats.nodes_painted, 3 + ROWS as u32);
  assert!(tree.node(CONTENT).snapshot_drawn_inline());
  assert!(!tree.node(CONTENT).snapshot_over_limit.get(), "under the limit, the latch is down");
}

// root(1, the window) > zoomed(4, a column, its origin at its corner) >
// wide(5) and small(6), both snapshot boundaries holding a rectangle.
fn zoom_pair() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, View::default().with_layout());
  tree.create_node(ZOOMED, View::default().with_layout());
  tree.insert_node(ROOT, ZOOMED, None).expect("insert");
  tree.root = Some(ROOT);
  size(&mut tree, ROOT, WINDOW_W, WINDOW_H);
  size(&mut tree, ZOOMED, WIDE_W, WINDOW_H);
  tree.node_mut(ZOOMED).style_mut().expect("zoomed").flex_direction = FlexDirection::Column;
  tree.edit(ZOOMED, |el| match &mut el.kind {
    ElementKind::View(v) => {
      v.set_origin_x(Some(OriginCoord::Px(0.0)));
      v.set_origin_y(Some(OriginCoord::Px(0.0)))
    }
    _ => unreachable!("the container is a view"),
  });
  for (id, w) in [(WIDE, WIDE_W), (SMALL, SMALL_W)] {
    let mut boundary = View::default().with_layout();
    boundary.repaint_boundary = BoundaryMode::Snapshot;
    tree.create_node(id, boundary);
    tree.insert_node(ZOOMED, id, None).expect("insert");
    size(&mut tree, id, w, PAIR_H);
    tree.node_mut(id).style_mut().expect("boundary").flex_shrink = 0.0;
    let fill = id * 10;
    tree.create_node(fill, Rectangle::default().with_layout());
    tree.insert_node(id, fill, None).expect("insert");
    size(&mut tree, fill, w, PAIR_H);
  }
  tree
}

fn cached_scale(tree: &RenderTree, id: u64) -> Option<f32> {
  match &*tree.node(id).paint_cache.borrow() {
    Some(PaintCache::Snapshot(snap)) => Some(snap.scale),
    _ => None,
  }
}

#[test]
fn a_candidate_a_zoom_takes_over_the_limit_leaves_the_walks_owed_raster_to_the_next() {
  let platform = platform();
  let alloy = rastering();
  let mut tree = zoom_pair();
  frame(&mut tree, &platform, &alloy);
  assert_eq!(cached_scale(&tree, WIDE), Some(1.0), "the wide snapshot rasters under the limit at scale 1");
  assert_eq!(cached_scale(&tree, SMALL), Some(1.0));
  // A zero budget: a walk with no grants rasters its first candidate only,
  // the walk's owed raster, and defers the rest.
  platform.set_snapshot_raster_budget(Some(Duration::ZERO));
  tree.edit(ZOOMED, |el| match &mut el.kind {
    ElementKind::View(v) => v.set_scale(Some(ZOOM)),
    _ => unreachable!("the container is a view"),
  });
  for _ in 0..SETTLE_FRAMES {
    let stats = frame(&mut tree, &platform, &alloy);
    if tree.node(WIDE).snapshot_over_limit.get() {
      // The wide one was the walk's first candidate and rastered nothing:
      // the owed raster went to the small one, which nothing deferred.
      assert_eq!(stats.snapshots_deferred, 0, "no snapshot deferred in the walk the wide one went over the limit");
      assert_eq!(cached_scale(&tree, SMALL), Some(ZOOM), "the small one rastered at the zoom");
      return;
    }
  }
  panic!("the wide snapshot never went over the limit under the zoom");
}

// root(1, the window) > fader(7) > glassy(8, TALL, `boundary`) > panel(9, a
// glass panel at the top); `faded` is the node whose opacity is FADE.
fn glass_scene(boundary: BoundaryMode, faded: u64) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, View::default().with_layout());
  tree.root = Some(ROOT);
  size(&mut tree, ROOT, WINDOW_W, WINDOW_H);
  let mut parent = ROOT;
  for (id, w, h) in [(FADER, WINDOW_W, TALL), (GLASSY, WINDOW_W, TALL), (PANEL, PANEL_W, PANEL_H)] {
    tree.create_node(id, View::default().with_layout());
    tree.insert_node(parent, id, None).expect("insert");
    size(&mut tree, id, w, h);
    tree.node_mut(id).style_mut().expect("laid out").flex_shrink = 0.0;
    parent = id;
  }
  tree.node_mut(GLASSY).repaint_boundary = boundary;
  tree.edit(PANEL, |el| match &mut el.kind {
    ElementKind::View(v) => v.set_backdrop_filter(Some(FilterState { blur: Some(BLUR), ..Default::default() })),
    _ => unreachable!("the panel is a view"),
  });
  tree.edit(faded, |el| match &mut el.kind {
    ElementKind::View(v) => v.set_opacity(Some(FADE)),
    _ => unreachable!("the faded node is a view"),
  });
  tree
}

// The glass pre-emitted at the second frame of `boundary`'s glass scene
// (the first finds the limit), and the backdrop_below answer above the
// snapshot then.
fn prepainted(boundary: BoundaryMode, faded: u64) -> (u32, bool) {
  let platform = platform();
  let (alloy, rasters) = counting();
  let mut tree = glass_scene(boundary, faded);
  frame(&mut tree, &platform, &alloy);
  let second = frame(&mut tree, &platform, &alloy);
  assert_eq!(rasters.load(Ordering::Relaxed), 0, "no raster call");
  (second.backdrops_prepainted, crate::rendertree::cull::backdrop_below(&tree, FADER))
}

#[test]
fn glass_in_an_over_limit_snapshot_under_a_fading_view_is_prepainted_as_with_no_boundary() {
  let plain = prepainted(BoundaryMode::None, FADER);
  assert_eq!(plain, (1, true), "the reference: the fade pre-emits the panel's backdrop");
  assert_eq!(prepainted(BoundaryMode::Snapshot, FADER), plain, "the over-limit snapshot is no backdrop root");
}

#[test]
fn glass_in_a_fading_over_limit_snapshot_is_prepainted_as_in_a_view_with_no_boundary() {
  let plain = prepainted(BoundaryMode::None, GLASSY).0;
  assert_eq!(plain, 1, "the reference: the fading view pre-emits the panel's backdrop");
  assert_eq!(prepainted(BoundaryMode::Snapshot, GLASSY).0, plain, "the over-limit snapshot fades as a view");
}

#[test]
fn glass_in_a_snapshot_under_the_limit_reads_its_raster() {
  // The contrast: a snapshot within the limit is a backdrop root, and its
  // panel is not pre-emitted.
  let platform = platform();
  let (alloy, _) = counting();
  let mut tree = glass_scene(BoundaryMode::Snapshot, FADER);
  tree.edit(GLASSY, |el| {
    el.style_mut().expect("glassy").size.height = length(SHORT);
    Damage::Layout
  });
  frame(&mut tree, &platform, &alloy);
  assert_eq!(frame(&mut tree, &platform, &alloy).backdrops_prepainted, 0);
}

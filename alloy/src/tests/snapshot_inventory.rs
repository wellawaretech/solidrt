// The snapshot boundaries' textures in the GPU inventory
// (RenderTree::snapshot_textures, GpuResources::add_snapshot_textures): a
// raster with no vended id is an entry of its own with no id, labelled
// `snapshot` with its node and its rgba8 bytes; one vended under an id
// marks the entry the raster thread adopted under it; a boundary shader's
// pass output and history are entries too, at the canvas size. The
// textures are handles with no GL behind them.
use crate::gpu::{GpuResources, GpuTextureInfo, SamplerState, SnapshotTextureInfo, SNAPSHOT_LABEL};
use crate::renderer::{ISize, Size};
use crate::rendertree::boundary::{ShadedCache, SnapshotCache};
use crate::rendertree::*;
use std::sync::Arc;
use std::time::Duration;

const ROOT: u64 = 1;
// A plain snapshot, a shaded one with history, and one vended under an id.
const PLAIN: u64 = 2;
const SHADED: u64 = 3;
const VENDED: u64 = 4;
// A texture the registry holds that is no snapshot's.
const ATLAS_ID: u64 = 99;

// The plain and vended boxes at scale 1, and the shaded box at SHADED_SCALE
// with SHADED_OUTSET logical px on every side.
const PLAIN_W: f32 = 40.0;
const PLAIN_H: f32 = 30.0;
const SHADED_W: f32 = 20.0;
const SHADED_H: f32 = 10.0;
const SHADED_SCALE: f32 = 2.0;
const SHADED_OUTSET: f32 = 2.0;
// The bytes of an rgba8 texel.
const RGBA8: usize = 4;

fn headless() -> crate::Context {
  let stats = Arc::new(crate::raster::RasterStats::new());
  let (tx, _rx) = std::sync::mpsc::channel();
  crate::Context::new(crate::raster::RasterSender::new(tx, stats.clone()), stats, None)
}

fn cache(name: u32, w: f32, h: f32, scale: f32, shaded: Option<ShadedCache>) -> PaintCache {
  let outset = shaded.as_ref().map_or(0.0, |sc| sc.outset);
  let side = |v: f32| ((v + 2.0 * outset) * scale).ceil() as i64;
  PaintCache::Snapshot(SnapshotCache {
    texture: crate::renderer::test_texture(name, ISize::new(side(w), side(h))),
    width: w,
    height: h,
    scale,
    valid: true,
    layout: Size::new(w, h),
    pixel_snap_off: false,
    rest_pending: false,
    cost: Duration::ZERO,
    held: false,
    shaded,
  })
}

fn snapshot_view(tree: &mut RenderTree, id: u64, paint: PaintCache) {
  tree.create_node(id, View::default().with_layout());
  tree.insert_node(ROOT, id, None).expect("insert");
  tree.node_mut(id).repaint_boundary = BoundaryMode::Snapshot;
  *tree.node(id).paint_cache.borrow_mut() = Some(paint);
}

// An entry as the raster thread lists a registered texture.
fn registered(id: u64, w: u32, h: u32, label: Option<&str>) -> GpuTextureInfo {
  GpuTextureInfo {
    id: Some(id),
    node: None,
    width: w,
    height: h,
    depth: 1,
    target: false,
    format: "rgba8",
    shape: "2d",
    sampler: SamplerState::default(),
    byte_length: w as usize * h as usize * RGBA8,
    label: label.map(str::to_string),
  }
}

#[test]
fn snapshot_textures_join_the_inventory_by_node() {
  let alloy = headless();
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, View::default().with_layout());
  tree.root = Some(ROOT);
  snapshot_view(&mut tree, PLAIN, cache(1, PLAIN_W, PLAIN_H, 1.0, None));
  let canvas = |v: f32| ((v + 2.0 * SHADED_OUTSET) * SHADED_SCALE).ceil() as u32;
  let (shaded_w, shaded_h) = (canvas(SHADED_W), canvas(SHADED_H));
  let texture = |name| crate::renderer::test_texture(name, ISize::new(shaded_w as i64, shaded_h as i64));
  let shaded = ShadedCache { output: texture(2), outset: SHADED_OUTSET, history: Some(texture(3)) };
  snapshot_view(&mut tree, SHADED, cache(4, SHADED_W, SHADED_H, SHADED_SCALE, Some(shaded)));
  snapshot_view(&mut tree, VENDED, cache(5, PLAIN_W, PLAIN_H, 1.0, None));
  // Asking for its id publishes the valid raster in the registry.
  let vended = tree.snapshot_texture(VENDED, &alloy).expect("a snapshot boundary vends an id");

  let snapshots = tree.snapshot_textures(&alloy);
  let (plain_w, plain_h) = (PLAIN_W as u32, PLAIN_H as u32);
  assert_eq!(
    snapshots,
    vec![
      SnapshotTextureInfo { node: PLAIN, id: None, width: plain_w, height: plain_h },
      SnapshotTextureInfo { node: SHADED, id: None, width: shaded_w, height: shaded_h },
      SnapshotTextureInfo { node: SHADED, id: None, width: shaded_w, height: shaded_h },
      SnapshotTextureInfo { node: SHADED, id: None, width: shaded_w, height: shaded_h },
      SnapshotTextureInfo { node: VENDED, id: Some(vended), width: 0, height: 0 },
    ]
  );

  // The raster thread's inventory: the vended raster adopted unlabelled,
  // beside a texture of the app's.
  let mut inventory = GpuResources {
    textures: vec![registered(vended, plain_w, plain_h, None), registered(ATLAS_ID, 1, 1, Some("text-atlas"))],
    ..GpuResources::default()
  };
  inventory.add_snapshot_textures(&snapshots);
  let textures = &inventory.textures;
  assert_eq!(textures.len(), 2 + 4, "the vended raster marked, four new entries");
  assert_eq!((textures[0].node, textures[0].label.as_deref()), (Some(VENDED), Some(SNAPSHOT_LABEL)));
  assert_eq!((textures[1].node, textures[1].label.as_deref()), (None, Some("text-atlas")));
  let plain = &textures[2];
  assert_eq!((plain.id, plain.node, plain.label.as_deref()), (None, Some(PLAIN), Some(SNAPSHOT_LABEL)));
  assert_eq!((plain.width, plain.height, plain.format), (plain_w, plain_h, "rgba8"));
  assert_eq!(plain.byte_length, plain_w as usize * plain_h as usize * RGBA8);
  for entry in &textures[3..] {
    assert_eq!((entry.id, entry.node, entry.width, entry.height), (None, Some(SHADED), shaded_w, shaded_h));
  }
}

#[test]
fn a_node_with_no_snapshot_lists_nothing() {
  let alloy = headless();
  let mut tree = RenderTree::new();
  tree.create_node(ROOT, View::default().with_layout());
  tree.root = Some(ROOT);
  assert!(tree.snapshot_textures(&alloy).is_empty());
}

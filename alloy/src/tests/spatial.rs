use crate::gpu::OrderView;
use crate::spatial::math;
use crate::spatial::DrawQueue::{Background, Cutout, Opaque, Transparent};
use crate::spatial::{
  compose, multiply, narrow, DrawOrder, DrawQueue, DrawSink, Mat4, Mat4f, QueryFilter, SinkWriter, Spatial,
  TextureSlotSink, ViewFeed, Volume, WeightsSlotSink, IDENTITY,
};

const Q: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
const ONE: [f64; 3] = [1.0, 1.0, 1.0];

// The recording SinkWriter: one owned variant per trait method, so the
// tests assert on flush output by equality.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Write {
  Params { target: u64, draw: u64, model: Mat4f, normal: Option<Mat4f> },
  Count { target: u64, draw: u64, count: u32 },
  Fade { target: u64, draw: u64, fade: [f32; 2] },
  Order { target: u64, order: Vec<u64> },
  Shift { target: u64, draws: Vec<u64>, delta: [f32; 3] },
  OrderView { target: u64, draw: u64, clip: [f32; 16] },
  Shared { target: u64, name: String, values: Vec<f32> },
  Instances { buffer: u64, first: u32, values: Vec<f32> },
  Boxes { buffer: u64, boxes: Vec<f32> },
  Texture { texture: u64, values: Vec<f32> },
  Param { target: u64, draw: Option<u64>, name: String, value: f32 },
}

/// Records every write it is handed; a write on a resource id listed in
/// `dead` is recorded too, but reported as not landed (the resource is
/// gone), the way the context's writer reports a destroyed target.
#[derive(Default)]
struct Recorder {
  writes: Vec<Write>,
  dead: Vec<u64>,
  /// Targets whose ORDER-DIRECTION writes alone do not land - the entry
  /// lost its instance order while the rest of the sink still works.
  dead_directions: Vec<u64>,
}

impl Recorder {
  fn landed(&self, resource: u64) -> bool {
    !self.dead.contains(&resource)
  }
}

impl SinkWriter for Recorder {
  fn write_emitter(
    &mut self,
    _voice: u64,
    _output: &crate::spatial::EmitterOutput,
    _ramp: crate::spatial::EmitterRamp,
  ) -> bool {
    true
  }
  fn write_params(&mut self, target: u64, draw: u64, model: &Mat4f, normal: Option<&Mat4f>, side: Option<f32>) -> bool {
    self.writes.push(Write::Params { target, draw, model: *model, normal: normal.copied() });
    // The clamp side rides the params write; recorded as its own scalar
    // param, the name the entry takes it by.
    if let Some(value) = side {
      self.writes.push(Write::Param { target, draw: Some(draw), name: "uClampSide".to_string(), value });
    }
    self.landed(target)
  }
  fn write_count(&mut self, target: u64, draw: u64, count: u32) -> bool {
    self.writes.push(Write::Count { target, draw, count });
    self.landed(target)
  }
  fn write_fade(&mut self, target: u64, draw: u64, fade: [f32; 2]) -> bool {
    self.writes.push(Write::Fade { target, draw, fade });
    self.landed(target)
  }
  fn write_order(&mut self, target: u64, order: &[u64]) -> bool {
    self.writes.push(Write::Order { target, order: order.to_vec() });
    self.landed(target)
  }
  fn shift_params(&mut self, target: u64, draws: &[u64], delta: [f32; 3]) -> bool {
    self.writes.push(Write::Shift { target, draws: draws.to_vec(), delta });
    self.landed(target)
  }
  fn write_view(&mut self, target: u64, draw: u64, clip: [f32; 16]) -> bool {
    self.writes.push(Write::OrderView { target, draw, clip });
    self.landed(target) && !self.dead_directions.contains(&target)
  }
  fn write_shared(&mut self, target: u64, name: &str, values: &[f32]) -> bool {
    self.writes.push(Write::Shared { target, name: name.to_string(), values: values.to_vec() });
    self.landed(target)
  }
  fn write_param(&mut self, target: u64, draw: Option<u64>, name: &str, value: f32) -> bool {
    self.writes.push(Write::Param { target, draw, name: name.to_string(), value });
    self.landed(target)
  }

  fn write_instances(&mut self, buffer: u64, lo: u32, hi: u32, values: &[f32], boxes: Option<&[f32]>) -> bool {
    // Record the range slice under `first`, matching the plain write path,
    // and the cull boxes whole after it.
    self.writes.push(Write::Instances { buffer, first: lo, values: values[lo as usize..hi as usize].to_vec() });
    if let Some(boxes) = boxes {
      self.writes.push(Write::Boxes { buffer, boxes: boxes.to_vec() });
    }
    self.landed(buffer)
  }
  fn write_texture(&mut self, texture: u64, values: &[f32]) -> bool {
    self.writes.push(Write::Texture { texture, values: values.to_vec() });
    self.landed(texture)
  }
}

fn sink(draw: u64) -> DrawSink {
  DrawSink {
    target: 1,
    draw,
    normal: false,
    count: 1,
    fade: false,
    side: false,
    params: true,
    order: DrawOrder::default(),
    view_feed: None,
  }
}

pub(super) fn flush(s: &mut Spatial) -> Vec<Write> {
  let mut out = Recorder::default();
  s.flush(&mut out);
  out.writes
}

/// A flush whose writes on the `dead` resource ids do not land.
fn flush_dead(s: &mut Spatial, dead: &[u64]) -> Vec<Write> {
  let mut out = Recorder { dead: dead.to_vec(), ..Recorder::default() };
  s.flush(&mut out);
  out.writes
}

/// A recorded uModel widened back to the arena's f64, for assertions
/// against `compose`/`multiply` of representable values.
fn model(w: &Write) -> [f64; 16] {
  match w {
    Write::Params { model, .. } => model.map(|v| v as f64),
    other => panic!("expected params, got {other:?}"),
  }
}

#[test]
fn first_flush_switches_entry_on_and_writes_world() {
  let mut s = Spatial::new();
  let root = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  let child = s.create([0.0, 2.0, 0.0], Q, [2.0, 2.0, 2.0], true);
  s.set_parent(child, Some(root)).expect("parent");
  s.bind_sink(child, sink(7)).expect("sink");
  let writes = flush(&mut s);
  assert_eq!(writes.len(), 2);
  assert_eq!(writes[0], Write::Count { target: 1, draw: 7, count: 1 });
  let expected = multiply(compose([1.0, 0.0, 0.0], Q, ONE), compose([0.0, 2.0, 0.0], Q, [2.0, 2.0, 2.0]));
  assert_eq!(model(&writes[1]), expected);
  assert_eq!(model(&writes[1])[12..15], [1.0, 2.0, 0.0]);
  assert!(flush(&mut s).is_empty(), "a clean tree writes nothing");
}

#[test]
fn moving_a_node_writes_only_its_subtree() {
  let mut s = Spatial::new();
  let root = s.create([0.0; 3], Q, ONE, true);
  let a = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  let b = s.create([2.0, 0.0, 0.0], Q, ONE, true);
  let a_child = s.create([0.0, 1.0, 0.0], Q, ONE, true);
  s.set_parent(a, Some(root)).expect("parent");
  s.set_parent(b, Some(root)).expect("parent");
  s.set_parent(a_child, Some(a)).expect("parent");
  for (n, d) in [(a, 1), (b, 2), (a_child, 3)] {
    s.bind_sink(n, sink(d)).expect("sink");
  }
  flush(&mut s);
  s.set_transform(a, [5.0, 0.0, 0.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  let draws: Vec<u64> = writes
    .iter()
    .map(|w| match w {
      Write::Params { draw, .. } => *draw,
      Write::Count { draw, .. } => *draw,
      other => panic!("no slot or record sinks here, got {other:?}"),
    })
    .collect();
  assert_eq!(draws, vec![1, 3], "sibling b untouched");
  assert_eq!(model(&writes[1])[12..15], [5.0, 1.0, 0.0]);
}

#[test]
fn hiding_flips_counts_and_unhide_rewrites_params() {
  let mut s = Spatial::new();
  let root = s.create([0.0; 3], Q, ONE, true);
  let m = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(m, Some(root)).expect("parent");
  s.bind_sink(
    m,
    DrawSink {
      target: 1,
      draw: 9,
      normal: false,
      count: 4,
      fade: false,
      side: false,
      params: true,
      order: DrawOrder::default(),
      view_feed: None,
    },
  )
  .expect("sink");
  flush(&mut s);
  s.set_visible(root, false).expect("hide");
  assert_eq!(flush(&mut s), vec![Write::Count { target: 1, draw: 9, count: 0 }]);
  assert!(!s.shown(m).expect("alive"));
  // Moved while hidden: no write now, a params write on unhide.
  s.set_transform(m, [3.0, 0.0, 0.0], Q, ONE).expect("move");
  assert!(flush(&mut s).is_empty());
  s.set_visible(root, true).expect("show");
  let writes = flush(&mut s);
  assert_eq!(writes[0], Write::Count { target: 1, draw: 9, count: 4 });
  assert_eq!(model(&writes[1])[12], 3.0);
}

#[test]
fn sinks_are_per_target_and_one_move_feeds_them_all() {
  let mut s = Spatial::new();
  let m = s.create([0.0; 3], Q, ONE, true);
  s.bind_sink(
    m,
    DrawSink {
      target: 1,
      draw: 7,
      normal: false,
      count: 1,
      fade: false,
      side: false,
      params: true,
      order: DrawOrder::default(),
      view_feed: None,
    },
  )
  .expect("sink");
  s.bind_sink(
    m,
    DrawSink {
      target: 2,
      draw: 8,
      normal: true,
      count: 1,
      fade: false,
      side: false,
      params: true,
      order: DrawOrder::default(),
      view_feed: None,
    },
  )
  .expect("sink");
  let writes = flush(&mut s);
  assert_eq!(writes.len(), 4, "count + params per sink: {writes:?}");
  assert_eq!(writes[0], Write::Count { target: 1, draw: 7, count: 1 });
  assert_eq!(writes[2], Write::Count { target: 2, draw: 8, count: 1 });
  // Rebinding on a target replaces that sink; the other stays (and, the
  // node being re-queued, gets a params rewrite - the reparent rule).
  s.bind_sink(
    m,
    DrawSink {
      target: 1,
      draw: 9,
      normal: false,
      count: 1,
      fade: false,
      side: false,
      params: true,
      order: DrawOrder::default(),
      view_feed: None,
    },
  )
  .expect("rebind");
  let writes = flush(&mut s);
  assert!(writes.contains(&Write::Count { target: 1, draw: 9, count: 1 }));
  assert!(writes.contains(&Write::Params { target: 1, draw: 9, model: narrow(&IDENTITY), normal: None }));
  assert!(!writes.iter().any(|w| matches!(w, Write::Count { target: 2, .. })));
  // One move, one params write per sink; uNormal only where asked.
  s.set_transform(m, [2.0, 0.0, 0.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  assert_eq!(writes.len(), 2);
  assert_eq!(model(&writes[0])[12], 2.0);
  assert_eq!(model(&writes[1])[12], 2.0);
  assert!(writes.iter().any(|w| matches!(w, Write::Params { target: 1, draw: 9, normal: None, .. })));
  assert!(writes.iter().any(|w| matches!(w, Write::Params { target: 2, draw: 8, normal: Some(_), .. })));
  // The count write fans out to every entry that is on.
  let mut out = Recorder::default();
  assert!(s.set_sink_count(m, 5, &mut out).expect("count"));
  assert_eq!(out.writes.len(), 2);
  assert!(out.writes.contains(&Write::Count { target: 1, draw: 9, count: 5 }));
  assert!(out.writes.contains(&Write::Count { target: 2, draw: 8, count: 5 }));
  // Unbinding one target leaves the other; hiding then writes one count.
  s.unbind_sink(m, Some(1)).expect("unbind");
  flush(&mut s);
  s.set_visible(m, false).expect("hide");
  assert_eq!(flush(&mut s), vec![Write::Count { target: 2, draw: 8, count: 0 }]);
  s.unbind_sink(m, None).expect("unbind all");
  assert!(s.set_sink_count(m, 1, &mut out).is_err());
}

#[test]
fn slot_sinks_are_per_target_and_name() {
  let mut s = Spatial::new();
  let a = s.create([0.0; 3], Q, ONE, true);
  let sink = |target: u64, name: &str| SharedSlotSink {
    target,
    name: name.to_string(),
    len: 3,
    index: 0,
    projection: Projection::Direction([0.0, -1.0, 0.0]),
  };
  s.bind_shared_slot(a, sink(1, "uLightDir")).expect("bind");
  s.bind_shared_slot(a, sink(2, "uLightDir")).expect("bind");
  let writes = flush(&mut s);
  assert_eq!(writes.len(), 2, "one array per target: {writes:?}");
  // Rebinding on target 1 replaces (no leaked group); unbinding target 2
  // zeroes only its array.
  s.bind_shared_slot(a, sink(1, "uLightDir")).expect("rebind");
  s.unbind_shared_slot(a, Some(2)).expect("unbind");
  let writes = flush(&mut s);
  assert!(writes.contains(&Write::Shared { target: 2, name: "uLightDir".to_string(), values: vec![0.0; 3] }));
  assert!(writes.contains(&Write::Shared { target: 1, name: "uLightDir".to_string(), values: vec![0.0, -1.0, 0.0] }));
  assert!(flush(&mut s).is_empty());
}

#[test]
fn one_node_feeds_direction_and_position_of_one_target() {
  let mut s = Spatial::new();
  let a = s.create([2.0, 3.0, 4.0], Q, ONE, true);
  let dir = SharedSlotSink {
    target: 1,
    name: "uLightDir".to_string(),
    len: 3,
    index: 0,
    projection: Projection::Direction([0.0, -1.0, 0.0]),
  };
  let pos =
    SharedSlotSink { target: 1, name: "uLightPos".to_string(), len: 3, index: 0, projection: Projection::Position };
  // A second bind on the same target but another param ADDS (the spot
  // light shape); each array gets its own write.
  s.bind_shared_slot(a, dir).expect("bind dir");
  s.bind_shared_slot(a, pos.clone()).expect("bind pos");
  let writes = flush(&mut s);
  assert!(writes.contains(&Write::Shared { target: 1, name: "uLightDir".to_string(), values: vec![0.0, -1.0, 0.0] }));
  assert!(writes.contains(&Write::Shared { target: 1, name: "uLightPos".to_string(), values: vec![2.0, 3.0, 4.0] }));
  // The position slot follows a move; the direction (rotation-only) does
  // not re-send.
  s.set_transform(a, [5.0, 6.0, 7.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  assert_eq!(writes, vec![Write::Shared { target: 1, name: "uLightPos".to_string(), values: vec![5.0, 6.0, 7.0] }]);
  // Rebinding the position param alone replaces it and leaves the
  // direction sink standing.
  s.bind_shared_slot(a, pos).expect("rebind pos");
  flush(&mut s);
  s.unbind_shared_slot(a, Some(1)).expect("unbind all on target");
  let writes = flush(&mut s);
  assert!(writes.contains(&Write::Shared { target: 1, name: "uLightDir".to_string(), values: vec![0.0; 3] }));
  assert!(writes.contains(&Write::Shared { target: 1, name: "uLightPos".to_string(), values: vec![0.0; 3] }));
}

#[test]
fn world_reads_through_pending_writes() {
  let mut s = Spatial::new();
  let root = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  let m = s.create([0.0, 1.0, 0.0], Q, ONE, true);
  s.set_parent(m, Some(root)).expect("parent");
  assert_eq!(s.world(m).expect("world")[12..15], [1.0, 1.0, 0.0]);
  flush(&mut s);
  s.set_transform(root, [10.0, 0.0, 0.0], Q, ONE).expect("move");
  assert_eq!(s.world(m).expect("world")[12..15], [10.0, 1.0, 0.0]);
  // The read cleared nothing: the flush still sees the move.
  s.bind_sink(m, sink(1)).expect("sink");
  assert_eq!(model(&flush(&mut s)[1])[12..15], [10.0, 1.0, 0.0]);
}

#[test]
fn destroyed_ids_never_resolve_and_children_become_roots() {
  let mut s = Spatial::new();
  let p = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  let c = s.create([0.0, 1.0, 0.0], Q, ONE, true);
  s.set_parent(c, Some(p)).expect("parent");
  flush(&mut s);
  s.destroy(p).expect("destroy");
  assert!(s.world(p).is_err());
  let reused = s.create([0.0; 3], Q, ONE, true);
  assert_ne!(reused, p);
  flush(&mut s);
  assert_eq!(s.world(c).expect("world"), compose([0.0, 1.0, 0.0], Q, ONE));
  assert_eq!(s.world(reused).expect("world"), IDENTITY);
}

#[test]
fn reparent_rejects_cycles() {
  let mut s = Spatial::new();
  let a = s.create([0.0; 3], Q, ONE, true);
  let b = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(b, Some(a)).expect("parent");
  assert!(s.set_parent(a, Some(b)).is_err());
}

// --- stage 2: index and picking ---

use crate::spatial::{ray_box_distance, ray_shape, NodeId, Shape, BVH_MIN_TRIANGLES};

fn quad_shape(uvs: bool) -> Shape {
  // Unit quad in the xy plane at z = 0, two triangles.
  Shape {
    positions: vec![-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 1.0, 1.0, 0.0, -1.0, 1.0, 0.0],
    uvs: uvs.then(|| vec![0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]),
    indices: vec![0, 1, 2, 0, 2, 3],
  }
}

#[test]
fn ray_box_distance_edge_cases() {
  let b = [-1.0, -1.0, -1.0, 1.0, 1.0, 1.0];
  assert_eq!(ray_box_distance([0.0; 3], [1.0, 0.0, 0.0], &b), Some(0.0), "inside box hits at 0");
  assert_eq!(ray_box_distance([5.0, 0.0, 0.0], [1.0, 0.0, 0.0], &b), None, "box behind ray misses");
  assert!(ray_box_distance([0.0, 0.0, -5.0], [0.0, 0.0, 1.0], &b).is_some(), "axis-parallel ray hits");
  assert_eq!(ray_box_distance([0.0, 2.0, -5.0], [0.0, 0.0, 1.0], &b), None, "parallel outside slab misses");
  let flat = [-1.0, 0.0, -1.0, 1.0, 0.0, 1.0];
  assert_eq!(ray_box_distance([0.0, 5.0, 0.0], [0.0, -1.0, 0.0], &flat), Some(5.0), "flat box hits at 5");
}

#[test]
fn box_hits_sorted_and_hidden_skipped() {
  let mut s = Spatial::new();
  let root = s.create([0.0; 3], Q, ONE, true);
  let near = s.create([0.0, 0.0, -2.0], Q, ONE, true);
  let far = s.create([0.0, 0.0, -6.0], Q, [2.0, 2.0, 2.0], true);
  let aside = s.create([5.0, 0.0, -4.0], Q, ONE, true);
  for n in [near, far, aside] {
    s.set_parent(n, Some(root)).expect("parent");
    s.set_bounds(n, Some([-0.5, -0.5, -0.5, 0.5, 0.5, 0.5])).expect("bounds");
  }
  flush(&mut s);
  let hits = s.raycast([0.0, 0.0, 0.0], [0.0, 0.0, -2.0], &QueryFilter::default()).expect("raycast");
  assert_eq!(hits.iter().map(|h| h.node).collect::<Vec<_>>(), vec![near, far]);
  assert!((hits[0].distance - 1.5).abs() < 1e-5);
  // The far box is scaled 2x: its near face sits at -6 + 1 = -5.
  assert!((hits[1].distance - 5.0).abs() < 1e-5);
  assert_eq!(hits[0].face, None);
  assert!((hits[0].normal[2] - 1.0).abs() < 1e-5, "a box hit carries the struck face's normal, facing the ray");
  s.set_visible(near, false).expect("hide");
  flush(&mut s);
  let hits = s.raycast([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("raycast");
  assert_eq!(hits.iter().map(|h| h.node).collect::<Vec<_>>(), vec![far]);
  s.set_bounds(far, None).expect("clear");
  flush(&mut s);
  assert!(s.raycast([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("raycast").is_empty());
}

#[test]
fn box_overlap_is_exact_for_rotated_rects_and_skips_hidden() {
  let mut s = Spatial::new();
  let half = std::f64::consts::FRAC_PI_4 / 2.0;
  let q45 = [0.0, 0.0, half.sin(), half.cos()];
  let flat = [-0.5, -0.5, 0.0, 0.5, 0.5, 0.0];
  let spun = s.create([0.0; 3], q45, ONE, true);
  let off = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  let hidden = s.create([10.0, 0.0, 0.0], Q, ONE, false);
  for n in [spun, off, hidden] {
    s.set_bounds(n, Some(flat)).expect("bounds");
  }
  flush(&mut s);
  // A world-axis box query, the 2d marquee's form.
  let query = |b: [f64; 6]| Volume::Box {
    center: [(b[0] + b[3]) / 2.0, (b[1] + b[4]) / 2.0, (b[2] + b[5]) / 2.0],
    half: [(b[3] - b[0]) / 2.0, (b[4] - b[1]) / 2.0, (b[5] - b[2]) / 2.0],
    rotation: Q,
  };
  let ids = |hits: Vec<crate::spatial::Overlap>| {
    let mut out: Vec<u64> = hits.into_iter().map(|h| h.node).collect();
    out.sort_unstable();
    out
  };
  let mut expect = vec![spun, off];
  expect.sort_unstable();
  assert_eq!(
    ids(s.overlap(&query([-1.0, -1.0, -1.0, 11.0, 1.0, 1.0]), &QueryFilter::default()).expect("overlap")),
    expect,
    "hidden nodes never report"
  );
  // Inside the rotated square's world AABB but outside the square itself
  // (the 45-degree diamond ends at |x| + |y| = sqrt(0.5)): the separating
  // axes make the test exact, never AABB-conservative.
  assert!(s.overlap(&query([0.55, 0.55, -1.0, 0.8, 0.8, 1.0]), &QueryFilter::default()).expect("overlap").is_empty());
  // A point query is the degenerate box, same edge.
  assert_eq!(
    ids(s.overlap(&query([0.6, 0.0, 0.0, 0.6, 0.0, 0.0]), &QueryFilter::default()).expect("overlap")),
    vec![spun]
  );
  assert!(s.overlap(&query([0.6, 0.6, 0.0, 0.6, 0.6, 0.0]), &QueryFilter::default()).expect("overlap").is_empty());
  // Moves land at the flush, like raycast.
  s.set_transform(off, [20.0, 0.0, 0.0], Q, ONE).expect("move");
  assert_eq!(
    ids(s.overlap(&query([9.0, -1.0, -1.0, 11.0, 1.0, 1.0]), &QueryFilter::default()).expect("overlap")),
    vec![off],
    "pre-flush query sees the old pose"
  );
  flush(&mut s);
  assert!(s.overlap(&query([9.0, -1.0, -1.0, 11.0, 1.0, 1.0]), &QueryFilter::default()).expect("overlap").is_empty());
  assert_eq!(
    ids(s.overlap(&query([19.0, -1.0, -1.0, 21.0, 1.0, 1.0]), &QueryFilter::default()).expect("overlap")),
    vec![off]
  );
}

#[test]
fn triangle_hit_carries_face_uv_and_normal() {
  let mut s = Spatial::new();
  let n = s.create([0.0, 0.0, -3.0], Q, [2.0, 2.0, 2.0], true);
  let shape = s.create_shape(quad_shape(true)).expect("shape");
  s.set_bounds(n, Some([-1.0, -1.0, 0.0, 1.0, 1.0, 0.0])).expect("bounds");
  s.set_shape(n, Some(shape)).expect("shape");
  flush(&mut s);
  // Through the upper-left quadrant: world (-1, 1) is local (-0.5, 0.5)
  // after the 2x scale; that is the second triangle (0, 2, 3).
  let hits = s.raycast([-1.0, 1.0, 0.0], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("raycast");
  assert_eq!(hits.len(), 1);
  let h = &hits[0];
  assert!((h.distance - 3.0).abs() < 1e-5);
  assert_eq!(h.face, Some(1));
  let uv = h.uv.expect("uv");
  assert!((uv[0] - 0.25).abs() < 1e-5 && (uv[1] - 0.75).abs() < 1e-5, "uv {uv:?}");
  assert_eq!(h.normal, [0.0, 0.0, 1.0], "normal faces the ray");
  // Outside the quad: the triangle test says miss.
  assert!(s.raycast([2.5, 2.5, 0.0], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("raycast").is_empty());
  // From behind, the normal flips to face the ray.
  let back = s.raycast([0.0, 0.0, -6.0], [0.0, 0.0, 1.0], &QueryFilter::default()).expect("raycast");
  assert_eq!(back[0].normal, [0.0, 0.0, -1.0]);
  s.destroy_shape(shape).expect("destroy");
  assert!(s.set_shape(n, Some(shape)).is_err());
  // A node whose shape is gone falls back to its box.
  assert_eq!(s.raycast([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("raycast")[0].face, None);
}

// A heightfield over x/z, `side` cells square, two triangles per cell:
// vertex heights vary so faces are not coplanar, UVs span 0..1.
pub(super) fn grid_shape(side: usize) -> Shape {
  let verts = side + 1;
  let mut positions = Vec::with_capacity(verts * verts * 3);
  let mut uvs = Vec::with_capacity(verts * verts * 2);
  for z in 0..verts {
    for x in 0..verts {
      let h = ((x * 3 + z * 5) % 7) as f32 * 0.1;
      positions.extend_from_slice(&[x as f32, h, z as f32]);
      uvs.extend_from_slice(&[x as f32 / side as f32, z as f32 / side as f32]);
    }
  }
  let mut indices = Vec::with_capacity(side * side * 6);
  for z in 0..side {
    for x in 0..side {
      let a = (z * verts + x) as u32;
      let b = a + 1;
      let c = a + verts as u32;
      let d = c + 1;
      indices.extend_from_slice(&[a, b, c, b, d, c]);
    }
  }
  Shape { positions, uvs: Some(uvs), indices }
}

#[test]
fn shape_bvh_matches_the_linear_oracle() {
  // A heightfield well over the indexing threshold: the first ray builds
  // the shape's triangle BVH, and every later hit must match the
  // brute-force path exactly.
  let side = 24;
  let shape = grid_shape(side);
  assert!(shape.indices.len() / 3 >= BVH_MIN_TRIANGLES * 2, "the grid must be big enough to index");
  let oracle = grid_shape(side);
  let mut s = Spatial::new();
  let n = s.create([0.0; 3], Q, ONE, true);
  let sid = s.create_shape(shape).expect("shape");
  s.set_bounds(n, Some([0.0, 0.0, 0.0, side as f64, 1.0, side as f64])).expect("bounds");
  s.set_shape(n, Some(sid)).expect("set shape");
  flush(&mut s);
  let mut state: u32 = 99;
  let mut rand = move || {
    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
    (state >> 8) as f64 / (1u32 << 24) as f64
  };
  let mut hit_count = 0;
  for _ in 0..200 {
    let o = [rand() * (side as f64 + 4.0) - 2.0, 5.0, rand() * (side as f64 + 4.0) - 2.0];
    // Near-vertical rays land in triangle interiors (an exact edge is
    // measure-zero), so face ids compare exactly.
    let d = [rand() * 0.2 - 0.1, -1.0, rand() * 0.2 - 0.1];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let dn = [d[0] / len, d[1] / len, d[2] / len];
    let got = s.raycast(o, d, &QueryFilter::default()).expect("raycast");
    match ray_shape(&oracle, o, dn) {
      Some((t, face, uv, _)) => {
        hit_count += 1;
        assert_eq!(got.len(), 1, "one hit for a ray the oracle hits");
        let h = &got[0];
        assert!((h.distance - t).abs() < 1e-3, "distance {} vs oracle {t}", h.distance);
        assert_eq!(h.face, Some(face));
        let (gu, wu) = (h.uv.expect("uv"), uv.expect("oracle uv"));
        assert!((gu[0] - wu[0]).abs() < 1e-3 && (gu[1] - wu[1]).abs() < 1e-3, "uv {gu:?} vs {wu:?}");
        let normal = h.normal;
        assert!(normal[1] > 0.0, "a downward ray sees the up-facing side");
      }
      None => assert!(got.is_empty(), "the index must not invent hits"),
    }
  }
  assert!(hit_count > 100, "the sweep must mostly hit the grid ({hit_count} of 200)");
}

#[test]
fn shape_slots_rebuild_their_index_on_reuse() {
  let mut s = Spatial::new();
  let n = s.create([0.0; 3], Q, ONE, true);
  let big = s.create_shape(grid_shape(12)).expect("shape");
  s.set_bounds(n, Some([0.0, 0.0, 0.0, 12.0, 1.0, 12.0])).expect("bounds");
  s.set_shape(n, Some(big)).expect("set shape");
  flush(&mut s);
  assert!(
    !s.raycast([6.0, 5.0, 6.0], [0.0, -1.0, 0.0], &QueryFilter::default()).expect("raycast").is_empty(),
    "the first ray builds the index and hits"
  );
  // Destroying frees the slot; the next create reuses it, and a stale
  // index from the old geometry must not survive into the new shape.
  s.set_shape(n, None).expect("clear shape");
  s.destroy_shape(big).expect("destroy");
  let mut moved = grid_shape(12);
  for p in moved.positions.chunks_exact_mut(3) {
    p[0] += 20.0;
  }
  let again = s.create_shape(moved).expect("reused slot");
  s.set_bounds(n, Some([20.0, 0.0, 0.0, 32.0, 1.0, 12.0])).expect("bounds 2");
  s.set_shape(n, Some(again)).expect("set shape 2");
  flush(&mut s);
  assert!(
    s.raycast([6.0, 5.0, 6.0], [0.0, -1.0, 0.0], &QueryFilter::default()).expect("raycast").is_empty(),
    "the old geometry is gone"
  );
  assert!(
    !s.raycast([26.0, 5.0, 6.0], [0.0, -1.0, 0.0], &QueryFilter::default()).expect("raycast").is_empty(),
    "the reused slot indexes the new shape"
  );
}

#[test]
fn identical_centroids_still_split_and_hit() {
  // Coincident quads, every centroid equal: the worst case for a median
  // split. The build must terminate (the median splits by count) and the
  // ray still reports the shared plane.
  let mut positions = Vec::new();
  let mut indices = Vec::new();
  for k in 0..BVH_MIN_TRIANGLES as u32 {
    let b = k * 4;
    positions.extend_from_slice(&[-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 1.0, 1.0, 0.0, -1.0, 1.0, 0.0]);
    indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
  }
  let mut s = Spatial::new();
  let n = s.create([0.0, 0.0, -3.0], Q, ONE, true);
  let sid = s.create_shape(Shape { positions, uvs: None, indices }).expect("shape");
  s.set_bounds(n, Some([-1.0, -1.0, 0.0, 1.0, 1.0, 0.0])).expect("bounds");
  s.set_shape(n, Some(sid)).expect("set shape");
  flush(&mut s);
  let hits = s.raycast([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("raycast");
  assert_eq!(hits.len(), 1);
  assert!((hits[0].distance - 3.0).abs() < 1e-5);
  assert!(hits[0].face.is_some());
}

#[test]
fn index_matches_linear_oracle() {
  // Deterministic LCG; boxes scattered, some moved, some removed, then
  // random rays against a brute-force oracle over the tight boxes.
  let mut state: u32 = 12345;
  let mut rand = move || {
    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
    (state >> 8) as f64 / (1u32 << 24) as f64
  };
  let mut s = Spatial::new();
  let mut nodes: Vec<(NodeId, [f64; 3], [f64; 3])> = Vec::new();
  for _ in 0..200 {
    let p = [rand() * 40.0 - 20.0, rand() * 40.0 - 20.0, rand() * 40.0 - 20.0];
    let n = s.create(p, Q, ONE, true);
    let e = [rand() + 0.1, rand() + 0.1, rand() + 0.1];
    s.set_bounds(n, Some([-e[0], -e[1], -e[2], e[0], e[1], e[2]])).expect("bounds");
    nodes.push((n, p, e));
  }
  flush(&mut s);
  for k in 0..60 {
    let p = [rand() * 40.0 - 20.0, rand() * 40.0 - 20.0, rand() * 40.0 - 20.0];
    s.set_transform(nodes[k * 3].0, p, Q, ONE).expect("move");
    nodes[k * 3].1 = p;
  }
  for k in 0..20 {
    s.destroy(nodes[k * 7 + 1].0).expect("destroy");
    nodes[k * 7 + 1].2 = [0.0; 3];
  }
  flush(&mut s);
  for _ in 0..100 {
    let o = [rand() * 60.0 - 30.0, rand() * 60.0 - 30.0, rand() * 60.0 - 30.0];
    let d = [rand() - 0.5, rand() - 0.5, rand() - 0.5];
    let got: Vec<NodeId> =
      s.raycast(o, d, &QueryFilter::default()).expect("raycast").into_iter().map(|h| h.node).collect();
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let dn = [d[0] / len, d[1] / len, d[2] / len];
    let mut want: Vec<(f64, NodeId)> = nodes
      .iter()
      .filter(|(_, _, e)| e[0] > 0.0)
      .filter_map(|(n, p, e)| {
        let b = [p[0] - e[0], p[1] - e[1], p[2] - e[2], p[0] + e[0], p[1] + e[1], p[2] + e[2]];
        ray_box_distance(o, dn, &b).map(|t| (t, *n))
      })
      .collect();
    want.sort_by(|a, b| a.0.partial_cmp(&b.0).expect("ordered"));
    let want: Vec<NodeId> = want.into_iter().map(|(_, n)| n).collect();
    assert_eq!(got, want);
  }
}

#[test]
fn ordered_insertion_stays_shallow() {
  // A grid inserted row by row is the adversarial order for an SAH tree
  // without rotations (it degenerates into chains hundreds deep); the
  // rotations must keep it near log2(n).
  let mut s = Spatial::new();
  let side = 55;
  for i in 0..side * side {
    let x = (i % side) as f64;
    let z = (i / side) as f64;
    let n = s.create([x, 0.0, z], Q, ONE, true);
    s.set_bounds(n, Some([-0.3, -0.3, -0.3, 0.3, 0.3, 0.3])).expect("bounds");
  }
  flush(&mut s);
  let depth = s.index_depth();
  assert!(depth <= 40, "grid of {} leaves built a tree {depth} deep", side * side);
}

use crate::spatial::{Projection, SharedSlotSink};

#[test]
fn shared_slots_follow_rotation_zero_on_unbind_and_drop_their_group() {
  let mut s = Spatial::new();
  let root = s.create([0.0; 3], Q, ONE, true);
  let a = s.create([0.0; 3], Q, ONE, true);
  let b = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(a, Some(root)).expect("parent");
  s.set_parent(b, Some(root)).expect("parent");
  let sink = |index: u32, v: [f64; 3]| SharedSlotSink {
    target: 9,
    name: "uLightDir".to_string(),
    len: 6,
    index,
    projection: Projection::Direction(v),
  };
  // The scaled local vector normalizes away; slot 1 starts as zeros.
  s.bind_shared_slot(a, sink(0, [0.0, -2.0, 0.0])).expect("bind");
  let writes = flush(&mut s);
  assert_eq!(
    writes,
    vec![Write::Shared { target: 9, name: "uLightDir".to_string(), values: vec![0.0, -1.0, 0.0, 0.0, 0.0, 0.0] }]
  );
  // Rotating an ANCESTOR re-emits with the rotated direction: 90 degrees
  // about z carries -y to +x. An unrelated move re-emits nothing.
  let half = (0.5f64).sqrt();
  s.set_transform(root, [0.0; 3], [0.0, 0.0, half, half], ONE).expect("rotate");
  let writes = flush(&mut s);
  let Write::Shared { values, .. } = &writes[0] else { panic!("expected shared write") };
  assert!((values[0] - 1.0).abs() < 1e-5 && values[1].abs() < 1e-5, "rotated slot {values:?}");
  s.set_transform(b, [5.0, 0.0, 0.0], [0.0, 0.0, half, half], ONE).expect("move");
  assert!(flush(&mut s).is_empty(), "translation changes no direction");
  // A second sink shares the group; slot len mismatch is rejected.
  s.bind_shared_slot(b, sink(1, [0.0, 0.0, 1.0])).expect("bind");
  assert!(s.bind_shared_slot(b, SharedSlotSink { len: 9, ..sink(1, [0.0, 0.0, 1.0]) }).is_err());
  flush(&mut s);
  // Unbind zeroes the slot; destroying the last holder emits the final
  // zeroed array and drops the group (no further writes).
  s.unbind_shared_slot(b, None).expect("unbind");
  let writes = flush(&mut s);
  let Write::Shared { values, .. } = &writes[0] else { panic!("expected shared write") };
  assert_eq!(values[3..6], [0.0, 0.0, 0.0]);
  s.destroy(a).expect("destroy");
  let writes = flush(&mut s);
  assert_eq!(writes, vec![Write::Shared { target: 9, name: "uLightDir".to_string(), values: vec![0.0; 6] }]);
  assert!(flush(&mut s).is_empty());
}

use crate::spatial::{InstanceProjection, InstanceRecordSink};

fn record(buffer: u64, index: u32) -> Option<InstanceRecordSink> {
  Some(InstanceRecordSink { buffer, index, twin: None, projection: InstanceProjection::Pose2D })
}

#[test]
fn pose_records_decompose_world_and_preserve_mirroring() {
  let mut s = Spatial::new();
  let root = s.create([10.0, 20.0, 0.0], Q, ONE, true);
  let child = s.create([0.0; 3], [0.0, 0.0, (0.5f64).sqrt(), (0.5f64).sqrt()], [2.0, 3.0, 1.0], true);
  s.set_parent(child, Some(root)).expect("parent");
  // A ceiling makes the node clamp, so its record carries the side.
  s.set_screen_clamp(child, 0.0, 100.0).expect("ceiling");
  s.set_instance_record(child, record(4, 0), None).expect("bind");
  let writes = flush(&mut s);
  assert_eq!(writes.len(), 1);
  let Write::Instances { buffer: 4, first: 0, values } = &writes[0] else { panic!("expected instances") };
  assert!((values[0] - 10.0).abs() < 1e-5 && (values[1] - 20.0).abs() < 1e-5, "translation {values:?}");
  assert!((values[2] - std::f32::consts::FRAC_PI_2).abs() < 1e-5, "angle {values:?}");
  assert!((values[3] - 2.0).abs() < 1e-5 && (values[4] - 3.0).abs() < 1e-5, "scale {values:?}");
  assert_eq!(values.len(), 7);
  assert!(values[5].abs() < 1e-6, "no shear, no skew {values:?}");
  assert!((values[6] - 2.0).abs() < 1e-5, "the clamp side, its own smaller side {values:?}");
  // A mirroring matrix keeps positive sx and carries the flip in sy.
  s.set_transform(child, [0.0; 3], Q, [-2.0, 3.0, 1.0]).expect("mirror");
  let writes = flush(&mut s);
  let Write::Instances { values, .. } = &writes[0] else { panic!("expected instances") };
  assert!((values[2] - std::f32::consts::PI).abs() < 1e-5, "mirror angle {values:?}");
  assert!((values[3] - 2.0).abs() < 1e-5 && (values[4] + 3.0).abs() < 1e-5, "mirror scale {values:?}");
  assert!(values[5].abs() < 1e-6, "a mirror is no shear {values:?}");
  assert!((values[6] - 2.0).abs() < 1e-5, "a mirror keeps the side {values:?}");
}

/// A record with a twin slot: both slots take the pose and the box, a rebind
/// moves them, and a hidden or destroyed node leaves none of them drawn.
#[test]
fn a_twin_slot_takes_the_record_of_its_node() {
  const STRIDE: usize = 7;
  let twin = |index, twin| InstanceRecordSink { twin: Some(twin), ..record(4, index).expect("a sink") };
  let mut s = Spatial::new();
  s.set_instance_boxes(4, true);
  let node = s.create([10.0, 20.0, 0.0], Q, [2.0, 3.0, 1.0], true);
  s.set_bounds(node, Some([-0.5, -0.5, 0.0, 0.5, 0.5, 0.0])).expect("bounds");
  assert!(s.set_instance_record(node, Some(twin(1, 1)), None).is_err(), "one slot twice");
  s.set_instance_record(node, Some(twin(2, 0)), None).expect("bind");
  assert_eq!(s.records_extent(4), Some(3 * STRIDE), "the higher slot fits");
  // What the slots hold after a flush, the hidden record as None.
  let mut held = [0.0f32; 3 * STRIDE];
  let mut drawn = |s: &mut Spatial| {
    let mut boxed = Vec::new();
    for write in flush(s) {
      match write {
        Write::Instances { buffer: 4, first, values } => {
          held[first as usize..first as usize + values.len()].copy_from_slice(&values)
        }
        Write::Boxes { buffer: 4, boxes } => boxed = boxes,
        _ => panic!("expected instances"),
      }
    }
    // A slot that draws has the node's cull box, another the empty one.
    let floats = boxed.len() / (held.len() / STRIDE);
    for (record, cell) in held.chunks(STRIDE).zip(boxed.chunks(floats)) {
      assert_eq!(cell[0] <= cell[3], record[3] != 0.0, "{cell:?}");
    }
    held.chunks(STRIDE).map(|r| (r[3] != 0.0).then(|| (r[0], r[1], r[3], r[4]))).collect::<Vec<_>>()
  };
  let pose = Some((10.0, 20.0, 2.0, 3.0));
  assert_eq!(drawn(&mut s), [pose, None, pose]);
  // The slots of a rebind may overlap the ones it leaves.
  s.set_instance_record(node, Some(twin(1, 2)), None).expect("rebind");
  assert_eq!(drawn(&mut s), [None, pose, pose]);
  s.set_transform(node, [11.0, 20.0, 0.0], Q, [2.0, 3.0, 1.0]).expect("move");
  let moved = Some((11.0, 20.0, 2.0, 3.0));
  assert_eq!(drawn(&mut s), [None, moved, moved]);
  s.set_visible(node, false).expect("hide");
  assert_eq!(drawn(&mut s), [None, None, None]);
  s.set_visible(node, true).expect("show");
  assert_eq!(drawn(&mut s), [None, moved, moved]);
  s.destroy(node).expect("destroy");
  assert_eq!(drawn(&mut s), [None, None, None]);
}

/// The plane 2x2 a Pose2D record rebuilds: [m0, m1, m4, m5].
fn pose_columns(r: &[f32]) -> [f64; 4] {
  let (angle, sx, sy, skew) = (r[2] as f64, r[3] as f64, r[4] as f64, r[5] as f64);
  [sx * angle.cos(), sx * angle.sin(), -sy * (angle + skew).sin(), sy * (angle + skew).cos()]
}

#[test]
fn pose_records_carry_the_shear_of_a_per_axis_parent() {
  // A child turned 30 degrees under a parent scaled [2, 1], then [-2, 1]:
  // its world 2x2 is a parallelogram the record rebuilds exactly.
  let half = std::f64::consts::PI / 12.0;
  let turn = [0.0, 0.0, half.sin(), half.cos()];
  for parent_scale in [[2.0, 1.0, 1.0], [-2.0, 1.0, 1.0]] {
    let mut s = Spatial::new();
    let parent = s.create([5.0, 7.0, 0.0], Q, parent_scale, true);
    let child = s.create([1.0, 2.0, 0.0], turn, [3.0, 4.0, 1.0], true);
    s.set_parent(child, Some(parent)).expect("parent");
    s.set_instance_record(child, record(4, 0), None).expect("bind");
    let writes = flush(&mut s);
    let Write::Instances { values, .. } = &writes[0] else { panic!("expected instances") };
    let world = s.world(child).expect("world");
    let rebuilt = pose_columns(values);
    for (k, want) in [world[0], world[1], world[4], world[5]].into_iter().enumerate() {
      assert!((rebuilt[k] - want).abs() < 1e-4, "{parent_scale:?}: column float {k}: {} vs {want}", rebuilt[k]);
    }
    let skew = values[5] as f64;
    assert!(skew.abs() > 1e-3, "{parent_scale:?}: a sheared frame has a skew {values:?}");
    assert!(skew.abs() < std::f64::consts::FRAC_PI_2, "{parent_scale:?}: the skew lies in (-pi/2, pi/2) {values:?}");
    assert!((values[0] - world[12] as f32).abs() < 1e-4 && (values[1] - world[13] as f32).abs() < 1e-4);
    // The mirror's sign sits on sy.
    let mirrored = world[0] * world[5] - world[1] * world[4] < 0.0;
    assert_eq!(values[4] < 0.0, mirrored, "{parent_scale:?}: {values:?}");
  }
}

#[test]
fn a_pose_with_no_area_stages_the_empty_box() {
  use crate::gpu::CellBox;
  // A turned child under a parent scaled [0, 1]: both of its axes keep a
  // length, yet its 2x2 is singular, so the slot draws nothing and no
  // view submits it.
  let mut s = Spatial::new();
  s.set_instance_boxes(4, true);
  let parent = s.create([0.0; 3], Q, [0.0, 1.0, 1.0], true);
  let half = std::f64::consts::PI / 12.0;
  let child = s.create([0.0; 3], [0.0, 0.0, half.sin(), half.cos()], [4.0, 2.0, 1.0], true);
  s.set_parent(child, Some(parent)).expect("parent");
  s.set_bounds(child, Some([-0.5, -0.5, -0.5, 0.5, 0.5, 0.5])).expect("bounds");
  s.set_instance_record(child, record(4, 0), None).expect("bind");
  let boxes = boxes_written(&flush(&mut s));
  assert!(CellBox::read(&boxes[0], 0).is_empty());
}

#[test]
fn pose_records_batch_into_one_coalesced_write() {
  let mut s = Spatial::new();
  let a = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  let b = s.create([2.0, 0.0, 0.0], Q, ONE, true);
  s.set_instance_record(a, record(4, 0), None).expect("bind");
  s.set_instance_record(b, record(4, 3), None).expect("bind");
  // Both slots dirty: ONE write spanning them, unbound slots 1-2 zeros.
  let writes = flush(&mut s);
  assert_eq!(writes.len(), 1);
  let Write::Instances { buffer: 4, first: 0, values } = &writes[0] else { panic!("expected instances") };
  assert_eq!(values.len(), 28);
  assert_eq!(values[0..7], [1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
  assert_eq!(values[7..21], [0.0; 14]);
  assert_eq!(values[21..28], [2.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
  // Only b moves: the write shrinks to its slot.
  s.set_transform(b, [5.0, 6.0, 0.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  assert_eq!(writes, vec![Write::Instances { buffer: 4, first: 21, values: vec![5.0, 6.0, 0.0, 1.0, 1.0, 0.0, 0.0] }]);
  // A write landing on the identical pose publishes nothing.
  s.set_transform(b, [5.0, 6.0, 0.0], Q, ONE).expect("rewrite");
  assert!(flush(&mut s).is_empty());
}

#[test]
fn hidden_record_slots_zero_and_the_group_drops_with_its_last_sink() {
  let mut s = Spatial::new();
  let a = s.create([1.0, 2.0, 0.0], Q, ONE, true);
  s.set_instance_record(a, record(4, 0), None).expect("bind");
  flush(&mut s);
  // Hiding zeroes the slot (zero scale collapses the instance).
  s.set_visible(a, false).expect("hide");
  let writes = flush(&mut s);
  assert_eq!(writes, vec![Write::Instances { buffer: 4, first: 0, values: vec![0.0; 7] }]);
  // Unhiding rewrites the pose even though the matrix never changed.
  s.set_visible(a, true).expect("show");
  let writes = flush(&mut s);
  assert_eq!(writes, vec![Write::Instances { buffer: 4, first: 0, values: vec![1.0, 2.0, 0.0, 1.0, 1.0, 0.0, 0.0] }]);
  // Unbinding zeroes and drops the group with the final write: a later
  // move of the node publishes nothing.
  s.set_instance_record(a, None, None).expect("unbind");
  let writes = flush(&mut s);
  assert_eq!(writes, vec![Write::Instances { buffer: 4, first: 0, values: vec![0.0; 7] }]);
  s.set_transform(a, [9.0, 9.0, 0.0], Q, ONE).expect("move");
  assert!(flush(&mut s).is_empty());
}

#[test]
fn retargeting_records_republishes_whole_to_the_new_buffer() {
  let mut s = Spatial::new();
  let a = s.create([1.0, 2.0, 0.0], Q, ONE, true);
  let b = s.create([3.0, 4.0, 0.0], Q, ONE, true);
  s.set_instance_record(a, record(4, 0), None).expect("bind");
  s.set_instance_record(b, record(4, 1), None).expect("bind");
  flush(&mut s);
  assert_eq!(s.records_extent(4), Some(14));
  assert_eq!(s.records_extent(9), None);
  // The growth swap: everything republishes into the new buffer at the
  // next flush, slots unchanged, even though no node moved.
  s.retarget_records(4, 9).expect("retarget");
  assert_eq!(s.records_extent(9), Some(14));
  let writes = flush(&mut s);
  assert_eq!(
    writes,
    vec![Write::Instances {
      buffer: 9,
      first: 0,
      values: vec![1.0, 2.0, 0.0, 1.0, 1.0, 0.0, 0.0, 3.0, 4.0, 0.0, 1.0, 1.0, 0.0, 0.0]
    }]
  );
  // Later writes follow the sinks to the new buffer; the old id is inert
  // and free for an unrelated fresh group.
  s.set_transform(b, [5.0, 6.0, 0.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  assert_eq!(writes, vec![Write::Instances { buffer: 9, first: 7, values: vec![5.0, 6.0, 0.0, 1.0, 1.0, 0.0, 0.0] }]);
  let c = s.create([7.0, 0.0, 0.0], Q, ONE, true);
  s.set_instance_record(c, record(4, 0), None).expect("rebind old id");
  let writes = flush(&mut s);
  assert_eq!(writes, vec![Write::Instances { buffer: 4, first: 0, values: vec![7.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0] }]);
  // Errors: no records on the source; a destination already carrying some.
  let err = s.retarget_records(77, 9).expect_err("empty source must error");
  assert!(err.contains("no instance records"), "{err}");
  let err = s.retarget_records(4, 9).expect_err("occupied destination must error");
  assert!(err.contains("already carries"), "{err}");
}

fn matrix(buffer: u64, index: u32) -> Option<InstanceRecordSink> {
  Some(InstanceRecordSink { buffer, index, twin: None, projection: InstanceProjection::Matrix })
}

#[test]
fn matrix_records_are_anchor_relative_and_hide_to_zero_scale() {
  let mut s = Spatial::new();
  // The anchor (a mesh) placed and scaled, the instance under it.
  let mesh = s.create([10.0, 0.0, 0.0], Q, [2.0, 2.0, 2.0], true);
  let inst = s.create([1.0, 2.0, 3.0], Q, ONE, true);
  s.set_parent(inst, Some(mesh)).expect("parent");
  s.set_instance_record(inst, matrix(4, 0), Some(mesh)).expect("bind");
  let writes = flush(&mut s);
  assert_eq!(writes.len(), 1);
  let Write::Instances { buffer: 4, first: 0, values } = &writes[0] else { panic!("expected instances") };
  // Relative to the anchor the record is the instance's own placement.
  let mut placement = [0.0f32; 16];
  placement[0] = 1.0;
  placement[5] = 1.0;
  placement[10] = 1.0;
  placement[12] = 1.0;
  placement[13] = 2.0;
  placement[14] = 3.0;
  placement[15] = 1.0;
  assert_eq!(values.as_slice(), &placement);
  // Moving the anchor restages every slot under it but changes no
  // relative record: nothing publishes.
  s.set_transform(mesh, [20.0, 5.0, 0.0], Q, [2.0, 2.0, 2.0]).expect("move anchor");
  assert!(flush(&mut s).is_empty());
  // Hiding stages the zero-scale matrix with w kept at 1; showing restores.
  s.set_visible(inst, false).expect("hide");
  let mut hidden = [0.0f32; 16];
  hidden[15] = 1.0;
  assert_eq!(flush(&mut s), vec![Write::Instances { buffer: 4, first: 0, values: hidden.to_vec() }]);
  s.set_visible(inst, true).expect("show");
  assert_eq!(flush(&mut s), vec![Write::Instances { buffer: 4, first: 0, values: placement.to_vec() }]);
  // Without an anchor the record is the world matrix: the parent's scale
  // and offset fold in.
  let free = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(free, Some(mesh)).expect("parent");
  s.set_instance_record(free, matrix(7, 0), None).expect("bind world");
  let writes = flush(&mut s);
  let Write::Instances { buffer: 7, first: 0, values } = &writes[0] else { panic!("expected instances") };
  assert_eq!(values[0], 2.0, "x column carries the scale {values:?}");
  assert_eq!(values[12..15], [22.0, 5.0, 0.0], "translation {values:?}");
}

#[test]
fn records_on_one_buffer_share_projection_and_anchor() {
  let mut s = Spatial::new();
  let anchor = s.create([0.0; 3], Q, ONE, true);
  let a = s.create([0.0; 3], Q, ONE, true);
  let b = s.create([0.0; 3], Q, ONE, true);
  s.set_instance_record(a, matrix(4, 0), Some(anchor)).expect("bind");
  let err =
    s.set_instance_record(b, record(4, 1), Some(anchor)).expect_err("a pose record on a matrix buffer must error");
  assert!(err.contains("Matrix"), "{err}");
  let err = s.set_instance_record(b, matrix(4, 1), None).expect_err("another anchor must error");
  assert!(err.contains("anchored"), "{err}");
  // A gap between bound slots publishes as a hidden matrix, never as raw
  // zeros (w must stay 1).
  s.set_instance_record(b, matrix(4, 2), Some(anchor)).expect("bind");
  let writes = flush(&mut s);
  let Write::Instances { buffer: 4, first: 0, values } = &writes[0] else { panic!("expected instances") };
  assert_eq!(values.len(), 48);
  assert_eq!(values[16..31], [0.0; 15]);
  assert_eq!(values[31], 1.0);
}

#[test]
fn destroying_a_bound_node_zeroes_its_slot() {
  let mut s = Spatial::new();
  let a = s.create([1.0, 2.0, 0.0], Q, ONE, true);
  let b = s.create([3.0, 4.0, 0.0], Q, ONE, true);
  s.set_instance_record(a, record(4, 0), None).expect("bind");
  s.set_instance_record(b, record(4, 1), None).expect("bind");
  flush(&mut s);
  s.destroy(a).expect("destroy");
  let writes = flush(&mut s);
  assert_eq!(writes, vec![Write::Instances { buffer: 4, first: 0, values: vec![0.0; 7] }]);
  // The surviving sink keeps the group alive.
  s.set_transform(b, [7.0, 8.0, 0.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  assert_eq!(writes, vec![Write::Instances { buffer: 4, first: 7, values: vec![7.0, 8.0, 0.0, 1.0, 1.0, 0.0, 0.0] }]);
}

// --- Texture slots (matrix palettes) ---

/// A recorded palette widened back to f64, like `model`.
fn palette(w: &Write) -> (u64, Vec<f64>) {
  match w {
    Write::Texture { texture, values } => (*texture, values.iter().map(|&v| v as f64).collect()),
    other => panic!("expected a texture write, got {other:?}"),
  }
}

fn assert_rows_eq(got: &[f64], want: &[f64]) {
  assert_eq!(got.len(), want.len(), "palette length");
  for (i, (g, w)) in got.iter().zip(want).enumerate() {
    assert!((g - w).abs() < 1e-5, "palette float {i}: {g} vs {w}");
  }
}

/// A translation as a post matrix (column-major, translation in 12..15).
fn post(x: f64, y: f64, z: f64) -> Mat4 {
  compose([x, y, z], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0])
}

#[test]
fn texture_slots_stage_world_times_post_and_publish_whole() {
  let mut s = Spatial::new();
  let a = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  let b = s.create([0.0, 2.0, 0.0], Q, [2.0, 2.0, 2.0], true);
  s.bind_texture_slot(a, TextureSlotSink { texture: 5, row: 0, post: post(0.5, 0.0, 0.0) }, None).expect("bind");
  s.bind_texture_slot(b, TextureSlotSink { texture: 5, row: 1, post: IDENTITY }, None).expect("bind");
  let writes = flush(&mut s);
  assert_eq!(writes.len(), 1, "one write per texture per flush: {writes:?}");
  let (texture, values) = palette(&writes[0]);
  assert_eq!(texture, 5);
  let mut want = Vec::new();
  want.extend_from_slice(&multiply(compose([1.0, 0.0, 0.0], Q, ONE), post(0.5, 0.0, 0.0)));
  want.extend_from_slice(&compose([0.0, 2.0, 0.0], Q, [2.0, 2.0, 2.0]));
  assert_rows_eq(&values, &want);
  assert!(flush(&mut s).is_empty(), "a clean palette publishes nothing");
}

#[test]
fn moving_one_node_republishes_with_only_its_row_changed() {
  let mut s = Spatial::new();
  let a = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  let b = s.create([2.0, 0.0, 0.0], Q, ONE, true);
  s.bind_texture_slot(a, TextureSlotSink { texture: 5, row: 0, post: IDENTITY }, None).expect("bind");
  s.bind_texture_slot(b, TextureSlotSink { texture: 5, row: 1, post: IDENTITY }, None).expect("bind");
  let (_, before) = palette(&flush(&mut s)[0]);
  s.set_transform(b, [9.0, 0.0, 0.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  assert_eq!(writes.len(), 1);
  let (_, after) = palette(&writes[0]);
  assert_eq!(after[..16], before[..16], "row 0 untouched");
  assert_eq!(after[16 + 12], 9.0, "row 1 moved");
}

#[test]
fn anchored_rows_are_anchor_local() {
  let mut s = Spatial::new();
  // Model root somewhere in the world; a joint chain under it. The
  // published rows must be MODEL-local (independent of the root's own
  // placement), post-multiplied by the inverse bind stand-in.
  let root = s.create([10.0, 0.0, 0.0], Q, [2.0, 2.0, 2.0], true);
  let joint = s.create([0.0, 3.0, 0.0], Q, ONE, true);
  s.set_parent(joint, Some(root)).expect("parent");
  let bind = post(-1.0, 0.0, 0.0);
  s.bind_texture_slot(joint, TextureSlotSink { texture: 8, row: 0, post: bind }, Some(root)).expect("bind");
  let (_, values) = palette(&flush(&mut s)[0]);
  let want = multiply(compose([0.0, 3.0, 0.0], Q, ONE), bind);
  assert_rows_eq(&values, &want);
  // Moving the ANCHOR restages the subtree; the anchor-local rows come
  // out unchanged (the palette is relative), so nothing publishes.
  s.set_transform(root, [0.0, 5.0, 0.0], Q, ONE).expect("move root");
  let writes = flush(&mut s);
  assert!(writes.is_empty(), "anchor move leaves the relative palette alone: {writes:?}");
  // Moving the joint changes the model-local row.
  s.set_transform(joint, [0.0, 4.0, 0.0], Q, ONE).expect("move joint");
  let (_, values) = palette(&flush(&mut s)[0]);
  let want = multiply(compose([0.0, 4.0, 0.0], Q, ONE), bind);
  assert_rows_eq(&values, &want);
}

#[test]
fn one_anchor_per_texture_and_rebind_replaces() {
  let mut s = Spatial::new();
  let root = s.create([0.0; 3], Q, ONE, true);
  let a = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  let b = s.create([2.0, 0.0, 0.0], Q, ONE, true);
  // The anchor must be an ancestor of the bound node: a root beside it
  // is refused before any group state changes.
  let err = s
    .bind_texture_slot(a, TextureSlotSink { texture: 5, row: 0, post: IDENTITY }, Some(root))
    .expect_err("a node beside its anchor must error");
  assert!(err.contains("not under"), "{err}");
  s.set_parent(a, Some(root)).expect("parent a");
  s.bind_texture_slot(a, TextureSlotSink { texture: 5, row: 0, post: IDENTITY }, Some(root)).expect("bind");
  let err = s
    .bind_texture_slot(b, TextureSlotSink { texture: 5, row: 1, post: IDENTITY }, None)
    .expect_err("anchor mismatch must error");
  assert!(err.contains("anchored"), "{err}");
  // Re-binding the same node on the same texture replaces its slot (the
  // one-slot-per-texture rule), so the group's refs stay balanced.
  s.bind_texture_slot(a, TextureSlotSink { texture: 5, row: 1, post: IDENTITY }, Some(root)).expect("rebind");
  flush(&mut s);
  s.unbind_texture_slot(a, Some(5)).expect("unbind");
  // The group died with its last claim: an anchorless bind now succeeds.
  s.bind_texture_slot(b, TextureSlotSink { texture: 5, row: 0, post: IDENTITY }, None).expect("fresh group");
  let (_, values) = palette(&flush(&mut s)[0]);
  assert_eq!(values[12], 2.0);
}

#[test]
fn unbind_and_destroy_stop_publishing() {
  let mut s = Spatial::new();
  let a = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  s.bind_texture_slot(a, TextureSlotSink { texture: 5, row: 0, post: IDENTITY }, None).expect("bind");
  flush(&mut s);
  s.unbind_texture_slot(a, None).expect("unbind");
  s.set_transform(a, [7.0, 0.0, 0.0], Q, ONE).expect("move");
  assert!(flush(&mut s).is_empty(), "an unbound node stages nothing");
  s.bind_texture_slot(a, TextureSlotSink { texture: 5, row: 0, post: IDENTITY }, None).expect("rebind");
  flush(&mut s);
  s.destroy(a).expect("destroy");
  assert!(flush(&mut s).is_empty(), "a destroyed node's group is reaped without a write");
}

#[test]
fn hidden_nodes_keep_their_palette_rows_fresh() {
  let mut s = Spatial::new();
  let root = s.create([0.0; 3], Q, ONE, true);
  let joint = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(joint, Some(root)).expect("parent");
  s.bind_texture_slot(joint, TextureSlotSink { texture: 5, row: 0, post: IDENTITY }, None).expect("bind");
  flush(&mut s);
  s.set_visible(root, false).expect("hide");
  flush(&mut s);
  // A move while hidden still publishes: visibility is the mesh entry's
  // business, the palette feeds whatever draws it.
  s.set_transform(joint, [4.0, 0.0, 0.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  assert_eq!(writes.len(), 1, "{writes:?}");
  let (_, values) = palette(&writes[0]);
  assert_eq!(values[12], 4.0);
}

#[test]
fn a_draw_sink_whose_write_does_not_land_is_released() {
  let mut s = Spatial::new();
  let a = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  s.bind_sink(a, sink(7)).expect("sink");
  // Target 1 is gone: the first flush attempts one write, and stops there.
  let writes = flush_dead(&mut s, &[1]);
  assert_eq!(writes, vec![Write::Count { target: 1, draw: 7, count: 1 }]);
  // Then the binding is gone with it: a move writes nothing more.
  s.set_transform(a, [2.0, 0.0, 0.0], Q, ONE).expect("move");
  assert!(flush_dead(&mut s, &[1]).is_empty(), "a released sink never writes again");
  assert!(s.unbind_sink(a, Some(1)).is_ok(), "releasing is not an error for the consumer");
}

#[test]
fn a_params_free_sink_takes_no_placement_over_a_sibling_bind_or_unbind() {
  // A culled layer's frame node: one params-free entry per view, bound for
  // its visibility switch and its view feed. A view coming or going is a
  // bind or unbind of a sibling sink on the node, which queues it; the
  // existing entry must not be written over that (each placement marks its
  // target's content dirty, a full render of the view).
  let mut s = Spatial::new();
  let frame = s.create([0.0; 3], Q, ONE, true);
  s.bind_sink(frame, DrawSink { params: false, ..sink(1) }).expect("sink");
  assert_eq!(flush(&mut s), vec![Write::Count { target: 1, draw: 1, count: 1 }], "the switch alone, no params");
  // A second view binds on its own target: nothing goes to the first.
  s.bind_sink(frame, DrawSink { target: 2, params: false, ..sink(2) }).expect("sink");
  assert_eq!(flush(&mut s), vec![Write::Count { target: 2, draw: 2, count: 1 }]);
  // It goes again, and comes and goes inside one flush: still nothing.
  s.unbind_sink(frame, Some(2)).expect("unbind");
  assert!(flush(&mut s).is_empty(), "an unbind writes nothing to the sinks that stay");
  s.bind_sink(frame, DrawSink { target: 3, params: false, ..sink(3) }).expect("sink");
  s.unbind_sink(frame, Some(3)).expect("unbind");
  assert!(flush(&mut s).is_empty());
  // A sibling that does take params is written on its bind; the
  // params-free sink still is not.
  s.bind_sink(frame, DrawSink { target: 4, ..sink(4) }).expect("sink");
  let writes = flush(&mut s);
  assert!(writes.contains(&Write::Count { target: 4, draw: 4, count: 1 }));
  assert!(writes.iter().any(|w| matches!(w, Write::Params { target: 4, draw: 4, .. })));
  assert!(
    !writes.iter().any(|w| matches!(w, Write::Params { target: 1, .. })),
    "no params for the params-free sink: {writes:?}"
  );
  // Hidden, moved and shown again: the switch flips, and still no params.
  s.set_visible(frame, false).expect("hide");
  flush(&mut s);
  s.set_transform(frame, [3.0, 0.0, 0.0], Q, ONE).expect("move");
  s.set_visible(frame, true).expect("show");
  let writes = flush(&mut s);
  assert!(writes.contains(&Write::Count { target: 1, draw: 1, count: 1 }));
  assert!(
    !writes.iter().any(|w| matches!(w, Write::Params { target: 1, .. })),
    "no owed params for a params-free sink: {writes:?}"
  );
  assert!(
    writes.iter().any(|w| matches!(w, Write::Params { target: 4, draw: 4, .. })),
    "the params sink owes its move"
  );
}

#[test]
fn a_palette_whose_write_does_not_land_is_dropped() {
  let mut s = Spatial::new();
  let a = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  s.bind_texture_slot(a, TextureSlotSink { texture: 5, row: 0, post: IDENTITY }, None).expect("bind");
  let writes = flush_dead(&mut s, &[5]);
  assert_eq!(writes.len(), 1, "one attempt: {writes:?}");
  assert!(matches!(writes[0], Write::Texture { texture: 5, .. }));
  s.set_transform(a, [2.0, 0.0, 0.0], Q, ONE).expect("move");
  assert!(flush_dead(&mut s, &[5]).is_empty(), "a dropped palette never writes again");
  assert!(s.unbind_texture_slot(a, Some(5)).is_ok());
}

// Frustum culling: under an identity projection the view alone is the
// view-projection, an identity one is the unit cube in world space, and a
// translation moves that cube, so `(cube_at(x), IDENTITY)` is a view whose
// frustum spans x-1..x+1.
fn cube_at(x: f64) -> Mat4 {
  compose([-x, 0.0, 0.0], Q, ONE)
}

const UNIT: [f64; 6] = [-0.5, -0.5, -0.5, 0.5, 0.5, 0.5];

#[test]
fn a_frustum_switches_entries_off_and_back_on_with_params() {
  let mut s = Spatial::new();
  let n = s.create([0.0; 3], Q, ONE, true);
  s.set_bounds(n, Some(UNIT)).expect("bounds");
  s.bind_sink(n, sink(1)).expect("sink");
  s.set_view(1, Some((cube_at(0.0), IDENTITY)));
  let writes = flush(&mut s);
  assert_eq!(writes[0], Write::Count { target: 1, draw: 1, count: 1 });
  assert_eq!(writes.len(), 2, "on, with params");
  // The frustum moves away: one count write, nothing else.
  s.set_view(1, Some((cube_at(5.0), IDENTITY)));
  assert_eq!(flush(&mut s), vec![Write::Count { target: 1, draw: 1, count: 0 }]);
  assert!(flush(&mut s).is_empty(), "a still frustum re-tests nothing");
  // The node moves while culled: no write at all (the entry is off)...
  s.set_transform(n, [2.0, 0.0, 0.0], Q, ONE).expect("move");
  assert!(flush(&mut s).is_empty());
  // ...and walking into view turns it on WITH the matrix it missed.
  s.set_transform(n, [5.0, 0.0, 0.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  assert_eq!(writes[0], Write::Count { target: 1, draw: 1, count: 1 });
  assert_eq!(model(&writes[1])[12..15], [5.0, 0.0, 0.0]);
  // Lifting the frustum keeps it on; hiding still switches it off.
  s.set_view(1, None);
  assert!(flush(&mut s).is_empty());
  s.set_visible(n, false).expect("hide");
  assert_eq!(flush(&mut s), vec![Write::Count { target: 1, draw: 1, count: 0 }]);
}

#[test]
fn culling_is_per_target_and_respects_the_opt_out_and_margin() {
  let mut s = Spatial::new();
  let n = s.create([0.0; 3], Q, ONE, true);
  s.set_bounds(n, Some(UNIT)).expect("bounds");
  s.bind_sink(
    n,
    DrawSink {
      target: 1,
      draw: 1,
      normal: false,
      count: 1,
      fade: false,
      side: false,
      params: true,
      order: DrawOrder::default(),
      view_feed: None,
    },
  )
  .expect("sink");
  s.bind_sink(
    n,
    DrawSink {
      target: 2,
      draw: 2,
      normal: false,
      count: 1,
      fade: false,
      side: false,
      params: true,
      order: DrawOrder::default(),
      view_feed: None,
    },
  )
  .expect("sink");
  s.set_view(1, Some((cube_at(0.0), IDENTITY)));
  s.set_view(2, Some((cube_at(2.0), IDENTITY)));
  let writes = flush(&mut s);
  assert!(writes.contains(&Write::Count { target: 1, draw: 1, count: 1 }));
  assert!(!writes.contains(&Write::Count { target: 2, draw: 2, count: 1 }), "target 2 does not see the node");
  // A margin of one unit reaches the second frustum (box edge 0.5, frustum
  // edge 1): on, with the params that entry never had.
  s.set_cull(n, true, 1.0).expect("cull");
  let writes = flush(&mut s);
  assert_eq!(writes[0], Write::Count { target: 2, draw: 2, count: 1 });
  assert_eq!(writes.len(), 2);
  // The opt-out ignores the frustum entirely.
  s.set_view(2, Some((cube_at(50.0), IDENTITY)));
  assert_eq!(flush(&mut s), vec![Write::Count { target: 2, draw: 2, count: 0 }]);
  s.set_cull(n, false, 0.0).expect("cull");
  assert_eq!(flush(&mut s), vec![Write::Count { target: 2, draw: 2, count: 1 }]);
}

#[test]
fn a_node_without_a_box_is_never_culled() {
  let mut s = Spatial::new();
  let n = s.create([0.0; 3], Q, ONE, true);
  s.bind_sink(n, sink(1)).expect("sink");
  s.set_view(1, Some((cube_at(50.0), IDENTITY)));
  assert_eq!(flush(&mut s)[0], Write::Count { target: 1, draw: 1, count: 1 });
}

#[test]
fn a_cull_group_follows_its_members_boxes() {
  let mut s = Spatial::new();
  let root = s.create([0.0; 3], Q, ONE, true);
  let part = s.create([0.0; 3], Q, ONE, true);
  let joint_a = s.create([0.0; 3], Q, ONE, true);
  let joint_b = s.create([4.0, 0.0, 0.0], Q, ONE, true);
  for n in [part, joint_a, joint_b] {
    s.set_parent(n, Some(root)).expect("parent");
  }
  // Culling-only boxes keep the joints out of the picking index.
  s.set_cull_bounds(joint_a, Some(UNIT)).expect("cull bounds");
  s.set_cull_bounds(joint_b, Some(UNIT)).expect("cull bounds");
  assert!(s
    .overlap(&Volume::Box { center: [0.0; 3], half: [10.0; 3], rotation: Q }, &QueryFilter::default())
    .expect("overlap")
    .is_empty());
  s.set_cull_group(part, &[joint_a, joint_b]).expect("group");
  s.bind_sink(part, sink(1)).expect("sink");
  // A frustum over joint B alone shows the part (the union spans both
  // joints, so anything between them counts too); past both hides it.
  s.set_view(1, Some((cube_at(4.0), IDENTITY)));
  assert_eq!(flush(&mut s)[0], Write::Count { target: 1, draw: 1, count: 1 });
  s.set_view(1, Some((cube_at(10.0), IDENTITY)));
  assert_eq!(flush(&mut s), vec![Write::Count { target: 1, draw: 1, count: 0 }]);
  // A joint moving into the frustum brings the part back: the pose is
  // what culls, not the part's own placement (which never changed).
  s.set_transform(joint_b, [10.0, 0.0, 0.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  assert!(writes.contains(&Write::Count { target: 1, draw: 1, count: 1 }));
}

#[test]
fn shape_update_moves_the_hit_and_the_box() {
  // A shaped node needs no set_bounds: its box is the shape's. An update
  // that carries the whole grid 20 units along x must move the box (the
  // leaf refits at the flush) and the triangles (the index is rebuilt by
  // the next ray), so the old ray misses and the new one hits.
  let mut s = Spatial::new();
  let n = s.create([0.0; 3], Q, ONE, true);
  let shape = grid_shape(12);
  assert!(shape.indices.len() / 3 >= BVH_MIN_TRIANGLES, "the grid must be big enough to index");
  let sid = s.create_shape(shape).expect("shape");
  s.set_shape(n, Some(sid)).expect("set shape");
  flush(&mut s);
  let at_rest = s.raycast([6.0, 5.0, 6.0], [0.0, -1.0, 0.0], &QueryFilter::default()).expect("raycast");
  assert_eq!(at_rest.len(), 1, "the shape's own box puts the node in the index");
  assert!(at_rest[0].face.is_some());
  assert!(s.set_bounds(n, Some([0.0; 6])).is_err(), "a shaped node's box is not the caller's to set");

  let mut moved = grid_shape(12);
  for p in moved.positions.chunks_exact_mut(3) {
    p[0] += 20.0;
  }
  s.update_shape(sid, 0, &moved.positions, moved.uvs.as_deref()).expect("update");
  flush(&mut s);
  assert!(
    s.raycast([6.0, 5.0, 6.0], [0.0, -1.0, 0.0], &QueryFilter::default()).expect("raycast").is_empty(),
    "the old position is gone from box and triangles"
  );
  let hit = s.raycast([26.0, 5.0, 6.0], [0.0, -1.0, 0.0], &QueryFilter::default()).expect("raycast");
  assert_eq!(hit.len(), 1, "the moved grid is found where it went");
  assert!(hit[0].face.is_some() && hit[0].uv.is_some());
}

#[test]
fn shape_update_range_rewrites_only_its_vertices() {
  // A flat (unindexed) quad in z = 0; lifting its two right-hand vertices
  // to z = 2 by a ranged update puts both triangles on the plane z = x +
  // 1, so a ray down z meets the quad at a height that follows x.
  let mut s = Spatial::new();
  let n = s.create([0.0; 3], Q, ONE, true);
  let sid = s.create_shape(quad_shape(false)).expect("shape");
  s.set_shape(n, Some(sid)).expect("set shape");
  flush(&mut s);
  s.update_shape(sid, 1, &[1.0, -1.0, 2.0, 1.0, 1.0, 2.0], None).expect("ranged update");
  flush(&mut s);
  let left = s.raycast([-0.9, 0.0, 5.0], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("raycast");
  assert_eq!(left.len(), 1);
  assert!((left[0].distance - 4.9).abs() < 1e-4, "near the untouched left edge z is 0.1, got {}", left[0].distance);
  let right = s.raycast([0.9, 0.0, 5.0], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("raycast");
  assert_eq!(right.len(), 1);
  assert!((right[0].distance - 3.1).abs() < 1e-4, "near the lifted right edge z is 1.9, got {}", right[0].distance);
  assert!(s.update_shape(sid, 3, &[0.0; 6], None).is_err(), "a range past the last vertex is refused");
  assert!(s.update_shape(sid, 0, &[0.0; 3], Some(&[0.0; 2])).is_err(), "uvs on a shape without them are refused");
}

#[test]
fn box_only_shape_picks_by_its_box() {
  // No indices: the shape gives the node its box and nothing else, so a
  // ray meets the box face, carries its normal and no face or uv.
  let mut s = Spatial::new();
  let n = s.create([0.0, 0.0, -3.0], Q, ONE, true);
  let quad = quad_shape(true);
  let sid = s.create_shape(Shape { positions: quad.positions, uvs: quad.uvs, indices: Vec::new() }).expect("shape");
  s.set_shape(n, Some(sid)).expect("set shape");
  flush(&mut s);
  let hits = s.raycast([0.5, 0.5, 0.0], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("raycast");
  assert_eq!(hits.len(), 1);
  assert!((hits[0].distance - 3.0).abs() < 1e-5);
  assert!(hits[0].face.is_none() && hits[0].uv.is_none());
  assert!((hits[0].normal[2] - 1.0).abs() < 1e-5, "the struck box face's normal, facing the ray");
  s.set_shape(n, None).expect("clear shape");
  flush(&mut s);
  assert!(
    s.raycast([0.5, 0.5, 0.0], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("raycast").is_empty(),
    "taking the shape away takes the box with it"
  );
}

// --- Level of detail ---

use crate::spatial::{derive_lod_view, LodLevel};

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
  a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
  [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(v: [f64; 3]) -> [f64; 3] {
  let len = dot(v, v).sqrt();
  [v[0] / len, v[1] / len, v[2] / len]
}

/// A view matrix (world to camera, column-major) at `eye` looking along
/// `forward`: the camera's x, y, -z rows, then the translation that
/// brings the eye to the origin.
fn view_at(eye: [f64; 3], forward: [f64; 3]) -> Mat4 {
  let f = unit(forward);
  let hint = if f[1].abs() > 0.9 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
  let r = unit(cross(f, hint));
  let u = cross(r, f);
  let mut m = IDENTITY;
  m[0] = r[0];
  m[4] = r[1];
  m[8] = r[2];
  m[1] = u[0];
  m[5] = u[1];
  m[9] = u[2];
  m[2] = -f[0];
  m[6] = -f[1];
  m[10] = -f[2];
  m[12] = -dot(r, eye);
  m[13] = -dot(u, eye);
  m[14] = dot(f, eye);
  m
}

/// A projection of vertical focal factor `focal` with the scene's y-down
/// clip flip (`proj[5]` negative): perspective (w = -z) or orthographic
/// (w = 1).
fn proj(focal: f64, ortho: bool) -> Mat4 {
  let mut m = [0.0; 16];
  m[0] = focal;
  m[5] = -focal;
  m[10] = -1.0;
  if ortho {
    m[15] = 1.0;
  } else {
    m[11] = -1.0;
    m[14] = -0.2;
  }
  m
}

/// A perspective view at `d` along +z looking at the origin, focal 1: a
/// unit box there (radius sqrt(3)/2) measures 0.866 / d.
fn lod_view(d: f64) -> Option<(Mat4, Mat4)> {
  Some((view_at([0.0, 0.0, d], [0.0, 0.0, -1.0]), proj(1.0, false)))
}

fn level(node: u64, size: f64) -> LodLevel {
  LodLevel { node: Some(node), size }
}

/// A group of three levels under `target`, each a unit box with one sink
/// (draw ids 1, 2, 3); returns (group, [levels]).
fn lod_group(s: &mut Spatial, target: u64, fade: bool) -> (u64, [u64; 3]) {
  let g = s.create([0.0; 3], Q, ONE, true);
  let mut ids = [0u64; 3];
  for (k, id) in ids.iter_mut().enumerate() {
    let n = s.create([0.0; 3], Q, ONE, true);
    s.set_parent(n, Some(g)).expect("parent");
    s.set_bounds(n, Some(UNIT)).expect("bounds");
    s.bind_sink(
      n,
      DrawSink {
        target,
        draw: k as u64 + 1,
        normal: false,
        count: 1,
        fade,
        side: false,
        params: true,
        order: DrawOrder::default(),
        view_feed: None,
      },
    )
    .expect("sink");
    *id = n;
  }
  (g, ids)
}

fn counts(writes: &[Write]) -> Vec<(u64, u64, u32)> {
  writes
    .iter()
    .filter_map(|w| match w {
      Write::Count { target, draw, count } => Some((*target, *draw, *count)),
      _ => None,
    })
    .collect()
}

fn fades(writes: &[Write]) -> Vec<(u64, [f32; 2])> {
  writes
    .iter()
    .filter_map(|w| match w {
      Write::Fade { draw, fade, .. } => Some((*draw, *fade)),
      _ => None,
    })
    .collect()
}

#[test]
fn lod_level_reads_the_pick_per_target() {
  let mut s = Spatial::new();
  let (g, l) = lod_group(&mut s, 1, false);
  assert!(s.lod_level(l[0], 1).is_err(), "a level is not a group");
  s.set_lod(g, &[level(l[0], 0.5), level(l[1], 0.1), level(l[2], 0.02)], 0.0, None).expect("lod");
  assert_eq!(s.lod_level(g, 1).expect("group"), None, "unmeasured before a view");
  s.set_view(1, lod_view(1.0));
  flush(&mut s);
  assert_eq!(s.lod_level(g, 1).expect("group"), Some(0));
  s.set_view(1, lod_view(5.0));
  flush(&mut s);
  assert_eq!(s.lod_level(g, 1).expect("group"), Some(1));
  // Past the last threshold the group is culled: the level count.
  s.set_view(1, lod_view(100.0));
  flush(&mut s);
  assert_eq!(s.lod_level(g, 1).expect("group"), Some(3));
  assert_eq!(s.lod_level(g, 2).expect("group"), None, "a target without a view never measured");
}

#[test]
fn a_group_draws_the_level_its_projected_size_picks_with_hysteresis() {
  let mut s = Spatial::new();
  let (g, l) = lod_group(&mut s, 1, false);
  s.set_lod(g, &[level(l[0], 0.5), level(l[1], 0.1), level(l[2], 0.02)], 0.0, None).expect("lod");
  s.set_view(1, lod_view(1.0));
  // Near: the first level alone comes on (the others start off).
  assert_eq!(counts(&flush(&mut s)), vec![(1, 1, 1)]);
  // A still view re-measures nothing.
  assert!(flush(&mut s).is_empty());
  // 0.866 / 5 = 0.17: the second level.
  s.set_view(1, lod_view(5.0));
  let w = flush(&mut s);
  assert_eq!(counts(&w), vec![(1, 1, 0), (1, 2, 1)]);
  assert!(matches!(w[2], Write::Params { draw: 2, .. }), "the level turning on gets its params");
  // Hysteresis: 0.866 / 1.7 = 0.51 is above the 0.5 threshold but inside
  // the 10% band, so the second level holds...
  s.set_view(1, lod_view(1.7));
  assert!(flush(&mut s).is_empty());
  // ...and 0.866 / 1.5 = 0.58 clears it.
  s.set_view(1, lod_view(1.5));
  assert_eq!(counts(&flush(&mut s)), vec![(1, 2, 0), (1, 1, 1)]);
  // Far: 0.866 / 100 = 0.0087 is below the last threshold - culled.
  s.set_view(1, lod_view(100.0));
  assert_eq!(counts(&flush(&mut s)), vec![(1, 1, 0)]);
  // Lifting the view draws the first level again.
  s.set_view(1, None);
  assert_eq!(counts(&flush(&mut s)), vec![(1, 1, 1)]);
}

#[test]
fn a_group_re_measures_when_it_moves() {
  let mut s = Spatial::new();
  let (g, l) = lod_group(&mut s, 1, false);
  let stranger = s.create([0.0; 3], Q, ONE, true);
  s.set_lod(g, &[level(stranger, 0.5), level(l[1], 0.1)], 0.0, None).expect_err("a level must name a child");
  s.set_lod(g, &[level(l[0], 0.5), level(l[1], 0.1), level(l[2], 0.0)], 0.0, None).expect("lod");
  s.set_view(1, lod_view(1.0));
  assert_eq!(counts(&flush(&mut s)), vec![(1, 1, 1)]);
  // The group walks away from the still eye: the size falls with it.
  s.set_transform(g, [0.0, 0.0, -20.0], Q, ONE).expect("move");
  let w = flush(&mut s);
  assert_eq!(counts(&w), vec![(1, 1, 0), (1, 3, 1)]);
}

#[test]
fn a_fade_band_draws_both_levels_with_complementary_dither() {
  let mut s = Spatial::new();
  let (g, l) = lod_group(&mut s, 1, true);
  // Threshold 0.5 with a 50% band: sizes in [0.5, 0.75) draw both.
  s.set_lod(g, &[level(l[0], 0.5), level(l[1], 0.1), level(l[2], 0.0)], 0.5, None).expect("lod");
  // 0.866 / 1.386 = 0.625: halfway through the band.
  s.set_view(1, lod_view(0.866 / 0.625));
  let w = flush(&mut s);
  assert_eq!(counts(&w), vec![(1, 1, 1), (1, 2, 1)]);
  let f = fades(&w);
  assert_eq!(f.len(), 2);
  assert!((f[0].1[0] - 0.5).abs() < 0.01 && f[0].1[1] == 1.0, "the near level keeps the low half: {f:?}");
  assert!((f[1].1[0] - 0.5).abs() < 0.01 && f[1].1[1] == -1.0, "the far level keeps the high half: {f:?}");
  // Out of the band on the near side: solid, the far level off - and
  // written solid too, so it keeps no band value while off.
  s.set_view(1, lod_view(1.0));
  let w = flush(&mut s);
  assert_eq!(counts(&w), vec![(1, 2, 0)]);
  assert_eq!(fades(&w), vec![(1, [1.0, 1.0]), (2, [1.0, 1.0])]);
  // A band position moves in steps: a nudge inside one step writes nothing.
  s.set_view(1, lod_view(0.866 / 0.625));
  flush(&mut s);
  s.set_view(1, lod_view(0.866 / 0.626));
  assert!(flush(&mut s).is_empty(), "same fade step, no write");
  // A sink without fade support draws the band's majority side only.
  let (g2, l2) = lod_group(&mut s, 2, false);
  s.set_lod(g2, &[level(l2[0], 0.5), level(l2[1], 0.1), level(l2[2], 0.0)], 0.5, None).expect("lod");
  s.set_view(2, lod_view(0.866 / 0.6));
  let w = flush(&mut s);
  assert_eq!(counts(&w), vec![(2, 2, 1)], "weight 0.4: the far level holds most pixels");
  assert!(fades(&w).is_empty());
}

#[test]
fn levels_are_picked_per_target_and_shadow_targets_follow_the_view_they_are_given() {
  let mut s = Spatial::new();
  let (g, l) = lod_group(&mut s, 1, false);
  for (k, &n) in l.iter().enumerate() {
    s.bind_sink(
      n,
      DrawSink {
        target: 2,
        draw: 10 + k as u64,
        normal: false,
        count: 1,
        fade: false,
        side: false,
        params: true,
        order: DrawOrder::default(),
        view_feed: None,
      },
    )
    .expect("sink");
  }
  s.set_lod(g, &[level(l[0], 0.5), level(l[1], 0.0)], 0.0, None).expect("lod");
  s.set_view(1, lod_view(1.0));
  s.set_view(2, lod_view(50.0));
  let c = counts(&flush(&mut s));
  assert!(c.contains(&(1, 1, 1)) && c.contains(&(2, 11, 1)), "near on 1, far on 2: {c:?}");
  assert!(!c.contains(&(1, 2, 1)) && !c.contains(&(2, 10, 1)));
  // A target without a view draws the first level.
  for (k, &n) in l.iter().enumerate() {
    s.bind_sink(
      n,
      DrawSink {
        target: 3,
        draw: 20 + k as u64,
        normal: false,
        count: 1,
        fade: false,
        side: false,
        params: true,
        order: DrawOrder::default(),
        view_feed: None,
      },
    )
    .expect("sink");
  }
  let c = counts(&flush(&mut s));
  assert!(c.contains(&(3, 20, 1)) && !c.contains(&(3, 21, 1)), "{c:?}");
}

#[test]
fn a_view_derives_its_lod_view_from_the_matrices() {
  let close = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-5);
  let v = derive_lod_view(&view_at([1.0, 2.0, 3.0], [0.0, 0.0, -1.0]), &proj(2.5, false), 0.5, [0.0; 3]);
  assert!(close(v.eye, [1.0, 2.0, 3.0]), "{:?}", v.eye);
  assert!(close(v.forward, [0.0, 0.0, -1.0]), "{:?}", v.forward);
  assert_eq!((v.focal, v.ortho, v.bias), (2.5, false, 0.5));
  // A turned view: the eye comes back through the rotation.
  let v = derive_lod_view(&view_at([4.0, -1.0, 10.0], [1.0, 0.0, 0.0]), &proj(1.0, true), 1.0, [0.0; 3]);
  assert!(close(v.eye, [4.0, -1.0, 10.0]), "{:?}", v.eye);
  assert!(close(v.forward, [1.0, 0.0, 0.0]), "{:?}", v.forward);
  assert!(v.ortho);
  // A view carrying a zoom as a scale (a 2d camera's): the eye is still
  // the camera's position and forward a unit vector. With the rigid
  // transpose reading the eye came out a zoom's worth short.
  let zoom = 0.5f64;
  // S(zoom, zoom, 1) after the rigid view: rows 0 and 1 scale.
  let mut scaled = view_at([200.0, 300.0, 0.0], [0.0, 0.0, -1.0]);
  for col in 0..4 {
    scaled[col * 4] *= zoom;
    scaled[col * 4 + 1] *= zoom;
  }
  let v = derive_lod_view(&scaled, &proj(1.0, true), 1.0, [0.0; 3]);
  assert!(close(v.eye, [200.0, 300.0, 0.0]), "{:?}", v.eye);
  assert!(close(v.forward, [0.0, 0.0, -1.0]), "{:?}", v.forward);
}

#[test]
fn a_lod_reference_measures_by_the_other_targets_view() {
  let mut s = Spatial::new();
  let (g, l) = lod_group(&mut s, 1, false);
  for (k, &n) in l.iter().enumerate() {
    s.bind_sink(
      n,
      DrawSink {
        target: 2,
        draw: 10 + k as u64,
        normal: false,
        count: 1,
        fade: false,
        side: false,
        params: true,
        order: DrawOrder::default(),
        view_feed: None,
      },
    )
    .expect("sink");
  }
  s.set_lod(g, &[level(l[0], 0.5), level(l[1], 0.0)], 0.0, None).expect("lod");
  // Target 2 (a shadow tile) sees from far away but measures by target 1.
  s.set_lod_reference(2, Some(1));
  s.set_view(1, lod_view(1.0));
  s.set_view(2, lod_view(50.0));
  let c = counts(&flush(&mut s));
  assert!(c.contains(&(1, 1, 1)) && c.contains(&(2, 10, 1)), "near on both: {c:?}");
  assert!(!c.contains(&(2, 11, 1)));
  // The source moving re-measures the referrer.
  s.set_view(1, lod_view(50.0));
  let c = counts(&flush(&mut s));
  assert!(c.contains(&(2, 11, 1)) && c.contains(&(2, 10, 0)), "far on 2 too: {c:?}");
  // The source's bias reaches the referrer; the referrer's own does not.
  s.set_lod_bias(2, 100.0);
  assert!(counts(&flush(&mut s)).is_empty(), "own bias ignored while referencing");
  s.set_lod_bias(1, 100.0);
  let c = counts(&flush(&mut s));
  assert!(c.contains(&(2, 10, 1)) && c.contains(&(1, 1, 1)), "{c:?}");
  s.set_lod_bias(1, 1.0);
  flush(&mut s);
  // Lifting the reference: its own far view under its own bias of 100
  // is near; with the bias back to 1 it is far; its own view moved near.
  s.set_lod_reference(2, None);
  let c = counts(&flush(&mut s));
  assert!(c.contains(&(2, 10, 1)) && !c.contains(&(1, 1, 1)), "{c:?}");
  s.set_lod_bias(2, 1.0);
  let c = counts(&flush(&mut s));
  assert!(c.contains(&(2, 11, 1)), "{c:?}");
  s.set_view(2, lod_view(1.0));
  let c = counts(&flush(&mut s));
  assert!(c.contains(&(2, 10, 1)) && !c.contains(&(1, 1, 1)), "{c:?}");
}

#[test]
fn queries_see_the_level_their_target_draws() {
  let mut s = Spatial::new();
  let (g, l) = lod_group(&mut s, 1, false);
  s.set_lod(g, &[level(l[0], 0.5), level(l[1], 0.1), level(l[2], 0.0)], 0.0, None).expect("lod");
  s.set_view(1, lod_view(50.0));
  flush(&mut s);
  let all = s.raycast([0.0, 0.0, 10.0], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("ray");
  assert_eq!(all.len(), 3, "no target: every level");
  let drawn =
    s.raycast([0.0, 0.0, 10.0], [0.0, 0.0, -1.0], &QueryFilter { target: Some(1), ..Default::default() }).expect("ray");
  assert_eq!(drawn.len(), 1);
  assert_eq!(drawn[0].node, l[2]);
}

#[test]
fn nested_groups_chain_and_clearing_a_group_draws_everything_again() {
  let mut s = Spatial::new();
  let (outer, ol) = lod_group(&mut s, 1, false);
  // The outer's far level is itself a group of two.
  let inner = ol[1];
  let a = s.create([0.0; 3], Q, ONE, true);
  let b = s.create([0.0; 3], Q, ONE, true);
  for (k, &n) in [a, b].iter().enumerate() {
    s.set_parent(n, Some(inner)).expect("parent");
    s.set_bounds(n, Some(UNIT)).expect("bounds");
    s.bind_sink(
      n,
      DrawSink {
        target: 1,
        draw: 30 + k as u64,
        normal: false,
        count: 1,
        fade: false,
        side: false,
        params: true,
        order: DrawOrder::default(),
        view_feed: None,
      },
    )
    .expect("sink");
  }
  s.set_lod(outer, &[level(ol[0], 0.5), level(inner, 0.1), level(ol[2], 0.0)], 0.0, None).expect("outer");
  s.set_lod(inner, &[level(a, 0.3), level(b, 0.0)], 0.0, None).expect("inner");
  s.set_view(1, lod_view(1.0));
  let c = counts(&flush(&mut s));
  assert_eq!(c, vec![(1, 1, 1)], "near: the outer picks its first level; the inner's choice is gated off: {c:?}");
  // 0.866 / 5 = 0.17: the outer's middle level, whose own group picks its far one.
  s.set_view(1, lod_view(5.0));
  let c = counts(&flush(&mut s));
  assert!(c.contains(&(1, 1, 0)) && c.contains(&(1, 2, 1)) && c.contains(&(1, 31, 1)), "{c:?}");
  assert!(!c.contains(&(1, 30, 1)), "size 0.17 is below the inner's 0.3");
  s.set_lod(inner, &[], 0.0, None).expect("clear");
  let c = counts(&flush(&mut s));
  assert_eq!(c, vec![(1, 30, 1)], "both inner levels draw: {c:?}");
}

#[test]
fn population_members_pick_a_record_buffer_per_level() {
  let mut s = Spatial::new();
  let anchor = s.create([0.0; 3], Q, ONE, true);
  let m = s.create([0.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(m, Some(anchor)).expect("parent");
  s.set_bounds(m, Some(UNIT)).expect("bounds");
  s.set_lod(anchor, &[LodLevel { node: None, size: 0.5 }, LodLevel { node: None, size: 0.05 }], 0.0, Some(1))
    .expect("lod");
  s.set_instance_records(m, vec![matrix(4, 0).expect("sink"), matrix(5, 0).expect("sink")], Some(anchor))
    .expect("bind");
  s.set_view(1, lod_view(1.0));
  let w = flush(&mut s);
  let staged: Vec<u64> = w
    .iter()
    .filter_map(|w| match w {
      Write::Instances { buffer, .. } => Some(*buffer),
      _ => None,
    })
    .collect();
  assert_eq!(staged, vec![4], "near: the first level's buffer");
  // Far: the record moves to the second buffer, the first hides.
  s.set_view(1, lod_view(10.0));
  let w = flush(&mut s);
  let mut staged: Vec<(u64, f32)> = w
    .iter()
    .filter_map(|w| match w {
      Write::Instances { buffer, values, .. } => Some((*buffer, values[15])),
      _ => None,
    })
    .collect();
  staged.sort_by(|a, b| a.0.cmp(&b.0));
  assert_eq!(staged.len(), 2);
  assert_eq!(staged[0].0, 4);
  let hidden: Vec<Write> = w.iter().filter(|w| matches!(w, Write::Instances { buffer: 4, .. })).cloned().collect();
  assert!(
    matches!(&hidden[0], Write::Instances { values, .. } if values[0] == 0.0 && values[15] == 1.0),
    "zero scale, w kept"
  );
  assert_eq!(staged[1].0, 5);
  // Culled: both hidden; then the member moves back in and draws again.
  s.set_view(1, lod_view(100.0));
  let w = flush(&mut s);
  assert!(matches!(&w[0], Write::Instances { buffer: 5, values, .. } if values[0] == 0.0));
  s.set_transform(m, [0.0, 0.0, 99.0], Q, ONE).expect("move");
  let w = flush(&mut s);
  assert!(matches!(&w[0], Write::Instances { buffer: 4, values, .. } if values[0] == 1.0), "{w:?}");
}

// Weights rows: a node's register lands in its row padded to the texture
// width, whole-texture per flush, written only when a register changed,
// with no transform recompute (no params write) behind it.
#[test]
fn weights_rows_publish_the_register_padded_and_only_on_change() {
  let mut s = Spatial::default();
  let a = s.create([0.0; 3], Q, ONE, true);
  let b = s.create([0.0; 3], Q, ONE, true);
  s.bind_sink(a, sink(1)).expect("bind");
  // Two texels wide (8 floats a row), two rows.
  s.bind_weights_slot(a, WeightsSlotSink { texture: 7, row: 0, row_floats: 8 }).expect("bind a");
  s.bind_weights_slot(b, WeightsSlotSink { texture: 7, row: 1, row_floats: 8 }).expect("bind b");
  s.set_weights(a, &[0.25, 0.5, 0.75]).expect("weights a");
  let writes = flush(&mut s);
  let texture: Vec<&Write> = writes.iter().filter(|w| matches!(w, Write::Texture { .. })).collect();
  assert_eq!(
    texture,
    vec![&Write::Texture {
      texture: 7,
      values: vec![0.25, 0.5, 0.75, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    }]
  );
  // An equal write and a flush with nothing changed publish nothing.
  s.set_weights(a, &[0.25, 0.5, 0.75]).expect("weights a again");
  assert!(flush(&mut s).is_empty(), "an equal weights write is free");
  // A register longer than the row is cut to it; the other row keeps its
  // value; the node's draw entry gets no params write for a weights change.
  s.set_weights(b, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]).expect("weights b");
  let writes = flush(&mut s);
  assert_eq!(
    writes,
    vec![Write::Texture {
      texture: 7,
      values: vec![0.25, 0.5, 0.75, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]
    }]
  );
  assert_eq!(s.weights_of(b).expect("read b"), &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0][..]);
  // One row kind per texture, one width per texture.
  assert!(s.bind_texture_slot(a, TextureSlotSink { texture: 7, row: 0, post: IDENTITY }, None).is_err());
  assert!(s.bind_weights_slot(a, WeightsSlotSink { texture: 7, row: 0, row_floats: 4 }).is_err());
  // Destroying a node releases its slot; the group goes once unreferenced.
  s.destroy(a).expect("destroy a");
  s.destroy(b).expect("destroy b");
  flush(&mut s);
  assert!(s.bind_texture_slot(a, TextureSlotSink { texture: 7, row: 0, post: IDENTITY }, None).is_err(), "a is dead");
}

// --- Draw sort ---

/// A perspective view at `eye` looking along `forward` (unit), focal 1.
fn sort_view(eye: [f64; 3], forward: [f64; 3]) -> Option<(Mat4, Mat4)> {
  Some((view_at(eye, forward), proj(1.0, false)))
}

fn keyed(draw: u64, queue: DrawQueue, render_order: i32) -> DrawSink {
  DrawSink {
    target: 1,
    draw,
    normal: false,
    count: 1,
    fade: false,
    side: false,
    params: true,
    order: DrawOrder { queue, render_order },
    view_feed: None,
  }
}

/// A unit box at `position` bound to draw `draw` on target 1.
fn boxed(s: &mut Spatial, position: [f64; 3], sink: DrawSink) -> u64 {
  let n = s.create(position, Q, ONE, true);
  s.set_bounds(n, Some(UNIT)).expect("bounds");
  s.bind_sink(n, sink).expect("sink");
  n
}

fn orders(writes: &[Write]) -> Vec<Vec<u64>> {
  writes
    .iter()
    .filter_map(|w| match w {
      Write::Order { target: 1, order } => Some(order.clone()),
      _ => None,
    })
    .collect()
}

/// The eye at +10 z looking down -z: a node's distance is 10 - z.
fn sorted_scene() -> Spatial {
  let mut s = Spatial::new();
  s.set_draw_sort(1, true);
  s.set_view(1, sort_view([0.0, 0.0, 10.0], [0.0, 0.0, -1.0]));
  s
}

#[test]
fn draw_sort_orders_opaques_front_to_back() {
  let mut s = sorted_scene();
  // Bound far first: the generation order of a procedural hull.
  boxed(&mut s, [0.0, 0.0, -5.0], keyed(1, Opaque, 0));
  boxed(&mut s, [0.0, 0.0, 0.0], keyed(2, Opaque, 0));
  boxed(&mut s, [0.0, 0.0, 5.0], keyed(3, Opaque, 0));
  assert_eq!(orders(&flush(&mut s)), vec![vec![3, 2, 1]]);
  assert!(orders(&flush(&mut s)).is_empty(), "a clean tree re-sorts nothing");
}

#[test]
fn draw_sort_render_order_beats_depth() {
  let mut s = sorted_scene();
  boxed(&mut s, [0.0, 0.0, 5.0], keyed(1, Opaque, 1));
  boxed(&mut s, [0.0, 0.0, -5.0], keyed(2, Opaque, 0));
  boxed(&mut s, [0.0, 0.0, 5.0], keyed(3, Transparent, 1));
  boxed(&mut s, [0.0, 0.0, -5.0], keyed(4, Transparent, 0));
  assert_eq!(orders(&flush(&mut s)), vec![vec![2, 1, 4, 3]]);
}

#[test]
fn draw_sort_ties_keep_bind_order() {
  let mut s = sorted_scene();
  // Distances 4.1 and 4.0 share a bucket (four per doubling), so the
  // farther-bound-first pair keeps its bind order; 5.0 does not.
  boxed(&mut s, [0.0, 0.0, 5.9], keyed(1, Opaque, 0));
  boxed(&mut s, [0.0, 0.0, 6.0], keyed(2, Opaque, 0));
  boxed(&mut s, [0.0, 0.0, 5.0], keyed(3, Opaque, 0));
  boxed(&mut s, [0.0, 0.0, 6.0], keyed(4, Opaque, 0));
  assert_eq!(orders(&flush(&mut s)), vec![vec![1, 2, 4, 3]]);
}

#[test]
fn draw_sort_transparents_last_back_to_front() {
  let mut s = sorted_scene();
  boxed(&mut s, [0.0, 0.0, 5.0], keyed(1, Transparent, 0));
  boxed(&mut s, [0.0, 0.0, -5.0], keyed(2, Opaque, 0));
  boxed(&mut s, [0.0, 0.0, 0.0], keyed(3, Transparent, 0));
  boxed(&mut s, [0.0, 0.0, 5.0], keyed(4, Opaque, 0));
  assert_eq!(orders(&flush(&mut s)), vec![vec![4, 2, 3, 1]]);
}

#[test]
fn draw_sort_background_first_without_params() {
  let mut s = sorted_scene();
  boxed(&mut s, [0.0, 0.0, 5.0], keyed(1, Opaque, -1));
  // A backdrop far behind everything, bound for its order and its
  // visibility switch only: no uModel write.
  let sky = s.create([0.0, 0.0, -50.0], Q, ONE, true);
  s.bind_sink(sky, DrawSink { params: false, ..keyed(2, Background, 0) }).expect("sink");
  boxed(&mut s, [0.0, 0.0, -5.0], keyed(3, Transparent, 0));
  let writes = flush(&mut s);
  assert_eq!(orders(&writes), vec![vec![2, 1, 3]]);
  assert!(writes.contains(&Write::Count { target: 1, draw: 2, count: 1 }), "the backdrop switches on");
  assert!(!writes.iter().any(|w| matches!(w, Write::Params { draw: 2, .. })), "no params for the backdrop");
}

#[test]
fn draw_sort_bind_keys_every_sink_of_the_node() {
  let mut s = sorted_scene();
  s.set_draw_sort(2, true);
  s.set_view(2, sort_view([0.0, 0.0, 10.0], [0.0, 0.0, -1.0]));
  let a = boxed(&mut s, [0.0, 0.0, 5.0], keyed(1, Opaque, 0));
  boxed(&mut s, [0.0, 0.0, 0.0], keyed(2, Opaque, 0));
  assert_eq!(orders(&flush(&mut s)), vec![vec![1, 2]]);
  // Binding the near node on a second target as transparent re-keys its
  // first sink too: target 1 re-sorts it behind the opaque.
  s.bind_sink(a, DrawSink { target: 2, ..keyed(3, Transparent, 0) }).expect("sink");
  let writes = flush(&mut s);
  assert_eq!(orders(&writes), vec![vec![2, 1]]);
  assert!(writes.contains(&Write::Order { target: 2, order: vec![3] }));
}

#[test]
fn draw_sort_cutouts_between_opaques_and_transparents() {
  let mut s = sorted_scene();
  boxed(&mut s, [0.0, 0.0, 5.0], keyed(1, Cutout, 0));
  boxed(&mut s, [0.0, 0.0, -5.0], keyed(2, Opaque, 0));
  boxed(&mut s, [0.0, 0.0, 0.0], keyed(3, Transparent, 0));
  boxed(&mut s, [0.0, 0.0, -5.0], keyed(4, Cutout, 0));
  boxed(&mut s, [0.0, 0.0, 5.0], keyed(5, Opaque, 0));
  // A render_order below the opaques' still sorts inside the cutout queue.
  boxed(&mut s, [0.0, 0.0, 0.0], keyed(6, Cutout, -1));
  assert_eq!(orders(&flush(&mut s)), vec![vec![5, 2, 6, 1, 4, 3]]);
}

#[test]
fn draw_sort_skips_short_moves_and_look_around() {
  let mut s = sorted_scene();
  let a = boxed(&mut s, [0.0, 0.0, 5.0], keyed(1, Opaque, 0));
  boxed(&mut s, [8.0, 0.0, 10.0], keyed(2, Opaque, 0));
  assert_eq!(orders(&flush(&mut s)), vec![vec![1, 2]]);
  // Nearest opaque center is 5 away: a step under 16% of it and a pure
  // look-around key nothing and write nothing.
  s.set_view(1, sort_view([0.5, 0.0, 10.0], [0.0, 0.0, -1.0]));
  assert!(flush(&mut s).is_empty());
  // (The look-around culls the first box, which is a count write, not an
  // order.)
  s.set_view(1, sort_view([0.5, 0.0, 10.0], [0.0, 1.0, 0.0]));
  assert!(orders(&flush(&mut s)).is_empty());
  // A long move re-keys: the eye at the second box makes it nearest.
  s.set_view(1, sort_view([8.0, 0.0, 10.0], [0.0, 0.0, -1.0]));
  assert_eq!(orders(&flush(&mut s)), vec![vec![2, 1]]);
  // A re-key that lands on the same permutation writes nothing.
  s.set_sink_order(a, DrawOrder { queue: Transparent, render_order: 0 }).expect("order");
  assert!(orders(&flush(&mut s)).is_empty());
}

#[test]
fn draw_sort_transparents_rekey_on_a_look_around() {
  let mut s = sorted_scene();
  // Equal depths tie by bind order; a turn of the view alone separates
  // them (exact depth, no bucket, no eye move needed).
  boxed(&mut s, [2.0, 0.0, 0.0], keyed(1, Transparent, 0));
  boxed(&mut s, [-2.0, 0.0, 0.0], keyed(2, Transparent, 0));
  assert_eq!(orders(&flush(&mut s)), vec![vec![1, 2]]);
  let len = (0.1f64 * 0.1 + 1.0).sqrt();
  s.set_view(1, sort_view([0.0, 0.0, 10.0], [-0.1 / len, 0.0, -1.0 / len]));
  assert_eq!(orders(&flush(&mut s)), vec![vec![2, 1]]);
}

#[test]
fn draw_sort_ortho_rekeys_on_a_turn() {
  // Under an orthographic view the opaque key is the forward depth, so a
  // turn of the view alone moves centers across buckets: equal depths
  // tie by bind order until the view turns toward the second box.
  let mut s = Spatial::new();
  s.set_draw_sort(1, true);
  let ortho = |forward: [f64; 3]| Some((view_at([0.0, 0.0, 10.0], forward), proj(1.0, true)));
  s.set_view(1, ortho([0.0, 0.0, -1.0]));
  boxed(&mut s, [-4.0, 0.0, 5.0], keyed(1, Opaque, 0));
  boxed(&mut s, [4.0, 0.0, 5.0], keyed(2, Opaque, 0));
  assert_eq!(orders(&flush(&mut s)), vec![vec![1, 2]]);
  let len = (0.3f64 * 0.3 + 1.0).sqrt();
  s.set_view(1, ortho([-0.3 / len, 0.0, -1.0 / len]));
  assert_eq!(orders(&flush(&mut s)), vec![vec![2, 1]]);
}

#[test]
fn draw_sort_rekeys_a_moved_subtree() {
  let mut s = sorted_scene();
  let group = s.create([0.0; 3], Q, ONE, true);
  let a = boxed(&mut s, [0.0, 0.0, 5.0], keyed(1, Opaque, 0));
  let b = boxed(&mut s, [0.0, 0.0, -5.0], keyed(2, Opaque, 0));
  s.set_parent(a, Some(group)).expect("parent");
  s.set_parent(b, Some(group)).expect("parent");
  assert_eq!(orders(&flush(&mut s)), vec![vec![1, 2]]);
  // A half turn about y swaps the children's depths.
  s.set_transform(group, [0.0; 3], [0.0, 1.0, 0.0, 0.0], ONE).expect("turn");
  assert_eq!(orders(&flush(&mut s)), vec![vec![2, 1]]);
}

#[test]
fn draw_sort_off_target_never_writes() {
  let mut s = Spatial::new();
  s.set_view(1, sort_view([0.0, 0.0, 10.0], [0.0, 0.0, -1.0]));
  boxed(&mut s, [0.0, 0.0, -5.0], keyed(1, Opaque, 0));
  boxed(&mut s, [0.0, 0.0, 5.0], keyed(2, Opaque, 0));
  assert!(orders(&flush(&mut s)).is_empty());
  s.set_draw_sort(1, true);
  assert_eq!(orders(&flush(&mut s)), vec![vec![2, 1]]);
  s.set_draw_sort(1, false);
  s.set_view(1, sort_view([0.0, 0.0, -10.0], [0.0, 0.0, 1.0]));
  assert!(orders(&flush(&mut s)).is_empty());
}

#[test]
fn draw_sort_waits_for_a_view_and_follows_rekeys() {
  let mut s = Spatial::new();
  s.set_draw_sort(1, true);
  boxed(&mut s, [0.0, 0.0, -5.0], keyed(1, Opaque, 0));
  let b = boxed(&mut s, [0.0, 0.0, 5.0], keyed(2, Opaque, 0));
  assert!(orders(&flush(&mut s)).is_empty(), "no view, nothing to measure from");
  s.set_view(1, sort_view([0.0, 0.0, 10.0], [0.0, 0.0, -1.0]));
  assert_eq!(orders(&flush(&mut s)), vec![vec![2, 1]]);
  s.set_sink_order(b, DrawOrder { queue: Opaque, render_order: 1 }).expect("order");
  assert_eq!(orders(&flush(&mut s)), vec![vec![1, 2]]);
  s.unbind_sink(b, Some(1)).expect("unbind");
  assert_eq!(orders(&flush(&mut s)), vec![vec![1]]);
}

#[test]
fn draw_sort_matches_a_linear_oracle() {
  // mulberry32, so a failure reproduces.
  let mut state: u32 = 0x9e37_79b9;
  let mut rand = || {
    state = state.wrapping_add(0x6d2b_79f5);
    let mut t = state;
    t = (t ^ (t >> 15)).wrapping_mul(1 | t);
    t = (t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t))) ^ t;
    (t ^ (t >> 14)) as f64 / 4_294_967_296.0
  };
  let mut range = |lo: f64, hi: f64| lo + rand() * (hi - lo);
  let bucket = |d: f64| (d.max(1e-3).log2() * 4.0).floor() as i32;
  for _ in 0..200 {
    let mut s = Spatial::new();
    s.set_draw_sort(1, true);
    let eye = [range(-10.0, 10.0), range(-10.0, 10.0), range(-10.0, 10.0)];
    let f = [range(-1.0, 1.0), range(-1.0, 1.0), range(-1.0, 1.0)];
    let len = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt().max(1e-3);
    let forward = [f[0] / len, f[1] / len, f[2] / len];
    s.set_view(1, sort_view(eye, forward));
    let n = 1 + (range(0.0, 12.0) as usize);
    let mut items: Vec<(u64, DrawQueue, i32, [f64; 3])> = Vec::new();
    for k in 0..n {
      let queue = [Opaque, Cutout, Transparent][range(0.0, 3.0) as usize];
      let item = (k as u64 + 1, queue, range(0.0, 3.0) as i32, [range(-5.0, 5.0), range(-5.0, 5.0), range(-5.0, 5.0)]);
      boxed(&mut s, item.3, keyed(item.0, item.1, item.2));
      items.push(item);
    }
    let order = orders(&flush(&mut s)).pop().expect("one order write");
    let mut seen: Vec<u64> = order.clone();
    seen.sort_unstable();
    assert_eq!(seen, (1..=n as u64).collect::<Vec<u64>>(), "a permutation of every entry");
    let dist = |c: [f64; 3]| ((c[0] - eye[0]).powi(2) + (c[1] - eye[1]).powi(2) + (c[2] - eye[2]).powi(2)).sqrt();
    let depth =
      |c: [f64; 3]| (c[0] - eye[0]) * forward[0] + (c[1] - eye[1]) * forward[1] + (c[2] - eye[2]) * forward[2];
    for pair in order.windows(2) {
      let p = items[pair[0] as usize - 1];
      let m = items[pair[1] as usize - 1];
      assert!(p.1 <= m.1, "queue not ascending");
      if p.1 != m.1 {
        continue;
      }
      assert!(p.2 <= m.2, "render_order not ascending");
      if p.2 < m.2 {
        continue;
      }
      if m.1 == Transparent {
        assert!(depth(p.3) >= depth(m.3) - 1e-5, "transparent not back-to-front");
      } else {
        let (pb, mb) = (bucket(dist(p.3)), bucket(dist(m.3)));
        assert!(pb <= mb, "bucketed queue not front-to-back");
        assert!(!(pb == mb && p.0 > m.0), "bind order not kept in a bucket");
      }
    }
  }
}

// --- Order-direction feed ---

fn feed_sink(target: u64, draw: u64) -> DrawSink {
  DrawSink {
    target,
    draw,
    normal: false,
    count: 1,
    fade: false,
    side: false,
    params: true,
    order: DrawOrder::default(),
    view_feed: Some(ViewFeed::Order),
  }
}

// The depth directions of the view writes, as the consumer derives them
// from the matrices (`OrderView::direction`).
fn directions(writes: &[Write]) -> Vec<[f32; 3]> {
  writes
    .iter()
    .filter_map(|w| match w {
      Write::OrderView { clip, .. } => OrderView { clip: *clip }.direction(),
      _ => None,
    })
    .collect()
}

// The view writes' matrices.
fn views(writes: &[Write]) -> Vec<[f32; 16]> {
  writes
    .iter()
    .filter_map(|w| match w {
      Write::OrderView { clip, .. } => Some(*clip),
      _ => None,
    })
    .collect()
}

fn assert_direction(got: &[[f32; 3]], want: [f32; 3]) {
  assert_eq!(got.len(), 1, "one direction write: {got:?}");
  for k in 0..3 {
    assert!((got[0][k] - want[k]).abs() < 1e-6, "direction {:?}, want {want:?}", got[0]);
  }
}

#[test]
fn the_order_feed_maps_the_view_forward_into_the_node_frame() {
  let mut s = Spatial::new();
  // Half a turn about x: the world's upper 3x3 is diag(1, -1, -1), so the
  // model-frame key direction of forward f is (f.x, -f.y, -f.z); the
  // node's translation must not matter (dot(W p + t, f) drops t).
  let n = s.create([2.0, 3.0, 4.0], [1.0, 0.0, 0.0, 0.0], ONE, true);
  s.bind_sink(n, feed_sink(1, 7)).expect("sink");
  // No view on the target yet: nothing feeds.
  assert!(directions(&flush(&mut s)).is_empty());
  s.set_view(1, sort_view([0.0; 3], [0.0, 0.6, 0.8]));
  assert_direction(&directions(&flush(&mut s)), [0.0, -0.6, -0.8]);
  // Parked view: fed on the change, not per flush.
  assert!(directions(&flush(&mut s)).is_empty());
}

#[test]
fn the_order_feed_gates_on_the_direction_epsilon_and_follows_the_node() {
  let mut s = Spatial::new();
  let n = s.create([0.0; 3], Q, ONE, true);
  s.bind_sink(n, feed_sink(1, 7)).expect("sink");
  s.set_view(1, sort_view([0.0; 3], [0.0, 0.0, 1.0]));
  assert_direction(&directions(&flush(&mut s)), [0.0, 0.0, 1.0]);
  // A turn of about a degree sits under the ~2 degree gate: no write.
  s.set_view(1, sort_view([0.0; 3], [0.017, 0.0, 1.0]));
  assert!(directions(&flush(&mut s)).is_empty());
  // Five degrees from the last WRITE (not from the skipped turn): a write.
  s.set_view(1, sort_view([0.0; 3], [0.09, 0.0, 1.0]));
  assert_eq!(directions(&flush(&mut s)).len(), 1);
  // The node turning re-feeds exactly like the view turning (10 degrees
  // about y, well past the gate).
  s.set_transform(n, [0.0; 3], [0.0, 0.0872, 0.0, 0.9962], ONE).expect("turn");
  assert_eq!(directions(&flush(&mut s)).len(), 1);
}

#[test]
fn the_order_feed_gates_on_the_eye_move_and_the_projection() {
  let mut s = Spatial::new();
  // A node with a 2-unit box at the origin, the eye 10 away: the move gate
  // is 5% of the eye's distance to the box (9 units), 0.45.
  let n = s.create([0.0; 3], Q, ONE, true);
  s.set_bounds(n, Some([-1.0, -1.0, -1.0, 1.0, 1.0, 1.0])).expect("bounds");
  s.bind_sink(n, feed_sink(1, 7)).expect("sink");
  s.set_view(1, sort_view([0.0, 0.0, 10.0], [0.0, 0.0, -1.0]));
  assert_eq!(views(&flush(&mut s)).len(), 1);
  // A small move along the view, same direction: under the gate.
  s.set_view(1, sort_view([0.0, 0.0, 9.8], [0.0, 0.0, -1.0]));
  assert!(views(&flush(&mut s)).is_empty());
  // Past it: a write, with the same direction as before (the matrix's w
  // row is the view forward in the node frame, unmoved by translation).
  s.set_view(1, sort_view([0.0, 0.0, 9.0], [0.0, 0.0, -1.0]));
  let writes = flush(&mut s);
  assert_direction(&directions(&writes), [0.0, 0.0, -1.0]);
  // A projection change alone (zoom) re-feeds too.
  s.set_view(1, Some((view_at([0.0, 0.0, 9.0], [0.0, 0.0, -1.0]), proj(2.0, false))));
  assert_eq!(views(&flush(&mut s)).len(), 1);
  assert!(views(&flush(&mut s)).is_empty(), "parked: nothing re-feeds");
}

#[test]
fn the_order_view_is_the_node_model_to_clip_matrix() {
  let mut s = Spatial::new();
  // A node translated by (2, 3, 4) under a view looking down -z from 10:
  // the fed matrix maps the node's origin to the view-projection of
  // (2, 3, 4), and its w row is the forward direction scaled by nothing
  // but the node's rotation (identity here).
  let n = s.create([2.0, 3.0, 4.0], Q, ONE, true);
  s.bind_sink(n, feed_sink(1, 7)).expect("sink");
  let view = view_at([0.0, 0.0, 10.0], [0.0, 0.0, -1.0]);
  let p = proj(1.0, false);
  s.set_view(1, Some((view, p)));
  let fed = views(&flush(&mut s));
  assert_eq!(fed.len(), 1);
  let vp = math::multiply(p, view);
  let world = math::compose([2.0, 3.0, 4.0], Q, ONE);
  let want = math::multiply(vp, world);
  for k in 0..16 {
    assert!((fed[0][k] as f64 - want[k]).abs() < 1e-5, "element {k}: {} vs {}", fed[0][k], want[k]);
  }
}

#[test]
fn a_dropped_direction_write_stops_the_feed_but_keeps_the_sink() {
  let mut s = Spatial::new();
  let n = s.create([0.0; 3], Q, ONE, true);
  s.bind_sink(n, feed_sink(1, 7)).expect("sink");
  s.set_view(1, sort_view([0.0; 3], [0.0, 0.0, 1.0]));
  let mut out = Recorder { dead_directions: vec![1], ..Recorder::default() };
  s.flush(&mut out);
  assert_eq!(directions(&out.writes).len(), 1, "the write was attempted");
  // The feed is off: a full turn writes no direction, while the sink
  // itself still flows (the node move lands a params write).
  s.set_view(1, sort_view([0.0; 3], [1.0, 0.0, 0.0]));
  s.set_transform(n, [5.0, 0.0, 0.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  assert!(directions(&writes).is_empty());
  assert!(writes.iter().any(|w| matches!(w, Write::Params { target: 1, draw: 7, .. })));
}

// --- Render origin ---

/// The translation column of a recorded uModel, as the GPU got it.
fn translation(w: &Write) -> [f32; 3] {
  match w {
    Write::Params { model, .. } => [model[12], model[13], model[14]],
    other => panic!("expected params, got {other:?}"),
  }
}

#[test]
fn a_render_origin_makes_the_params_and_position_slots_relative() {
  let mut s = Spatial::new();
  let far = 1_000_000.0;
  let n = s.create([far + 1.0, 2.0, 3.0], Q, ONE, true);
  s.bind_sink(n, sink(7)).expect("sink");
  let slot =
    SharedSlotSink { target: 1, name: "uLightPos".to_string(), len: 3, index: 0, projection: Projection::Position };
  s.bind_shared_slot(n, slot).expect("slot");
  s.set_origin(1, [far, 0.0, 0.0]);
  let writes = flush(&mut s);
  // Exact in f32 where the absolute value (a million and one) is not.
  let m = writes.iter().find(|w| matches!(w, Write::Params { .. })).expect("params");
  assert_eq!(translation(m), [1.0, 2.0, 3.0]);
  assert!(writes.contains(&Write::Shared { target: 1, name: "uLightPos".to_string(), values: vec![1.0, 2.0, 3.0] }));
  // Another target without an origin gets the plain world upload.
  s.bind_sink(n, DrawSink { target: 2, ..sink(8) }).expect("sink");
  let writes = flush(&mut s);
  let m = writes.iter().find(|w| matches!(w, Write::Params { target: 2, .. })).expect("params");
  assert_eq!(translation(m), [(far + 1.0) as f32, 2.0, 3.0]);
}

#[test]
fn an_origin_change_shifts_the_written_entries_in_one_write() {
  let mut s = Spatial::new();
  let a = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  let b = s.create([2.0, 0.0, 0.0], Q, ONE, true);
  s.bind_sink(a, sink(7)).expect("sink");
  s.bind_sink(b, sink(8)).expect("sink");
  let slot =
    SharedSlotSink { target: 1, name: "uLightPos".to_string(), len: 3, index: 0, projection: Projection::Position };
  s.bind_shared_slot(a, slot).expect("slot");
  flush(&mut s);
  s.set_origin(1, [10.0, 0.0, 0.0]);
  // One shift for the entries, the slot restaged, no params rewrite.
  let writes = flush(&mut s);
  assert_eq!(
    writes,
    vec![
      Write::Shift { target: 1, draws: vec![7, 8], delta: [-10.0, 0.0, 0.0] },
      Write::Shared { target: 1, name: "uLightPos".to_string(), values: vec![-9.0, 0.0, 0.0] },
    ]
  );
  // Two changes between flushes sum into one shift.
  s.set_origin(1, [12.0, 0.0, 0.0]);
  s.set_origin(1, [15.0, 0.0, 0.0]);
  let writes = flush(&mut s);
  assert_eq!(writes[0], Write::Shift { target: 1, draws: vec![7, 8], delta: [-5.0, 0.0, 0.0] });
  // A move after the change writes relative to the new origin.
  s.set_transform(b, [17.0, 0.0, 0.0], Q, ONE).expect("move");
  let writes = flush(&mut s);
  assert_eq!(writes.len(), 1, "{writes:?}");
  assert_eq!(translation(&writes[0]), [2.0, 0.0, 0.0]);
  // A sink bound after the change, not yet written, is left out of the
  // shift and written relative to the new origin directly.
  let c = s.create([20.0, 0.0, 0.0], Q, ONE, true);
  s.bind_sink(c, sink(9)).expect("sink");
  s.set_origin(1, [20.0, 0.0, 0.0]);
  let writes = flush(&mut s);
  assert_eq!(writes[0], Write::Shift { target: 1, draws: vec![7, 8], delta: [-5.0, 0.0, 0.0] });
  let m = writes.iter().find(|w| matches!(w, Write::Params { draw: 9, .. })).expect("params");
  assert_eq!(translation(m), [0.0, 0.0, 0.0]);
  // Forgetting the view sends the origin back to zero: one more shift.
  s.set_view(1, None);
  let writes = flush(&mut s);
  assert_eq!(writes[0], Write::Shift { target: 1, draws: vec![7, 8, 9], delta: [20.0, 0.0, 0.0] });
}

#[test]
fn the_frustum_follows_the_origin() {
  // A view a million units out, its origin there: the same cube test as
  // at zero, with the boxes shifted into origin space in f64.
  let mut s = Spatial::new();
  let far = 1_000_000.0;
  let inside = s.create([far + 0.4, 0.0, 0.0], Q, ONE, true);
  s.set_bounds(inside, Some(UNIT)).expect("bounds");
  s.bind_sink(inside, sink(1)).expect("sink");
  let outside = s.create([far + 3.0, 0.0, 0.0], Q, ONE, true);
  s.set_bounds(outside, Some(UNIT)).expect("bounds");
  s.bind_sink(outside, sink(2)).expect("sink");
  s.set_origin(1, [far, 0.0, 0.0]);
  s.set_view(1, Some((cube_at(far), IDENTITY)));
  let writes = flush(&mut s);
  assert!(writes.contains(&Write::Count { target: 1, draw: 1, count: 1 }), "{writes:?}");
  // The outside entry stays at its created count of 0: nothing to write.
  assert!(!writes.iter().any(|w| matches!(w, Write::Count { draw: 2, .. })), "{writes:?}");
  // The LOD view's eye is where the camera is in the world.
  assert_eq!(s.lod_view_for_test(1).map(|v| v.eye), Some([far, 0.0, 0.0]));
}

#[test]
fn queries_hold_their_precision_far_from_the_origin() {
  // Translation invariance: the scene at zero and a million units out
  // answer the same ray, within f64.
  let far = [1_000_000.0, 2_000_000.0, -3_000_000.0];
  let mut at_zero = Spatial::new();
  let mut at_far = Spatial::new();
  for (s, off) in [(&mut at_zero, [0.0; 3]), (&mut at_far, far)] {
    let shape = s.create_shape(grid_shape(4)).expect("shape");
    let n = s.create([off[0] + 0.25, off[1], off[2] + 0.25], Q, ONE, true);
    s.set_shape(n, Some(shape)).expect("shape");
    flush(s);
  }
  let filter = QueryFilter::default();
  let hit0 = at_zero.raycast([1.3, 10.0, 2.7], [0.0, -1.0, 0.0], &filter).expect("ray")[0].clone();
  let hit1 =
    at_far.raycast([far[0] + 1.3, far[1] + 10.0, far[2] + 2.7], [0.0, -1.0, 0.0], &filter).expect("ray")[0].clone();
  for k in 0..3 {
    assert!((hit1.point[k] - far[k] - hit0.point[k]).abs() < 1e-6, "point {:?} vs {:?}", hit1.point, hit0.point);
  }
  assert!((hit1.distance - hit0.distance).abs() < 1e-6, "distance {} vs {}", hit1.distance, hit0.distance);
  assert_eq!(hit1.face, hit0.face);
}

// --- Cull boxes ---

fn boxes_written(writes: &[Write]) -> Vec<Vec<f32>> {
  writes
    .iter()
    .filter_map(|w| match w {
      Write::Boxes { boxes, .. } => Some(boxes.clone()),
      _ => None,
    })
    .collect()
}

#[test]
fn record_slots_stage_their_cull_boxes_in_the_record_frame() {
  use crate::gpu::{CellBox, CELL_BOX_FLOATS};
  let mut s = Spatial::new();
  // A 4 x 2 sprite at (12, 20) over a unit box, the buffer's records
  // relative to (10, 0, 0); declared before the bind.
  s.set_instance_origin(4, [10.0, 0.0, 0.0]);
  s.set_instance_boxes(4, true);
  let n = s.create([12.0, 20.0, 0.0], Q, [4.0, 2.0, 1.0], true);
  s.set_bounds(n, Some([-0.5, -0.5, -0.5, 0.5, 0.5, 0.5])).expect("bounds");
  s.set_instance_record(n, record(4, 1), None).expect("bind");
  let boxes = boxes_written(&flush(&mut s));
  assert_eq!(boxes.len(), 1);
  assert_eq!(boxes[0].len(), 2 * CELL_BOX_FLOATS);
  // Slot 0 is bound by nobody: empty. Slot 1 is the sprite's box.
  assert!(CellBox::read(&boxes[0], 0).is_empty());
  assert_eq!(CellBox::read(&boxes[0], 1), CellBox { bounds: [0.0, 19.0, -0.5, 4.0, 21.0, 0.5], px: 0.0 });
  // A screen floor alone republishes the box, with the reach it gives
  // the pose: the far corner (2, 1) at the scale that puts the 2-unit
  // axis on 6 px.
  s.set_screen_clamp(n, 6.0, 0.0).expect("floor");
  let boxes = boxes_written(&flush(&mut s));
  let want = 6.0 * 5f64.sqrt() / 2.0;
  assert!((CellBox::read(&boxes[0], 1).px as f64 - want).abs() < 1e-4, "{:?}", CellBox::read(&boxes[0], 1));
  // Hidden: the empty box.
  s.set_visible(n, false).expect("hide");
  let boxes = boxes_written(&flush(&mut s));
  assert!(CellBox::read(&boxes[0], 1).is_empty());
  // A buffer without boxes publishes none.
  let m = s.create([0.0; 3], Q, ONE, true);
  s.set_instance_record(m, record(5, 0), None).expect("bind");
  assert!(boxes_written(&flush(&mut s)).is_empty());
}

/// The clamp side by sampling, the oracle of `clamp_side`: the node's own
/// smaller side times the longest the unit circle of its own units maps to
/// through the 2x2 with the own scale divided out.
fn sampled_side(world: &Mat4, own: [f64; 3]) -> f64 {
  const SAMPLES: usize = 20000;
  let (u, v) = ([world[0] / own[0].abs(), world[1] / own[0].abs()], [world[4] / own[1].abs(), world[5] / own[1].abs()]);
  let mut stretch = 0.0f64;
  for k in 0..SAMPLES {
    let t = std::f64::consts::PI * k as f64 / SAMPLES as f64;
    stretch = stretch.max((u[0] * t.cos() + v[0] * t.sin()).hypot(u[1] * t.cos() + v[1] * t.sin()));
  }
  own[0].abs().min(own[1].abs()) * stretch
}

/// The reach a floor of `floor` px gives a box under a world matrix, by
/// the drawn quad itself: each plane corner through the 2x2 at the scale
/// that puts the sampled clamp side on the floor.
fn drawn_reach(floor: f64, b: [f64; 6], world: &Mat4, own: [f64; 3]) -> f64 {
  let mut far = 0.0f64;
  for (x, y) in [(b[0], b[1]), (b[3], b[1]), (b[0], b[4]), (b[3], b[4])] {
    far = far.max((world[0] * x + world[4] * y).hypot(world[1] * x + world[5] * y));
  }
  far * floor / sampled_side(world, own)
}

/// Equal within the sampled oracle's slack (relative).
fn close_reach(got: f64, want: f64) -> bool {
  (got - want).abs() <= 1e-6 * want.abs().max(1.0)
}

#[test]
fn a_screen_floor_reaches_by_the_posed_bound_under_any_frame() {
  use crate::gpu::CellBox;
  const FLOOR: f64 = 10.0;
  const CENTERED: [f64; 6] = [-0.5, -0.5, -0.5, 0.5, 0.5, 0.5];
  // An anchor at the left bottom corner: the box about it.
  const ANCHORED: [f64; 6] = [0.0, -1.0, -0.5, 1.0, 0.0, 0.5];
  // Every sprite's own size.
  const OWN: [f64; 3] = [4.0, 2.0, 1.0];
  let half = std::f64::consts::PI / 12.0;
  let turn = [0.0, 0.0, half.sin(), half.cos()];
  let mut s = Spatial::new();
  s.set_instance_boxes(4, true);
  let root = s.create([0.0; 3], Q, ONE, true);
  let uniform = s.create([0.0; 3], Q, [3.0, 3.0, 1.0], true);
  let wide = s.create([0.0; 3], Q, [4.0, 1.0, 1.0], true);
  let shear = s.create([0.0; 3], Q, [2.0, 1.0, 1.0], true);
  for g in [uniform, wide, shear] {
    s.set_parent(g, Some(root)).expect("parent");
  }
  // (parent, turn, box, the reach by hand or None for the oracle alone).
  // The side is the own smaller side 2 times the frame's largest stretch:
  // 1 at the root, 3 under the uniform frame, 4 under the wide one.
  let cases = [
    (root, Q, CENTERED, Some(FLOOR * 5f64.sqrt() / 2.0)),
    (root, Q, ANCHORED, Some(FLOOR * 20f64.sqrt() / 2.0)),
    (uniform, Q, CENTERED, Some(FLOOR * 5f64.sqrt() / 2.0)),
    (wide, Q, CENTERED, Some(FLOOR * 65f64.sqrt() / 8.0)),
    (wide, Q, ANCHORED, Some(FLOOR * 260f64.sqrt() / 8.0)),
    (shear, turn, CENTERED, None),
    (shear, turn, ANCHORED, None),
  ];
  let mut nodes = Vec::new();
  for (slot, (parent, rotation, bounds, _)) in cases.iter().enumerate() {
    let n = s.create([1.0, 2.0, 0.0], *rotation, OWN, true);
    s.set_parent(n, Some(*parent)).expect("parent");
    s.set_bounds(n, Some(*bounds)).expect("bounds");
    s.set_screen_clamp(n, FLOOR, 0.0).expect("floor");
    s.set_instance_record(n, record(4, slot as u32), None).expect("bind");
    nodes.push(n);
  }
  let reach_of =
    |s: &Spatial, k: usize, own: [f64; 3]| drawn_reach(FLOOR, cases[k].2, &s.world(nodes[k]).expect("world"), own);
  let boxes = boxes_written(&flush(&mut s));
  for (slot, (_, _, _, by_hand)) in cases.iter().enumerate() {
    let want = reach_of(&s, slot, OWN);
    if let Some(h) = by_hand {
      assert!(close_reach(want, *h), "case {slot}: the oracle {want} vs by hand {h}");
    }
    let got = CellBox::read(&boxes[0], slot).px as f64;
    assert!((got - want).abs() < 1e-3, "case {slot}: staged reach {got} vs {want}");
  }
  // The pick's radius is the largest.
  let widest = (0..cases.len()).map(|k| reach_of(&s, k, OWN)).fold(0.0, f64::max);
  assert!(close_reach(s.screen_reach(root).expect("reach"), widest));
  // A hidden frame's nodes do not count; nor do another root's.
  let other = s.create([0.0; 3], Q, ONE, true);
  let far = s.create([0.0; 3], Q, [100.0, 1.0, 1.0], true);
  s.set_parent(far, Some(other)).expect("parent");
  s.set_bounds(far, Some(CENTERED)).expect("bounds");
  s.set_screen_clamp(far, FLOOR, 0.0).expect("floor");
  s.set_visible(wide, false).expect("hide");
  let want = [0usize, 1, 2, 5, 6].map(|k| reach_of(&s, k, OWN)).into_iter().fold(0.0, f64::max);
  assert!(close_reach(s.screen_reach(root).expect("reach"), want));
  assert!(s.screen_reach(other).expect("reach") > want, "the other root sees its own node");
  // The reach is of the staged pose: after the flush that stages a write,
  // the sprite's own height thinned 8 times takes the side down with it.
  const THIN: [f64; 3] = [4.0, 0.25, 1.0];
  s.set_transform(nodes[6], [1.0, 2.0, 0.0], turn, THIN).expect("thin");
  flush(&mut s);
  let thinned = reach_of(&s, 6, THIN);
  assert!(thinned > want && close_reach(s.screen_reach(root).expect("reach"), thinned));
  // A floor without a bound reaches nothing; a floor of 0 leaves the set.
  let bare = s.create([0.0; 3], Q, OWN, true);
  s.set_parent(bare, Some(other)).expect("parent");
  s.set_screen_clamp(bare, FLOOR, 0.0).expect("floor");
  s.set_instance_record(bare, record(4, cases.len() as u32), None).expect("bind");
  let boxes = boxes_written(&flush(&mut s));
  assert_eq!(CellBox::read(boxes.last().expect("boxes"), cases.len()).px, 0.0);
  s.set_screen_clamp(far, 0.0, 0.0).expect("off");
  assert_eq!(s.screen_reach(other).expect("reach"), 0.0);
  // A destroyed node leaves the set.
  s.set_visible(wide, true).expect("show");
  s.destroy(nodes[4]).expect("destroy");
  let left = [0usize, 1, 2, 3, 5].map(|k| reach_of(&s, k, OWN)).into_iter().fold(thinned, f64::max);
  assert!(close_reach(s.screen_reach(root).expect("reach"), left));
  assert!(s.set_screen_clamp(nodes[0], -1.0, 0.0).is_err() && s.set_screen_clamp(nodes[0], f64::NAN, 0.0).is_err());
}

#[test]
fn record_declarations_outlive_the_group_until_the_buffer_goes() {
  use crate::gpu::{CellBox, CELL_BOX_FLOATS};
  let mut s = Spatial::new();
  s.set_instance_origin(4, [10.0, 0.0, 0.0]);
  s.set_instance_boxes(4, true);
  let bounds = Some([-0.5, -0.5, -0.5, 0.5, 0.5, 0.5]);
  let first = s.create([12.0, 0.0, 0.0], Q, ONE, true);
  s.set_bounds(first, bounds).expect("bounds");
  s.set_instance_record(first, record(4, 0), None).expect("bind");
  flush(&mut s);
  // Every record leaves: the group drops with its last write.
  s.destroy(first).expect("destroy");
  flush(&mut s);
  // A new bind's group still stages boxes, in the declared frame.
  let second = s.create([12.0, 0.0, 0.0], Q, ONE, true);
  s.set_bounds(second, bounds).expect("bounds");
  s.set_instance_record(second, record(4, 0), None).expect("bind");
  let boxes = boxes_written(&flush(&mut s));
  assert_eq!(boxes.len(), 1);
  assert_eq!(boxes[0].len(), CELL_BOX_FLOATS);
  assert_eq!(CellBox::read(&boxes[0], 0).bounds, [1.5, -0.5, -0.5, 2.5, 0.5, 0.5]);
  // The buffer destroyed: a later group over its id declares nothing.
  s.destroy(second).expect("destroy");
  flush(&mut s);
  s.forget_buffer(4);
  let third = s.create([0.0; 3], Q, ONE, true);
  s.set_instance_record(third, record(4, 0), None).expect("bind");
  assert!(boxes_written(&flush(&mut s)).is_empty());
}

#[test]
fn a_cull_feed_writes_on_every_view_change() {
  let mut s = Spatial::new();
  let n = s.create([0.0; 3], Q, ONE, true);
  s.bind_sink(n, DrawSink { view_feed: Some(ViewFeed::Cull), ..feed_sink(1, 7) }).expect("sink");
  s.set_view(1, sort_view([0.0, 0.0, 10.0], [0.0, 0.0, -1.0]));
  assert_eq!(views(&flush(&mut s)).len(), 1);
  // A move far under the depth feed's gates still feeds a cell entry.
  s.set_view(1, sort_view([0.01, 0.0, 10.0], [0.0, 0.0, -1.0]));
  assert_eq!(views(&flush(&mut s)).len(), 1);
  assert!(views(&flush(&mut s)).is_empty(), "parked: nothing re-feeds");
}

// --- billboard bounds: the box the core derives from the pose ---

use crate::spatial::{inverse_affine, Billboard, BillboardMode, Bound};

/// A centered quad, the default sprite anchor.
const CENTERED: [f64; 4] = [-0.5, -0.5, 0.5, 0.5];
/// A quad that stands on its position (a sprite anchored at its feet).
const STANDING: [f64; 4] = [-0.5, 0.0, 0.5, 1.0];
/// A quad whose anchor lies under it (an anchor y outside the quad).
const FLOATING: [f64; 4] = [-0.5, 0.5, 0.5, 1.5];
/// Slack for box comparisons after f64 matrix products.
const BOX_EPS: f64 = 1e-9;
/// Slack for a query's contact (time, depth, normal) against its closed
/// form: f64 arithmetic over a few products.
const CONTACT_EPS: f64 = 1e-9;
/// Slack for a staged cell box, which the record frame narrows to f32.
const CELL_EPS: f64 = 1e-4;
/// Slack for a sampled quad corner against its derived box.
const CORNER_EPS: f64 = 1e-9;

fn billboard(rect: [f64; 4], mode: BillboardMode) -> Option<Billboard> {
  Some(Billboard { rect, mode })
}

fn box_close(a: [f64; 6], b: [f64; 6]) -> bool {
  a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() < BOX_EPS)
}

fn world_box_of(s: &Spatial, n: NodeId) -> [f64; 6] {
  s.world_box_of(n).expect("alive").expect("the node has a box")
}

/// The world box `posed` gives for a billboard bound under the node's
/// world now: the box about the position, shifted there.
fn posed_now(s: &Spatial, n: NodeId, b: Billboard) -> [f64; 6] {
  let w = s.world(n).expect("world");
  let (bx, frame) = Bound::Billboard(b).posed(&w);
  [bx[0] + frame[12], bx[1] + frame[13], bx[2] + frame[14], bx[3] + frame[12], bx[4] + frame[13], bx[5] + frame[14]]
}

fn ray_hits(s: &mut Spatial, origin: [f64; 3], direction: [f64; 3]) -> Vec<NodeId> {
  s.raycast(origin, direction, &QueryFilter::default()).expect("raycast").into_iter().map(|h| h.node).collect()
}

fn sphere(center: [f64; 3], radius: f64) -> Volume {
  Volume::Capsule { a: center, b: center, radius }
}

#[test]
fn a_full_billboard_is_the_cube_of_its_world_column_lengths() {
  let mut s = Spatial::new();
  let parent = s.create([1.0, 2.0, 3.0], Q, [4.0, 1.0, 1.0], true);
  let child = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(child, Some(parent)).expect("parent");
  s.set_billboard_bounds(child, billboard(CENTERED, BillboardMode::Full)).expect("bounds");
  flush(&mut s);
  // w = 4, h = 1: the cube of hypot(0.5 * 4, 0.5 * 1) about the position.
  let r = 2.0f64.hypot(0.5);
  assert!(box_close(world_box_of(&s, child), [1.0 - r, 2.0 - r, 3.0 - r, 1.0 + r, 2.0 + r, 3.0 + r]));
  // The old rule, a local box of the sprite's OWN scale carried by the
  // parent, is narrower on y and z, where a rolled camera turns the quad's
  // 4-wide axis.
  let old = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(old, Some(parent)).expect("parent");
  let k = 0.5f64.hypot(0.5);
  s.set_bounds(old, Some([-k, -k, -k, k, k, k])).expect("bounds");
  flush(&mut s);
  let o = world_box_of(&s, old);
  assert!(o[4] - o[1] < 2.0 * r && o[5] - o[2] < 2.0 * r, "old {o:?} against r {r}");
}

#[test]
fn a_collapsed_axis_keeps_a_billboard_box_and_its_ray() {
  for scale in [[1.0, 1.0, 0.0], [0.0, 1.0, 1.0], [1.0, 0.0, 1.0]] {
    let mut s = Spatial::new();
    let n = s.create([0.0, 0.0, -5.0], Q, scale, true);
    s.set_billboard_bounds(n, billboard(CENTERED, BillboardMode::Full)).expect("bounds");
    flush(&mut s);
    let b = world_box_of(&s, n);
    assert!(b.iter().all(|v| v.is_finite()), "{scale:?}: {b:?}");
    let r = (0.5 * scale[0]).hypot(0.5 * scale[1]);
    assert!(box_close(b, [-r, -r, -5.0 - r, r, r, -5.0 + r]), "{scale:?}: {b:?}");
    assert_eq!(ray_hits(&mut s, [0.0; 3], [0.0, 0.0, -1.0]), vec![n], "{scale:?}: through the cube");
    assert!(ray_hits(&mut s, [r + 0.1, 0.0, 0.0], [0.0, 0.0, -1.0]).is_empty(), "{scale:?}: beside it");
  }
}

#[test]
fn a_billboard_box_follows_a_scale_the_core_animates() {
  use crate::motion::{Curve, TransitionSpec};
  use crate::spatial::NodeTransitionConfig;
  const STEP_MS: f64 = 16.0;
  const DURATION_MS: f64 = 100.0;
  let spec = TransitionSpec::Tween { duration_ms: DURATION_MS as f32, curve: Curve::Linear };
  let mut s = Spatial::new();
  let group = s.create([0.0; 3], Q, ONE, true);
  let sprite = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(sprite, Some(group)).expect("parent");
  let bb = Billboard { rect: STANDING, mode: BillboardMode::FixedY };
  s.set_billboard_bounds(sprite, Some(bb)).expect("bounds");
  s.set_node_transition(group, Some(NodeTransitionConfig { all: Some(spec.into()), ..Default::default() }))
    .expect("config");
  s.set_transition_now(0.0);
  flush(&mut s);
  s.write_transform(group, [0.0; 3], Q, [1.0, 2.0, 1.0]).expect("write");
  s.advance_transitions();
  s.start_transitions();
  flush(&mut s);
  let mut heights = Vec::new();
  let mut t = 0.0;
  while t < DURATION_MS + STEP_MS {
    t += STEP_MS;
    s.set_transition_now(t);
    s.advance_transitions();
    flush(&mut s);
    let b = world_box_of(&s, sprite);
    assert!(box_close(b, posed_now(&s, sprite, bb)), "at {t}: {b:?}");
    heights.push(b[4]);
  }
  assert!(heights.first().is_some_and(|h| *h > 1.0 && *h < 2.0), "in flight: {heights:?}");
  assert_eq!(heights.last().copied(), Some(2.0), "settled: {heights:?}");
}

#[test]
fn a_fixed_y_column_reaches_the_position_height() {
  let mut s = Spatial::new();
  let n = s.create([0.0, 10.0, 0.0], Q, [1.0, 2.0, 1.0], true);
  s.set_billboard_bounds(n, billboard(FLOATING, BillboardMode::FixedY)).expect("bounds");
  flush(&mut s);
  // The quad spans 1 to 3 above the position; a ceiling shrinks it toward
  // the position, so the column starts at the position's height.
  assert!(box_close(world_box_of(&s, n), [-0.5, 10.0, -0.5, 0.5, 13.0, 0.5]));
  // Hanging under the position the column reaches up to it.
  s.set_billboard_bounds(n, billboard([-0.5, -1.5, 0.5, -0.5], BillboardMode::FixedY)).expect("bounds");
  flush(&mut s);
  assert!(box_close(world_box_of(&s, n), [-0.5, 7.0, -0.5, 0.5, 10.0, 0.5]));
}

#[test]
fn a_singular_world_is_a_miss_for_the_queries_that_need_its_inverse() {
  assert!(inverse_affine(&compose([1.0, 2.0, 3.0], Q, [1.0, 1.0, 0.0])).is_none(), "a zero determinant");
  let mut nan = IDENTITY;
  nan[0] = f64::NAN;
  assert!(inverse_affine(&nan).is_none(), "a NaN determinant");
  let m = compose([1.0, 2.0, 3.0], Q, [2.0, 4.0, 8.0]);
  let inv = inverse_affine(&m).expect("invertible");
  assert!(box_close(
    [multiply(inv, m)[0], multiply(inv, m)[5], multiply(inv, m)[10], multiply(inv, m)[12], 0.0, 0.0],
    [1.0, 1.0, 1.0, 0.0, 0.0, 0.0]
  ));
  assert_eq!(inv, math::invert_affine(&m), "the same answer as the solvers' inverse where one exists");

  let mut s = Spatial::new();
  let boxed = s.create([0.0, 0.0, -5.0], Q, [1.0, 1.0, 0.0], true);
  s.set_bounds(boxed, Some([-0.5, -0.5, -0.5, 0.5, 0.5, 0.5])).expect("bounds");
  let shaped = s.create([10.0, 0.0, -5.0], Q, [1.0, 1.0, 0.0], true);
  let shape = s.create_shape(quad_shape(false)).expect("shape");
  s.set_shape(shaped, Some(shape)).expect("shape");
  flush(&mut s);
  assert!(ray_hits(&mut s, [0.0; 3], [0.0, 0.0, -1.0]).is_empty(), "a flat box answers no ray");
  assert!(ray_hits(&mut s, [10.0, 0.0, 0.0], [0.0, 0.0, -1.0]).is_empty(), "a flat shape answers no ray");
  // No solid contact: a sphere at the flat box's center is not pushed out
  // of an inside it has not got, and its faces still answer as
  // triangles, the push out of the plane.
  let hits = s.overlap(&sphere([0.0, 0.0, -5.0], 0.25), &QueryFilter::default()).expect("overlap");
  assert_eq!(hits.len(), 1);
  assert_eq!(hits[0].node, boxed);
  assert!(
    (hits[0].normal[2].abs() - 1.0).abs() < CONTACT_EPS && (hits[0].depth - 0.25).abs() < CONTACT_EPS,
    "{:?}",
    hits[0]
  );
  let hits = s.sweep(&sphere([0.0, 0.0, -3.0], 0.25), [0.0, 0.0, -4.0], &QueryFilter::default()).expect("sweep");
  assert_eq!(hits.iter().map(|h| h.node).collect::<Vec<_>>(), vec![boxed]);
  assert!((hits[0].time - 1.75 / 4.0).abs() < CONTACT_EPS, "the plane stops it: {:?}", hits[0]);
  // A shaped node carries the volume into its frame: no inverse, a miss.
  assert!(s.overlap(&sphere([10.0, 0.0, -5.0], 0.25), &QueryFilter::default()).expect("overlap").is_empty());
}

#[test]
fn a_fixed_y_billboard_collides_as_its_column() {
  let mut s = Spatial::new();
  let tree = s.create([0.0; 3], Q, [1.0, 3.0, 1.0], true);
  s.set_billboard_bounds(tree, billboard(STANDING, BillboardMode::FixedY)).expect("bounds");
  flush(&mut s);
  assert!(box_close(world_box_of(&s, tree), [-0.5, 0.0, -0.5, 0.5, 3.0, 0.5]));
  // Beside the column, inside the cube a full billboard would be.
  let beside = Volume::Capsule { a: [1.5, 0.5, 0.0], b: [1.5, 2.5, 0.0], radius: 0.25 };
  assert!(s.overlap(&beside, &QueryFilter::default()).expect("overlap").is_empty());
  assert!(ray_hits(&mut s, [1.5, 1.0, 5.0], [0.0, 0.0, -1.0]).is_empty(), "a ray beside the column");
  assert!(ray_hits(&mut s, [0.0, -0.5, 5.0], [0.0, 0.0, -1.0]).is_empty(), "a ray under its feet");
  s.set_billboard_bounds(tree, billboard(STANDING, BillboardMode::Full)).expect("bounds");
  flush(&mut s);
  assert_eq!(s.overlap(&beside, &QueryFilter::default()).expect("overlap").len(), 1, "the cube reaches it");
  s.set_billboard_bounds(tree, billboard(STANDING, BillboardMode::FixedY)).expect("bounds");
  flush(&mut s);
  // A body walking at the trunk stops at the column's face: x = -0.5.
  let hits = s.sweep(&sphere([-3.0, 1.5, 0.0], 0.25), [5.0, 0.0, 0.0], &QueryFilter::default()).expect("sweep");
  assert_eq!(hits.iter().map(|h| h.node).collect::<Vec<_>>(), vec![tree]);
  assert!((hits[0].time - 2.25 / 5.0).abs() < CONTACT_EPS, "{:?}", hits[0]);
  assert!((hits[0].normal[0] + 1.0).abs() < CONTACT_EPS, "{:?}", hits[0]);
}

#[test]
fn a_billboard_box_does_not_turn_and_reads_absolute_lengths() {
  let half = std::f64::consts::FRAC_PI_4 / 2.0;
  let q45 = [0.0, 0.0, half.sin(), half.cos()];
  let mut s = Spatial::new();
  let still = s.create([0.0; 3], Q, [2.0, 1.0, 1.0], true);
  let turned = s.create([0.0; 3], q45, [2.0, 1.0, 1.0], true);
  for n in [still, turned] {
    s.set_billboard_bounds(n, billboard(STANDING, BillboardMode::FixedY)).expect("bounds");
  }
  flush(&mut s);
  assert!(box_close(world_box_of(&s, still), world_box_of(&s, turned)), "a turn changes no column length");
  assert_eq!(ray_hits(&mut s, [0.0, 0.5, 5.0], [0.0, 0.0, -1.0]).len(), 2);
  // An off-center rect under a mirrored scale: the reach is the larger
  // edge times the absolute length.
  let mirrored = s.create([0.0; 3], Q, [-2.0, -1.0, 1.0], true);
  let rect = [-0.2, -1.0, 0.8, 0.0];
  s.set_billboard_bounds(mirrored, billboard(rect, BillboardMode::FixedY)).expect("bounds");
  flush(&mut s);
  assert!(box_close(world_box_of(&s, mirrored), [-1.6, -1.0, -1.6, 1.6, 0.0, 1.6]));
  s.set_billboard_bounds(mirrored, billboard(rect, BillboardMode::Full)).expect("bounds");
  flush(&mut s);
  let r = 1.6f64.hypot(1.0);
  assert!(box_close(world_box_of(&s, mirrored), [-r, -r, -r, r, r, r]));
}

#[test]
fn a_sheared_world_bounds_a_billboard_by_its_column_lengths() {
  let half = std::f64::consts::FRAC_PI_4 / 2.0;
  let q45 = [0.0, 0.0, half.sin(), half.cos()];
  let mut s = Spatial::new();
  let parent = s.create([0.0; 3], Q, [2.0, 1.0, 1.0], true);
  let child = s.create([0.0; 3], q45, ONE, true);
  s.set_parent(child, Some(parent)).expect("parent");
  s.set_billboard_bounds(child, billboard(CENTERED, BillboardMode::Full)).expect("bounds");
  flush(&mut s);
  let w = s.world(child).expect("world");
  // The columns are no longer at right angles; each is sqrt(2.5) long.
  let (lx, ly) = ((w[0] * w[0] + w[1] * w[1]).sqrt(), (w[4] * w[4] + w[5] * w[5]).sqrt());
  assert!((lx - 2.5f64.sqrt()).abs() < BOX_EPS && (ly - 2.5f64.sqrt()).abs() < BOX_EPS);
  let r = (0.5 * lx).hypot(0.5 * ly);
  assert!(box_close(world_box_of(&s, child), [-r, -r, -r, r, r, r]));
}

#[test]
fn one_bound_per_node_and_the_rect_is_checked() {
  let mut s = Spatial::new();
  let n = s.create([0.0, 0.0, -5.0], Q, ONE, true);
  s.set_bounds(n, Some([-0.1, -0.1, -0.1, 0.1, 0.1, 0.1])).expect("bounds");
  s.set_billboard_bounds(n, billboard(CENTERED, BillboardMode::Full)).expect("billboard");
  flush(&mut s);
  let r = 0.5f64.hypot(0.5);
  assert!(box_close(world_box_of(&s, n), [-r, -r, -5.0 - r, r, r, -5.0 + r]), "the billboard replaced the box");
  s.set_bounds(n, Some([-0.1, -0.1, -0.1, 0.1, 0.1, 0.1])).expect("bounds");
  flush(&mut s);
  assert!(box_close(world_box_of(&s, n), [-0.1, -0.1, -5.1, 0.1, 0.1, -4.9]), "the box replaced the billboard");
  assert!(ray_hits(&mut s, [0.3, 0.0, 0.0], [0.0, 0.0, -1.0]).is_empty());
  s.set_billboard_bounds(n, billboard(CENTERED, BillboardMode::Full)).expect("billboard");
  flush(&mut s);
  assert_eq!(ray_hits(&mut s, [0.3, 0.0, 0.0], [0.0, 0.0, -1.0]), vec![n]);
  // None in either clears the bound and takes the node out of the index.
  s.set_bounds(n, None).expect("clear");
  flush(&mut s);
  assert_eq!(s.world_box_of(n).expect("alive"), None);
  assert!(ray_hits(&mut s, [0.0; 3], [0.0, 0.0, -1.0]).is_empty());
  s.set_billboard_bounds(n, billboard(CENTERED, BillboardMode::Full)).expect("billboard");
  flush(&mut s);
  s.set_billboard_bounds(n, None).expect("clear");
  flush(&mut s);
  assert!(ray_hits(&mut s, [0.0; 3], [0.0, 0.0, -1.0]).is_empty());
  // The rect: four finite numbers, x0 <= x1 and y0 <= y1.
  for rect in [[f64::NAN, 0.0, 1.0, 1.0], [0.0, 0.0, f64::INFINITY, 1.0], [1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 1.0, 0.0]] {
    assert!(s.set_billboard_bounds(n, billboard(rect, BillboardMode::Full)).is_err(), "{rect:?}");
  }
  // A shaped node's box is its shape's.
  let shape = s.create_shape(quad_shape(false)).expect("shape");
  s.set_shape(n, Some(shape)).expect("shape");
  assert!(s.set_billboard_bounds(n, billboard(CENTERED, BillboardMode::Full)).is_err());
  assert!(s.set_billboard_bounds(n, None).is_err());
  assert_eq!(BillboardMode::from_name("fixed-y"), Some(BillboardMode::FixedY));
  assert_eq!(BillboardMode::from_name(BillboardMode::Full.name()), Some(BillboardMode::Full));
  assert_eq!(BillboardMode::from_name("y"), None);
}

#[test]
fn a_billboard_on_a_record_buffer_stages_its_world_box() {
  use crate::gpu::CellBox;
  let mut s = Spatial::new();
  let bb = Billboard { rect: STANDING, mode: BillboardMode::FixedY };
  // Records relative to an origin.
  s.set_instance_origin(4, [10.0, 0.0, 0.0]);
  s.set_instance_boxes(4, true);
  let free = s.create([12.0, 1.0, 0.0], Q, [1.0, 3.0, 1.0], true);
  s.set_billboard_bounds(free, Some(bb)).expect("bounds");
  s.set_instance_record(free, matrix(4, 0), None).expect("bind");
  let boxes = boxes_written(&flush(&mut s));
  let w = posed_now(&s, free, bb);
  let want = [w[0] - 10.0, w[1], w[2], w[3] - 10.0, w[4], w[5]].map(|v| v as f32);
  assert_eq!(CellBox::read(&boxes[0], 0).bounds, want);
  // Records relative to a scaled, turned anchor: the world box carried by
  // the anchor's inverse holds the world box's corners.
  let half = std::f64::consts::FRAC_PI_4 / 2.0;
  let anchor = s.create([5.0, 0.0, 0.0], [0.0, half.sin(), 0.0, half.cos()], [2.0, 2.0, 2.0], true);
  let inst = s.create([1.0, 0.0, 0.0], Q, [1.0, 1.5, 1.0], true);
  s.set_parent(inst, Some(anchor)).expect("parent");
  s.set_instance_boxes(6, true);
  s.set_billboard_bounds(inst, Some(bb)).expect("bounds");
  s.set_instance_record(inst, matrix(6, 0), Some(anchor)).expect("bind");
  let boxes = boxes_written(&flush(&mut s));
  let got = CellBox::read(&boxes[0], 0).bounds;
  let world = posed_now(&s, inst, bb);
  let inv = math::invert_affine(&s.world(anchor).expect("world"));
  for k in 0..8 {
    let corner = [
      if k & 1 != 0 { world[3] } else { world[0] },
      if k & 2 != 0 { world[4] } else { world[1] },
      if k & 4 != 0 { world[5] } else { world[2] },
    ];
    let p = crate::spatial::transform_point(&inv, corner);
    for a in 0..3 {
      assert!(got[a] as f64 - CELL_EPS <= p[a] && p[a] <= got[a + 3] as f64 + CELL_EPS, "corner {k} {p:?} in {got:?}");
    }
  }
}

/// A deterministic stream of numbers in [0, 1) (xorshift64*), so the
/// sampled cameras are the same on every run.
struct Samples(u64);

impl Samples {
  fn next(&mut self) -> f64 {
    self.0 ^= self.0 >> 12;
    self.0 ^= self.0 << 25;
    self.0 ^= self.0 >> 27;
    (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1u64 << 53) as f64
  }
  fn range(&mut self, lo: f64, hi: f64) -> f64 {
    lo + self.next() * (hi - lo)
  }
  fn unit(&mut self) -> [f64; 3] {
    loop {
      let v = [self.range(-1.0, 1.0), self.range(-1.0, 1.0), self.range(-1.0, 1.0)];
      let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
      if l > 0.1 && l <= 1.0 {
        return [v[0] / l, v[1] / l, v[2] / l];
      }
    }
  }
}

#[test]
fn the_drawn_quad_lies_in_the_box_for_every_sampled_camera() {
  // The sprite vertex stages (packages/3d/src/material.ts): a corner is
  // center + right * x * w + up * y * h, times a ceiling's shrink in
  // (0, 1]; "full" takes any orthonormal right and up (a rolled camera),
  // "fixed-y" a horizontal right and world up.
  const CASES: usize = 20_000;
  let mut rng = Samples(0x9e37_79b9_7f4a_7c15);
  for _ in 0..CASES {
    // Any affine world: three random columns and a position.
    let mut m = IDENTITY;
    for c in 0..3 {
      let len = rng.range(0.0, 5.0);
      let d = rng.unit();
      m[c * 4] = d[0] * len;
      m[c * 4 + 1] = d[1] * len;
      m[c * 4 + 2] = d[2] * len;
    }
    let pos = [rng.range(-10.0, 10.0), rng.range(-10.0, 10.0), rng.range(-10.0, 10.0)];
    m[12..15].copy_from_slice(&pos);
    let (ax, ay) = (rng.range(-1.0, 2.0), rng.range(-1.0, 2.0));
    let rect = [-ax, ay - 1.0, 1.0 - ax, ay];
    let shrink = if rng.next() < 0.3 { rng.next() } else { 1.0 };
    let w = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
    let h = (m[4] * m[4] + m[5] * m[5] + m[6] * m[6]).sqrt();
    let right = rng.unit();
    let other = rng.unit();
    let up = {
      let c = [
        right[1] * other[2] - right[2] * other[1],
        right[2] * other[0] - right[0] * other[2],
        right[0] * other[1] - right[1] * other[0],
      ];
      let u = [c[1] * right[2] - c[2] * right[1], c[2] * right[0] - c[0] * right[2], c[0] * right[1] - c[1] * right[0]];
      let l = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
      [u[0] / l, u[1] / l, u[2] / l]
    };
    let yaw = rng.range(0.0, std::f64::consts::TAU);
    let flat = [yaw.cos(), 0.0, yaw.sin()];
    for (mode, r, u) in [(BillboardMode::Full, right, up), (BillboardMode::FixedY, flat, [0.0, 1.0, 0.0])] {
      let (b, frame) = Bound::Billboard(Billboard { rect, mode }).posed(&m);
      assert_eq!(frame[12..15], pos);
      for x in [rect[0], rect[2]] {
        for y in [rect[1], rect[3]] {
          let (px, py) = (x * w * shrink, y * h * shrink);
          let p = [r[0] * px + u[0] * py, r[1] * px + u[1] * py, r[2] * px + u[2] * py];
          for a in 0..3 {
            assert!(b[a] - CORNER_EPS <= p[a] && p[a] <= b[a + 3] + CORNER_EPS, "{mode:?} corner {p:?} outside {b:?}");
          }
        }
      }
    }
  }
}

// --- Singularity relative to the axis lengths ---

/// A 2d sprite's index column, as `@solidrt/2d` sets it.
const COLUMN: [f64; 6] = [-0.5, -0.5, -1e4, 0.5, 0.5, 1e4];
/// The collapsed frames: a turn for the group and one for the child per
/// case, as a probe of the review swept them.
const TURNED_CASES: usize = 40;

fn about_z(angle: f64) -> [f64; 4] {
  [0.0, 0.0, (angle / 2.0).sin(), (angle / 2.0).cos()]
}

/// The plane determinant over the product of the plane column lengths.
fn plane_ratio(m: &Mat4) -> f64 {
  (m[0] * m[5] - m[1] * m[4]).abs() / (m[0].hypot(m[1]) * m[4].hypot(m[5]))
}

/// A sprite turned under a group `{ rotation, scale: [sx, 1] }`, itself
/// under a turned group when `above` (the case where the collapse sits
/// below a turn): the world, the record's staged box and the ray at the
/// sprite's position.
fn turned_case(k: usize, sx: f64, above: bool) -> (Mat4, bool, bool) {
  use crate::gpu::CellBox;
  let mut s = Spatial::new();
  s.set_instance_boxes(4, true);
  let top = s.create([10.0, 20.0, 0.0], about_z(0.3 + k as f64 * 0.05), ONE, true);
  let (group_turn, group_at) = if above { (0.0, [3.0, 1.0, 0.0]) } else { (0.1 + k as f64 * 0.07, [0.0; 3]) };
  let group = s.create(group_at, about_z(group_turn), [sx, 1.0, 1.0], true);
  if above {
    s.set_parent(group, Some(top)).expect("parent");
  }
  let sprite = s.create([0.0; 3], about_z(0.4 + k as f64 * 0.03), [16.0, 16.0, 1.0], true);
  s.set_parent(sprite, Some(group)).expect("parent");
  s.set_bounds(sprite, Some(COLUMN)).expect("bounds");
  s.set_instance_record(sprite, record(4, 0), None).expect("bind");
  let boxes = boxes_written(&flush(&mut s));
  let world = s.world(sprite).expect("world");
  let empty = CellBox::read(&boxes[0], 0).is_empty();
  let hit = !ray_hits(&mut s, [world[12], world[13], -1e5], [0.0, 0.0, 1.0]).is_empty();
  (world, empty, hit)
}

#[test]
fn a_collapsed_frame_is_singular_through_any_turn() {
  // An honest small scale: what an app may reach on purpose.
  const HONEST: f64 = 1e-6;
  let mut noise = 0.0f64;
  let mut honest = f64::INFINITY;
  for above in [false, true] {
    for k in 0..TURNED_CASES {
      let (world, empty, hit) = turned_case(k, 0.0, above);
      noise = noise.max(plane_ratio(&world));
      assert!(math::plane_singular(&world) && math::affine_singular(&world), "case {k} above {above}: {world:?}");
      assert!(inverse_affine(&world).is_none());
      assert!(empty, "case {k} above {above}: a collapsed record stages the empty box");
      assert!(!hit, "case {k} above {above}: a collapsed sprite answers no ray");
      let (world, empty, hit) = turned_case(k, HONEST, above);
      honest = honest.min(plane_ratio(&world));
      assert!(!math::plane_singular(&world) && inverse_affine(&world).is_some(), "case {k} above {above}");
      assert!(!empty && hit, "case {k} above {above}: a scale of {HONEST} still stages and picks");
    }
  }
  // The margin the constant keeps on both sides.
  assert!(noise < math::SINGULAR_RATIO * 1e-4, "rounding noise {noise}");
  assert!(honest > math::SINGULAR_RATIO * 1e3, "an honest scale's ratio {honest}");
  println!("singular ratio: noise at most {noise:e}, a scale of {HONEST} at least {honest:e}");
}

#[test]
fn a_turned_3d_node_with_a_zero_axis_has_no_inverse() {
  // A node turned about a skew axis under a turned parent with a zero y
  // scale: the 3x3 determinant is float noise, not zero.
  let axis = [0.3f64, 0.8, 0.52];
  let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
  let turn = |a: f64| {
    let h = (a / 2.0).sin() / len;
    [axis[0] * h, axis[1] * h, axis[2] * h, (a / 2.0).cos()]
  };
  for k in 0..TURNED_CASES {
    for (scale, singular) in [(0.0, true), (1e-6, false)] {
      let mut s = Spatial::new();
      let parent = s.create([1.0, 2.0, 3.0], turn(0.2 + k as f64 * 0.09), [2.0, scale, 3.0], true);
      let node = s.create([0.5, 0.0, 0.0], turn(0.7 + k as f64 * 0.05), [1.5, 2.5, 0.5], true);
      s.set_parent(node, Some(parent)).expect("parent");
      s.set_bounds(node, Some([-0.5, -0.5, -0.5, 0.5, 0.5, 0.5])).expect("bounds");
      flush(&mut s);
      let world = s.world(node).expect("world");
      assert_eq!(inverse_affine(&world).is_none(), singular, "case {k} scale {scale}: {world:?}");
      let origin = [world[12], world[13], world[14] + 50.0];
      assert_eq!(ray_hits(&mut s, origin, [0.0, 0.0, -1.0]).is_empty(), singular, "case {k} scale {scale}");
    }
  }
}

#[test]
fn a_pose_record_with_a_zero_x_axis_rebuilds_its_y_axis() {
  // A sprite collapsed on x under a turned group: the y column survives,
  // and the record rebuilds it.
  let mut s = Spatial::new();
  let group = s.create([0.0; 3], about_z(0.6), [1.0, 2.0, 1.0], true);
  let sprite = s.create([0.0; 3], Q, [0.0, 3.0, 1.0], true);
  s.set_parent(sprite, Some(group)).expect("parent");
  s.set_instance_record(sprite, record(4, 0), None).expect("bind");
  let writes = flush(&mut s);
  let Write::Instances { values, .. } = &writes[0] else { panic!("expected instances") };
  let world = s.world(sprite).expect("world");
  let rebuilt = pose_columns(values);
  for (k, want) in [world[0], world[1], world[4], world[5]].into_iter().enumerate() {
    assert!((rebuilt[k] - want).abs() < 1e-5, "column float {k}: {} vs {want}", rebuilt[k]);
  }
  assert!((values[4] as f64 - 6.0).abs() < 1e-5 && values[5] == 0.0, "{values:?}");
}

#[test]
fn a_floored_billboard_reaches_by_its_column_lengths_and_both_readers_agree_under_an_anchor() {
  use crate::gpu::CellBox;
  const FLOOR: f64 = 10.0;
  let mut s = Spatial::new();
  s.set_instance_boxes(4, true);
  s.set_instance_boxes(5, true);
  // A billboard whose x column points along z: its plane length is 0, its
  // full length 2, which is what its stage clamps by.
  let root = s.create([0.0; 3], Q, ONE, true);
  let half = std::f64::consts::FRAC_PI_4;
  let tree = s.create([5.0, 0.0, 0.0], [0.0, half.sin(), 0.0, half.cos()], [2.0, 4.0, 1.0], true);
  s.set_parent(tree, Some(root)).expect("parent");
  s.set_billboard_bounds(tree, billboard(CENTERED, BillboardMode::Full)).expect("bounds");
  s.set_screen_clamp(tree, FLOOR, 0.0).expect("floor");
  s.set_instance_record(tree, matrix(4, 0), None).expect("bind");
  // A boxed node under an anchor that scales per axis.
  let anchor = s.create([1.0, 1.0, 0.0], about_z(0.3), [3.0, 1.0, 1.0], true);
  let leaf = s.create([2.0, 0.0, 0.0], about_z(0.5), [4.0, 2.0, 1.0], true);
  s.set_parent(anchor, Some(root)).expect("parent");
  s.set_parent(leaf, Some(anchor)).expect("parent");
  s.set_bounds(leaf, Some([0.0, -1.0, -0.5, 1.0, 0.0, 0.5])).expect("bounds");
  s.set_screen_clamp(leaf, FLOOR, 0.0).expect("floor");
  s.set_instance_record(
    leaf,
    Some(InstanceRecordSink { buffer: 5, index: 0, twin: None, projection: InstanceProjection::Pose2D }),
    Some(anchor),
  )
  .expect("bind");
  let writes = flush(&mut s);
  let px_of = |buffer: u64| {
    writes
      .iter()
      .find_map(|w| match w {
        Write::Boxes { buffer: b, boxes } if *b == buffer => Some(CellBox::read(boxes, 0).px as f64),
        _ => None,
      })
      .expect("boxes")
  };
  // The billboard: the cube of r = hypot(1, 2) about its position, its
  // plane corner sqrt(2) r away, at the floor over the smaller length 2.
  let r = 5f64.sqrt();
  let want = r * 2f64.sqrt() * FLOOR / 2.0;
  assert!((px_of(4) - want).abs() < CELL_EPS * want, "billboard reach {} vs {want}", px_of(4));
  let leaf_px = px_of(5);
  assert!(leaf_px > 0.0);
  // screen_reach answers each in its record's frame: the same numbers.
  s.set_visible(leaf, false).expect("hide");
  assert!((s.screen_reach(root).expect("reach") - want).abs() < CELL_EPS * want);
  s.set_visible(leaf, true).expect("show");
  s.set_visible(tree, false).expect("hide");
  assert!((s.screen_reach(root).expect("reach") - leaf_px).abs() < CELL_EPS * leaf_px);
}

#[test]
fn a_screen_reach_over_a_denormal_axis_is_bounded() {
  use crate::gpu::CellBox;
  // A sprite whose own width is a denormal length beside a whole height:
  // its side is denormal, the quotient overflows, and the reach is the
  // bound, a number. (A frame's squash cannot do this: the side takes the
  // frame's larger stretch.)
  let mut s = Spatial::new();
  s.set_instance_boxes(4, true);
  let root = s.create([0.0; 3], Q, ONE, true);
  let group = s.create([0.0; 3], Q, ONE, true);
  let sprite = s.create([0.0; 3], Q, [1e-320, 10.0, 1.0], true);
  s.set_parent(group, Some(root)).expect("parent");
  s.set_parent(sprite, Some(group)).expect("parent");
  s.set_bounds(sprite, Some(COLUMN)).expect("bounds");
  s.set_screen_clamp(sprite, 8.0, 0.0).expect("floor");
  s.set_instance_record(sprite, record(4, 0), None).expect("bind");
  let boxes = boxes_written(&flush(&mut s));
  let px = CellBox::read(&boxes[0], 0).px;
  let reach = s.screen_reach(root).expect("reach");
  assert!(px.is_finite() && reach.is_finite() && reach > 0.0, "{px} {reach}");
  assert!(reach == 1e7 && (px as f64) == 1e7, "{px} {reach}");
}

// --- The clamp side ---

use crate::spatial::clamp_side;

#[test]
fn the_clamp_side_is_the_own_smaller_side_times_the_frames_largest_stretch() {
  let side_of = |parent: [f64; 3], parent_turn: f64, turn: f64, own: [f64; 3]| {
    let mut s = Spatial::new();
    let p = s.create([3.0, 4.0, 0.0], about_z(parent_turn), parent, true);
    let n = s.create([1.0, 0.0, 0.0], about_z(turn), own, true);
    s.set_parent(n, Some(p)).expect("parent");
    flush(&mut s);
    let world = s.world(n).expect("world");
    let side = clamp_side(&world, own);
    assert!((s.clamp_side(n).expect("side") - side).abs() < 1e-12, "the read is the staged rule");
    assert!(close_reach(side, sampled_side(&world, own)), "{parent:?} {turn}: {side} vs the sampled oracle");
    side
  };
  const OWN: [f64; 3] = [20.0, 10.0, 1.0];
  // No frame, a uniform one: the smaller drawn side, as before.
  assert!((side_of(ONE, 0.0, 0.0, OWN) - 10.0).abs() < 1e-12);
  assert!((side_of([0.1, 0.1, 1.0], 0.4, 0.7, OWN) - 1.0).abs() < 1e-12);
  // A per-axis frame counts as its larger axis: a squash never grows it,
  // a stretch takes the thin side past the smaller drawn side.
  assert!((side_of([0.1, 1.0, 1.0], 0.0, 0.0, OWN) - 10.0).abs() < 1e-12);
  assert!((side_of([0.02, 1.0, 1.0], 0.0, 0.0, OWN) - 10.0).abs() < 1e-12);
  assert!((side_of([4.0, 1.0, 1.0], 0.0, 0.0, OWN) - 40.0).abs() < 1e-12);
  // A mirror is a stretch of 1.
  assert!((side_of([-1.0, 1.0, 1.0], 0.3, 0.2, OWN) - 10.0).abs() < 1e-12);
  // A turned child under a per-axis frame (sheared): the side does not
  // depend on the turn; the literal larger axis scale would.
  let turned: Vec<f64> = (0..12).map(|k| side_of([2.0, 1.0, 1.0], 0.1, k as f64 * 0.3, OWN)).collect();
  for t in &turned {
    assert!((t - 20.0).abs() < 1e-9, "a turn changed the side: {turned:?}");
  }
  // A zero own axis is collapsed by its own size: no side, no division.
  assert_eq!(side_of([2.0, 1.0, 1.0], 0.0, 0.0, [0.0, 10.0, 1.0]), 0.0);
  assert_eq!(clamp_side(&IDENTITY, [20.0, 0.0, 1.0]), 0.0);
  // 3d columns: a billboard's x column along z under a frame stretching z
  // by 3 is stretched by 3, which the plane lengths alone would miss.
  let mut s = Spatial::new();
  let p = s.create([0.0; 3], Q, [1.0, 1.0, 3.0], true);
  let half = std::f64::consts::FRAC_PI_4;
  let n = s.create([0.0; 3], [0.0, half.sin(), 0.0, half.cos()], [2.0, 4.0, 1.0], true);
  s.set_parent(n, Some(p)).expect("parent");
  flush(&mut s);
  assert!((s.clamp_side(n).expect("side") - 6.0).abs() < 1e-9, "{}", s.clamp_side(n).expect("side"));
}

#[test]
fn a_draw_sink_with_side_writes_the_clamp_side_beside_its_model() {
  let mut s = Spatial::new();
  let p = s.create([0.0; 3], Q, [1.0, 0.25, 1.0], true);
  let n = s.create([0.0; 3], Q, [4.0, 8.0, 1.0], true);
  s.set_parent(n, Some(p)).expect("parent");
  s.bind_sink(n, DrawSink { side: true, ..sink(7) }).expect("bind");
  // A node that does not clamp gets no side.
  assert!(flush(&mut s).iter().all(|w| !matches!(w, Write::Param { .. })));
  // A floor makes it clamp: the side comes with a params write at once.
  s.set_screen_clamp(n, 8.0, 0.0).expect("floor");
  let side_writes = |writes: &[Write]| -> Vec<f32> {
    writes
      .iter()
      .filter_map(|w| match w {
        Write::Param { draw: Some(7), name, value, .. } if name == "uClampSide" => Some(*value),
        _ => None,
      })
      .collect()
  };
  // Own smaller side 4 times the frame's larger stretch 1.
  assert_eq!(side_writes(&flush(&mut s)), vec![4.0]);
  // The parent's squash on y does not change it; its stretch on x does.
  s.set_transform(p, [0.0; 3], Q, [3.0, 0.25, 1.0]).expect("stretch");
  assert_eq!(side_writes(&flush(&mut s)), vec![12.0]);
  // A sink without the flag writes none, and moving its node computes
  // nothing for it.
  let m = s.create([0.0; 3], Q, ONE, true);
  s.bind_sink(m, sink(8)).expect("bind");
  assert!(flush(&mut s).iter().all(|w| !matches!(w, Write::Param { draw: Some(8), .. })));
  s.set_transform(m, [1.0, 0.0, 0.0], Q, [2.0, 1.0, 1.0]).expect("move");
  assert!(flush(&mut s).iter().all(|w| !matches!(w, Write::Param { .. })));
  // The side rides the matrix write: a params-free sink cannot take it.
  let err = s.bind_sink(m, DrawSink { side: true, params: false, ..sink(9) }).expect_err("side needs params");
  assert!(err.contains("params"), "{err}");
}

#[test]
fn the_screen_reach_is_kept_until_what_feeds_it_changes() {
  const FLOOR: f64 = 10.0;
  const BOX: [f64; 6] = [-0.5, -0.5, -0.5, 0.5, 0.5, 0.5];
  let mut s = Spatial::new();
  let root = s.create([0.0; 3], Q, ONE, true);
  let group = s.create([0.0; 3], Q, [2.0, 2.0, 1.0], true);
  s.set_parent(group, Some(root)).expect("parent");
  // A wide sprite (4 x 1: the larger reach) and a square one (1 x 1).
  let wide = s.create([0.0; 3], Q, [4.0, 1.0, 1.0], true);
  let square = s.create([5.0, 0.0, 0.0], Q, ONE, true);
  for (k, n) in [wide, square].into_iter().enumerate() {
    s.set_parent(n, Some(group)).expect("parent");
    s.set_bounds(n, Some(BOX)).expect("bounds");
    s.set_screen_clamp(n, FLOOR, 0.0).expect("floor");
    s.set_instance_record(n, record(4, k as u32), None).expect("bind");
  }
  flush(&mut s);
  let wide_reach = FLOOR * 17f64.sqrt() / 2.0;
  let square_reach = FLOOR * 2f64.sqrt() / 2.0;
  let read = |s: &mut Spatial, root: NodeId| s.screen_reach(root).expect("reach");
  assert!((read(&mut s, root) - wide_reach).abs() < 1e-9);
  assert_eq!(s.screen_reach_kept(root), Some(read(&mut s, root)), "a second read is the kept answer");
  // A uniform scale moves every pose and changes no reach: kept.
  s.set_transform(group, [3.0, 1.0, 0.0], Q, [5.0, 5.0, 1.0]).expect("zoom");
  flush(&mut s);
  assert!(s.screen_reach_kept(root).is_some(), "a uniform scale keeps the answer");
  // The largest shrinks (the wide sprite squared up): the next read walks
  // and finds the new largest.
  s.set_transform(wide, [0.0; 3], Q, ONE).expect("square up");
  flush(&mut s);
  assert_eq!(s.screen_reach_kept(root), None);
  assert!((read(&mut s, root) - square_reach).abs() < 1e-9);
  s.set_transform(wide, [0.0; 3], Q, [4.0, 1.0, 1.0]).expect("widen");
  flush(&mut s);
  assert!((read(&mut s, root) - wide_reach).abs() < 1e-9);
  // Hidden: the largest goes, the other stays.
  s.set_visible(wide, false).expect("hide");
  assert_eq!(s.screen_reach_kept(root), None);
  assert!((read(&mut s, root) - square_reach).abs() < 1e-9);
  s.set_visible(wide, true).expect("show");
  flush(&mut s);
  assert!((read(&mut s, root) - wide_reach).abs() < 1e-9);
  // Its floor removed.
  s.set_screen_clamp(wide, 0.0, 0.0).expect("off");
  assert!((read(&mut s, root) - square_reach).abs() < 1e-9);
  s.set_screen_clamp(wide, FLOOR, 0.0).expect("on");
  flush(&mut s);
  assert!((read(&mut s, root) - wide_reach).abs() < 1e-9);
  // Another root: its own answer, and a move into it changes both.
  let other = s.create([0.0; 3], Q, ONE, true);
  assert_eq!(read(&mut s, other), 0.0);
  s.set_parent(wide, Some(other)).expect("move over");
  flush(&mut s);
  assert!((read(&mut s, other) - wide_reach).abs() < 1e-9);
  assert!((read(&mut s, root) - square_reach).abs() < 1e-9);
  // Destroyed.
  s.destroy(wide).expect("destroy");
  assert_eq!(read(&mut s, other), 0.0);
  assert!((read(&mut s, root) - square_reach).abs() < 1e-9);
}

#[test]
fn a_floored_node_that_starts_leaving_drops_out_of_the_kept_screen_reach() {
  use crate::motion::{Curve, TransitionSpec};
  use crate::spatial::{NodeEndpoint, NodeTransitionConfig, NodeTransitionEntry};
  const FLOOR: f64 = 10.0;
  const BOX: [f64; 6] = [-0.5, -0.5, -0.5, 0.5, 0.5, 0.5];
  const EXIT: TransitionSpec = TransitionSpec::Tween { duration_ms: 100.0, curve: Curve::Linear };
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let root = s.create([0.0; 3], Q, ONE, true);
  let n = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(n, Some(root)).expect("parent");
  s.set_bounds(n, Some(BOX)).expect("bounds");
  s.set_screen_clamp(n, FLOOR, 0.0).expect("floor");
  s.set_instance_record(n, record(4, 0), None).expect("bind");
  flush(&mut s);
  assert!(s.screen_reach(root).expect("reach") > 0.0);
  assert!(s.screen_reach_kept(root).is_some());
  // An exit to play: the node stays drawn while it leaves, and no query
  // sees it, so the kept answer goes stale at once.
  let config = NodeTransitionConfig {
    scale: Some(NodeTransitionEntry {
      motion: EXIT.into(),
      from: None,
      exit: Some(NodeEndpoint { value: [0.0; 3], motion: EXIT.into() }),
    }),
    ..Default::default()
  };
  s.set_node_transition(n, Some(config)).expect("config");
  s.start_transitions();
  assert!(s.exit(n).expect("exit"), "leaving, not freed");
  assert_eq!(s.screen_reach_kept(root), None);
  assert_eq!(s.screen_reach(root).expect("reach"), 0.0);
}

#[test]
fn a_pose_that_does_not_clamp_stages_no_side() {
  let mut s = Spatial::new();
  let group = s.create([0.0; 3], Q, [3.0, 1.0, 1.0], true);
  let n = s.create([0.0; 3], Q, [4.0, 2.0, 1.0], true);
  s.set_parent(n, Some(group)).expect("parent");
  s.set_instance_record(n, record(4, 0), None).expect("bind");
  let side = |writes: &[Write]| match &writes[0] {
    Write::Instances { values, .. } => values[6],
    other => panic!("expected instances, got {other:?}"),
  };
  assert_eq!(side(&flush(&mut s)), 0.0, "no floor, no ceiling: no side");
  // A ceiling alone makes it clamp: the side is staged at once.
  s.set_screen_clamp(n, 0.0, 50.0).expect("ceiling");
  assert_eq!(side(&flush(&mut s)), 6.0);
  s.set_screen_clamp(n, 0.0, 0.0).expect("off");
  assert_eq!(side(&flush(&mut s)), 0.0);
  assert!(s.set_screen_clamp(n, 0.0, -1.0).is_err() && s.set_screen_clamp(n, 0.0, f64::INFINITY).is_err());
}

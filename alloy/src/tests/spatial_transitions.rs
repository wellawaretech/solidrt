use crate::motion::{Curve, TransitionSpec};
use crate::spatial::{
  Component, Mat4f, MotionState, NodeEndpoint, NodeMotion, NodeTransitionConfig, NodeTransitionEntry, QueryFilter,
  SinkWriter, Spatial,
};

/// One frame of the transition protocol at the current stamp, in the
/// frame's order: the step (`advance_transitions`, ahead of the frame's
/// JS), then the starts of what the frame's JS declared
/// (`start_transitions`) and the free gates (`check_exits`, the draw
/// tick). A test acts as a frame's JS would - create, write, exit - and
/// ticks at that stamp before moving time on, as the frame that ran the
/// JS starts what it declared. The halves alone are pinned by the
/// `split_*` tests.
pub(crate) trait Tick {
  fn tick(&mut self) -> bool;
}

impl Tick for Spatial {
  fn tick(&mut self) -> bool {
    self.advance_transitions();
    self.start_transitions();
    self.check_exits()
  }
}

const Q: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
const ONE: [f64; 3] = [1.0, 1.0, 1.0];
const LINEAR_100: TransitionSpec = TransitionSpec::Tween { duration_ms: 100.0, curve: Curve::Linear };

fn all(spec: TransitionSpec) -> Option<NodeTransitionConfig> {
  Some(NodeTransitionConfig { all: Some(spec.into()), ..Default::default() })
}

/// A position entry on `spec` with the given lifecycle endpoints, each on
/// the entry's own motion (the decoder's default when an endpoint names
/// no motion of its own).
fn position_entry(
  spec: TransitionSpec,
  from: Option<[f64; 3]>,
  exit: Option<[f64; 3]>,
) -> NodeTransitionEntry<[f64; 3]> {
  NodeTransitionEntry {
    motion: spec.into(),
    from: from.map(|value| NodeEndpoint { value, motion: spec.into() }),
    exit: exit.map(|value| NodeEndpoint { value, motion: spec.into() }),
  }
}

fn exit_to_x(spec: TransitionSpec, x: f64) -> Option<NodeTransitionConfig> {
  Some(NodeTransitionConfig { position: Some(position_entry(spec, None, Some([x, 0.0, 0.0]))), ..Default::default() })
}

/// Sinks are not under test here: a writer that lands everything, so a
/// flush computes `shown` and the index for the query tests.
struct Sink;

impl SinkWriter for Sink {
  fn write_emitter(
    &mut self,
    _voice: u64,
    _output: &crate::spatial::EmitterOutput,
    _ramp: crate::spatial::EmitterRamp,
  ) -> bool {
    true
  }
  fn write_params(&mut self, _: u64, _: u64, _: &Mat4f, _: Option<&Mat4f>, _: Option<f32>) -> bool {
    true
  }
  fn write_count(&mut self, _: u64, _: u64, _: u32) -> bool {
    true
  }
  fn write_fade(&mut self, _: u64, _: u64, _: [f32; 2]) -> bool {
    true
  }
  fn write_order(&mut self, _: u64, _: &[u64]) -> bool {
    true
  }
  fn shift_params(&mut self, _: u64, _: &[u64], _: [f32; 3]) -> bool {
    true
  }
  fn write_view(&mut self, _: u64, _: u64, _: [f32; 16]) -> bool {
    true
  }
  fn write_shared(&mut self, _: u64, _: &str, _: &[f32]) -> bool {
    true
  }
  fn write_param(&mut self, _: u64, _: Option<u64>, _: &str, _: f32) -> bool {
    true
  }

  fn write_instances(&mut self, _: u64, _: u32, _: u32, _: &[f32], _: Option<&[f32]>) -> bool {
    true
  }
  fn write_texture(&mut self, _: u64, _: &[f32]) -> bool {
    true
  }
}

/// Run the clock to `ms` in 16 ms steps; returns whether anything still
/// runs at the end.
fn run_to(s: &mut Spatial, from_ms: f64, ms: f64) -> bool {
  let mut running = true;
  let mut t = from_ms;
  while t < ms {
    t = (t + 16.0).min(ms);
    s.set_transition_now(t);
    running = s.tick();
  }
  running
}

/// Quaternion for a rotation of `rad` about z (xyzw).
fn qz(rad: f64) -> [f64; 4] {
  [0.0, 0.0, (rad / 2.0).sin(), (rad / 2.0).cos()]
}

/// The node's world rotation about z, from the matrix: atan2(m[1], m[0]).
fn angle_z(s: &Spatial, id: u64) -> f64 {
  let m = s.world(id).expect("world");
  m[1].atan2(m[0])
}

fn pos_x(s: &Spatial, id: u64) -> f64 {
  s.world(id).expect("world")[12]
}

#[test]
fn spring_position_settles_exactly_and_reports() {
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, all(TransitionSpec::spring(300.0, 0.0))).expect("config");
  s.set_transition_now(0.0);
  assert!(s.write_transform(id, [100.0, 20.0, 0.0], Q, ONE).expect("write"));

  s.set_transition_now(16.0);
  assert!(s.tick());
  let mid = pos_x(&s, id);
  assert!(mid > 0.0 && mid < 100.0, "mid-flight, got {mid}");

  let mut running = true;
  for k in 2..200 {
    s.set_transition_now(k as f64 * 16.0);
    running = s.tick();
    if !running {
      break;
    }
  }
  assert!(!running, "spring never settled");
  let m = s.world(id).expect("world");
  assert_eq!((m[12], m[13]), (100.0, 20.0), "settle is exact");
  assert_eq!(s.take_settled_transitions(), vec![(id, Component::Position)]);
  assert!(s.take_settled_transitions().is_empty(), "drain empties");
}

#[test]
fn full_write_leaves_unchanged_components_alone() {
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, all(LINEAR_100)).expect("config");
  s.set_transition_now(0.0);
  s.write_transform(id, [10.0, 0.0, 0.0], Q, ONE).expect("write");

  s.set_transition_now(50.0);
  s.tick();
  assert!((pos_x(&s, id) - 5.0).abs() < 1e-4, "tween midway");
  // The full-TRS re-send: position target unchanged, scale is new. The
  // position tween must NOT restart from 5 - it settles at t=100.
  s.write_transform(id, [10.0, 0.0, 0.0], Q, [2.0, 2.0, 2.0]).expect("write");

  s.set_transition_now(100.0);
  s.tick();
  let m = s.world(id).expect("world");
  assert_eq!(m[12], 10.0, "position settled on schedule");
  assert!((m[0] - 1.5).abs() < 1e-4, "scale midway (started at 50)");
  assert_eq!(s.take_settled_transitions(), vec![(id, Component::Position)]);

  s.set_transition_now(150.0);
  assert!(!s.tick());
  assert_eq!(s.world(id).expect("world")[0], 2.0, "scale settled exactly");
  assert_eq!(s.take_settled_transitions(), vec![(id, Component::Scale)]);
}

#[test]
fn undeclared_components_snap() {
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, true);
  let config = NodeTransitionConfig { position: Some(LINEAR_100.into()), ..Default::default() };
  s.set_node_transition(id, Some(config)).expect("config");
  s.set_transition_now(0.0);
  let quarter = qz(std::f64::consts::FRAC_PI_2);
  assert!(s.write_transform(id, [10.0, 0.0, 0.0], quarter, ONE).expect("write"));
  // Rotation snapped with the write; position has not moved yet.
  let m = s.world(id).expect("world");
  assert!(m[1] > 0.999, "rotation snapped");
  assert_eq!(m[12], 0.0, "position waits for the advance");
}

#[test]
fn rotation_tween_follows_geodesic() {
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, all(LINEAR_100)).expect("config");
  s.set_transition_now(0.0);
  s.write_transform(id, [0.0; 3], qz(std::f64::consts::FRAC_PI_2), ONE).expect("write");

  s.set_transition_now(50.0);
  s.tick();
  assert!((angle_z(&s, id) - std::f64::consts::FRAC_PI_4).abs() < 1e-3, "slerp midpoint is half the angle");

  s.set_transition_now(100.0);
  assert!(!s.tick());
  let m = s.world(id).expect("world");
  assert!(m[0].abs() < 1e-6 && (m[1] - 1.0).abs() < 1e-6, "lands the target exactly");
  assert_eq!(s.take_settled_transitions(), vec![(id, Component::Rotation)]);
}

#[test]
fn rotation_spring_retarget_keeps_momentum() {
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, all(TransitionSpec::spring(300.0, 0.0))).expect("config");
  s.set_transition_now(0.0);
  s.write_transform(id, [0.0; 3], qz(std::f64::consts::FRAC_PI_2), ONE).expect("write");
  for k in 1..=5 {
    s.set_transition_now(k as f64 * 16.0);
    s.tick();
  }
  let before = angle_z(&s, id);
  assert!(before > 0.1 && before < std::f64::consts::FRAC_PI_2, "mid-flight");
  // Retarget back to identity: the angular velocity carries the node PAST
  // the retarget point before the spring pulls it back.
  s.write_transform(id, [0.0; 3], Q, ONE).expect("write");
  s.set_transition_now(6.0 * 16.0);
  s.tick();
  assert!(angle_z(&s, id) > before, "momentum survives the retarget");
  // And it still settles on the new target.
  let mut running = true;
  for k in 7..300 {
    s.set_transition_now(k as f64 * 16.0);
    running = s.tick();
    if !running {
      break;
    }
  }
  assert!(!running, "never settled after retarget");
  assert!(angle_z(&s, id).abs() < 1e-6, "settled on the retargeted value");
}

#[test]
fn near_antipodal_target_takes_the_short_arc() {
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, all(LINEAR_100)).expect("config");
  s.set_transition_now(0.0);
  // 181 degrees about z: the quaternion's w is negative, so the short arc
  // from identity runs BACKWARD (through -179), not forward through +90.
  let rad = 181.0f64.to_radians();
  s.write_transform(id, [0.0; 3], qz(rad), ONE).expect("write");

  s.set_transition_now(50.0);
  s.tick();
  assert!(angle_z(&s, id) < 0.0, "midpoint on the short (negative) arc");

  s.set_transition_now(100.0);
  s.tick();
  let m = s.world(id).expect("world");
  assert!((m[0] - rad.cos()).abs() < 1e-5 && (m[1] - rad.sin()).abs() < 1e-5, "same rotation as written");
}

#[test]
fn config_clear_cancels_in_place() {
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, all(TransitionSpec::spring(300.0, 0.0))).expect("config");
  s.set_transition_now(0.0);
  s.write_transform(id, [100.0, 0.0, 0.0], Q, ONE).expect("write");
  s.set_transition_now(32.0);
  s.tick();
  let mid = pos_x(&s, id);
  assert!(mid > 0.0 && mid < 100.0);

  s.set_node_transition(id, None).expect("clear");
  s.set_transition_now(200.0);
  assert!(!s.tick());
  assert_eq!(pos_x(&s, id), mid, "keeps the mid-flight value");
  assert!(s.take_settled_transitions().is_empty(), "cancel is not a settle");

  // Later writes snap.
  assert!(s.write_transform(id, [7.0, 0.0, 0.0], Q, ONE).expect("write"));
  assert_eq!(pos_x(&s, id), 7.0);
}

#[test]
fn destroy_drops_tracks() {
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, all(TransitionSpec::spring(300.0, 0.0))).expect("config");
  s.set_transition_now(0.0);
  s.write_transform(id, [100.0, 0.0, 0.0], Q, ONE).expect("write");
  s.destroy(id).expect("destroy");
  s.set_transition_now(16.0);
  assert!(!s.tick());
  assert!(s.take_settled_transitions().is_empty());
}

#[test]
fn write_without_config_snaps() {
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, true);
  assert!(s.write_transform(id, [5.0, 0.0, 0.0], Q, ONE).expect("write"));
  assert_eq!(pos_x(&s, id), 5.0);
  assert!(!s.write_transform(id, [5.0, 0.0, 0.0], Q, ONE).expect("write"), "unchanged write reports false");
}

#[test]
fn noop_write_starts_no_track() {
  let mut s = Spatial::new();
  let id = s.create([3.0, 0.0, 0.0], Q, ONE, true);
  s.set_node_transition(id, all(TransitionSpec::spring(300.0, 0.0))).expect("config");
  s.set_transition_now(0.0);
  assert!(!s.write_transform(id, [3.0, 0.0, 0.0], Q, ONE).expect("write"));
  s.set_transition_now(16.0);
  assert!(!s.tick());
}

#[test]
fn paused_clock_holds_values() {
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, all(TransitionSpec::spring(300.0, 0.0))).expect("config");
  s.set_transition_now(0.0);
  s.write_transform(id, [100.0, 0.0, 0.0], Q, ONE).expect("write");
  s.set_transition_now(16.0);
  assert!(s.tick());
  let held = pos_x(&s, id);
  // Same stamp again (the paused path): still running, nothing moves.
  assert!(s.tick());
  assert_eq!(pos_x(&s, id), held);
}

#[test]
fn hidden_nodes_still_animate() {
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, false);
  s.set_node_transition(id, all(TransitionSpec::spring(300.0, 0.0))).expect("config");
  s.set_transition_now(0.0);
  s.write_transform(id, [100.0, 0.0, 0.0], Q, ONE).expect("write");
  s.set_transition_now(16.0);
  assert!(s.tick());
  assert!(pos_x(&s, id) > 0.0, "visibility gates sinks, not motion");
}

// Enter animations: a component's `from` in the declaration is where a
// node starts, played at the first advance after `create` toward the
// transform it holds then. See spatial/mod.rs start_enter_transitions.

fn enter_from_x(x: f64) -> Option<NodeTransitionConfig> {
  Some(NodeTransitionConfig {
    position: Some(position_entry(LINEAR_100, Some([x, 0.0, 0.0]), None)),
    ..Default::default()
  })
}

#[test]
fn enter_from_plays_at_first_advance() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([100.0, 0.0, 0.0], Q, ONE, true);
  s.set_node_transition(id, enter_from_x(0.0)).expect("config");
  assert_eq!(pos_x(&s, id), 100.0, "creation holds the created pose");
  assert!(s.tick(), "the enter starts at the advance");
  assert_eq!(pos_x(&s, id), 0.0, "the first advance snaps to from");
  s.set_transition_now(50.0);
  assert!(s.tick());
  assert!((pos_x(&s, id) - 50.0).abs() < 0.01, "halfway to the created pose, got {}", pos_x(&s, id));
  s.set_transition_now(100.0);
  assert!(!s.tick());
  assert_eq!(pos_x(&s, id), 100.0, "settles on the created pose");
  assert_eq!(s.take_settled_transitions(), vec![(id, Component::Position)]);
}

#[test]
fn enter_from_rotation_slerps_to_created_pose() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], qz(1.0), ONE, true);
  let config = NodeTransitionConfig {
    rotation: Some(NodeTransitionEntry {
      motion: LINEAR_100.into(),
      from: Some(NodeEndpoint { value: Q, motion: LINEAR_100.into() }),
      exit: None,
    }),
    ..Default::default()
  };
  s.set_node_transition(id, Some(config)).expect("config");
  assert!(s.tick());
  assert!(angle_z(&s, id).abs() < 1e-5, "snapped to the from rotation");
  s.set_transition_now(50.0);
  s.tick();
  assert!((angle_z(&s, id) - 0.5).abs() < 1e-3, "halfway along the arc, got {}", angle_z(&s, id));
  s.set_transition_now(100.0);
  assert!(!s.tick());
  assert!((angle_z(&s, id) - 1.0).abs() < 1e-5);
}

#[test]
fn enter_from_targets_a_write_made_in_the_creating_tick() {
  // The declaration and the pose may land in any order before the advance:
  // a write that already started a track becomes the enter's target.
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, enter_from_x(-100.0)).expect("config");
  assert!(s.write_transform(id, [100.0, 0.0, 0.0], Q, ONE).expect("write"));
  assert!(s.tick());
  assert_eq!(pos_x(&s, id), -100.0, "from wins over the written target for the first frame");
  s.set_transition_now(50.0);
  s.tick();
  assert!((pos_x(&s, id) - 0.0).abs() < 0.01, "halfway from -100 to the written 100, got {}", pos_x(&s, id));
  s.set_transition_now(100.0);
  assert!(!s.tick());
  assert_eq!(pos_x(&s, id), 100.0);
}

#[test]
fn enter_runs_once_and_skips_nodes_without_from_or_gone() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let plain = s.create([5.0, 0.0, 0.0], Q, ONE, true);
  s.set_node_transition(plain, all(LINEAR_100)).expect("config");
  let same = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(same, enter_from_x(0.0)).expect("config");
  let gone = s.create([9.0, 0.0, 0.0], Q, ONE, true);
  s.set_node_transition(gone, enter_from_x(0.0)).expect("config");
  s.destroy(gone).expect("destroy");
  assert!(!s.tick(), "no from, from == pose, or freed: nothing to animate");
  assert_eq!(pos_x(&s, plain), 5.0);
  // A later declaration with from does not replay: creation is the one
  // way onto the enter queue.
  s.set_node_transition(plain, enter_from_x(0.0)).expect("config");
  s.set_transition_now(16.0);
  assert!(!s.tick());
  assert_eq!(pos_x(&s, plain), 5.0);
}

// The frame protocol's split: `advance_transitions` steps before the
// frame's JS, `start_transitions` starts what that JS declared after its
// callbacks, `check_exits` frees what settled in the draw tick. Each
// alone.

#[test]
fn split_enter_starts_at_the_start_not_the_step() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([100.0, 0.0, 0.0], Q, ONE, true);
  s.set_node_transition(id, enter_from_x(0.0)).expect("config");
  assert!(!s.advance_transitions(), "the step alone starts nothing");
  assert_eq!(pos_x(&s, id), 100.0, "the created pose holds through the step");
  assert!(s.start_transitions(), "the start snaps to from and runs");
  assert_eq!(pos_x(&s, id), 0.0, "the first flushed transform is from");
  s.set_transition_now(50.0);
  assert!(s.advance_transitions());
  assert!((pos_x(&s, id) - 50.0).abs() < 0.01, "halfway at the next step, got {}", pos_x(&s, id));
}

#[test]
fn split_settled_exit_frees_at_the_gates_not_the_start() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_node_transition(id, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  assert!(s.exit(id).expect("exit"));
  assert!(s.start_transitions(), "the exit starts at the start");
  s.set_transition_now(100.0);
  assert!(!s.advance_transitions(), "the exit settles in the step");
  assert_eq!(pos_x(&s, id), 0.0, "the corpse stays through the frame's JS, at its exit value");
  assert!(s.leaving(id).expect("leaving"));
  assert!(s.take_freed().is_empty(), "not freed before the gates run");
  assert!(!s.start_transitions(), "the start frees nothing");
  assert!(s.leaving(id).expect("leaving"));
  assert!(!s.check_exits());
  assert!(s.world(id).is_err(), "freed at the gates, whose tick's flush carries its zeroing writes");
  assert_eq!(s.take_freed(), vec![id]);
}

#[test]
fn split_raw_write_in_the_frame_wins_the_frame() {
  // The producer rule: a raw set_transform between the step and the next
  // one is what this frame flushes; the track overwrites it at the next
  // step, as a clip pose overwrites an onFrame adjustment.
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, all(LINEAR_100)).expect("config");
  assert!(s.write_transform(id, [100.0, 0.0, 0.0], Q, ONE).expect("write"));
  s.start_transitions();
  s.set_transition_now(50.0);
  assert!(s.advance_transitions());
  assert!((pos_x(&s, id) - 50.0).abs() < 0.01);
  s.set_transform(id, [7.0, 0.0, 0.0], Q, ONE).expect("set");
  assert!(s.start_transitions(), "the track still runs");
  assert_eq!(pos_x(&s, id), 7.0, "the frame's write is what this frame flushes");
  s.set_transition_now(75.0);
  assert!(s.advance_transitions());
  assert!((pos_x(&s, id) - 75.0).abs() < 0.01, "the track overwrites it at the next step, got {}", pos_x(&s, id));
}

// Exit animations and the leaving state (mod.rs `exit`): a node let go of
// animates each declared component to its exit value and is a ghost
// meanwhile - painted, skipped by every query - until its exit tracks
// settle and its leaving children are gone, when it frees and reports
// through take_freed. See okf/done/spatial-node-exit-transitions.md.

#[test]
fn exit_animates_out_and_frees_at_settle() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_node_transition(id, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  assert!(s.exit(id).expect("exit"), "an exit with somewhere to go keeps the node");
  assert!(s.leaving(id).expect("leaving"));
  s.set_transition_now(50.0);
  assert!(s.tick());
  assert!((pos_x(&s, id) - 5.0).abs() < 1e-4, "halfway out, got {}", pos_x(&s, id));
  assert!(s.take_freed().is_empty(), "not freed mid-flight");
  s.set_transition_now(100.0);
  assert!(!s.tick());
  assert!(s.world(id).is_err(), "freed at the settle");
  assert_eq!(s.take_freed(), vec![id]);
  assert!(s.take_freed().is_empty(), "drain empties");
  assert!(s.take_settled_transitions().is_empty(), "an exit settle is not an event");
}

#[test]
fn exit_with_nothing_to_animate_frees_now() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let plain = s.create([0.0; 3], Q, ONE, true);
  s.start_transitions();
  assert!(!s.exit(plain).expect("exit"), "no declaration: freed at once");
  assert!(s.world(plain).is_err());
  let motion_only = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(motion_only, all(LINEAR_100)).expect("config");
  s.start_transitions();
  assert!(!s.exit(motion_only).expect("exit"), "no exit endpoint: freed at once");
  let held = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(held, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  assert!(!s.exit(held).expect("exit"), "exit value already holds: freed at once");
  assert!(s.world(held).is_err());
  assert!(s.take_freed().is_empty(), "a synchronous free is the caller's to see");
  assert!(!s.tick());
}

#[test]
fn exit_picks_up_from_mid_flight_with_momentum() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], Q, ONE, true);
  let spring = TransitionSpec::spring(300.0, 0.0);
  s.set_node_transition(id, exit_to_x(spring, 0.0)).expect("config");
  s.write_transform(id, [100.0, 0.0, 0.0], Q, ONE).expect("write");
  run_to(&mut s, 0.0, 80.0);
  let before = pos_x(&s, id);
  assert!(before > 0.0 && before < 100.0, "mid-flight");
  assert!(s.exit(id).expect("exit"));
  s.set_transition_now(96.0);
  s.tick();
  assert!(pos_x(&s, id) > before, "the spring keeps its velocity through the exit retarget");
  assert!(!run_to(&mut s, 96.0, 3000.0), "settles on the exit value");
  assert_eq!(s.take_freed(), vec![id]);
}

#[test]
fn leaving_node_is_a_ghost_to_queries() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0, 0.0, -2.0], Q, ONE, true);
  s.set_bounds(id, Some([-0.5, -0.5, -0.5, 0.5, 0.5, 0.5])).expect("bounds");
  s.set_node_transition(id, exit_to_x(LINEAR_100, 5.0)).expect("config");
  s.flush(&mut Sink);
  let ray = |s: &mut Spatial| s.raycast([0.0; 3], [0.0, 0.0, -1.0], &QueryFilter::default()).expect("raycast").len();
  assert_eq!(ray(&mut s), 1, "live: struck");
  s.start_transitions();
  assert!(s.exit(id).expect("exit"));
  s.flush(&mut Sink);
  assert_eq!(ray(&mut s), 0, "leaving: skipped, though still shown and flushed");
  assert!(s.shown(id).expect("shown"), "a ghost is still painted");
}

#[test]
fn parent_frees_after_its_leaving_children() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let parent = s.create([0.0; 3], Q, ONE, true);
  let child = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(child, Some(parent)).expect("parent");
  s.set_node_transition(child, exit_to_x(LINEAR_100, 0.0)).expect("config");
  // Children first, as both trees tear down: the child leaves, then the
  // parent (no exit of its own) waits for it instead of freeing.
  s.start_transitions();
  assert!(s.exit(child).expect("exit child"));
  assert!(s.exit(parent).expect("exit parent"), "a parent with a leaving child waits");
  s.set_transition_now(50.0);
  s.tick();
  assert!(s.world(parent).is_ok() && s.world(child).is_ok());
  // The child's world position composes through the parent to the end.
  s.set_transform(parent, [100.0, 0.0, 0.0], Q, ONE).expect("move parent");
  assert!((pos_x(&s, child) - 105.0).abs() < 1e-4, "the corpse stays in its parent's frame");
  s.set_transition_now(100.0);
  assert!(!s.tick());
  assert_eq!(s.take_freed(), vec![child, parent], "child settles, then the parent's gate empties");
}

#[test]
fn parent_with_own_exit_waits_for_both() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let parent = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  let child = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(child, Some(parent)).expect("parent");
  let slow = TransitionSpec::Tween { duration_ms: 200.0, curve: Curve::Linear };
  s.set_node_transition(child, exit_to_x(slow, 0.0)).expect("config");
  s.set_node_transition(parent, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  assert!(s.exit(child).expect("exit"));
  assert!(s.exit(parent).expect("exit"));
  s.set_transition_now(100.0);
  s.tick();
  assert!(s.take_freed().is_empty(), "the parent's own exit settled; its child still runs");
  s.set_transition_now(200.0);
  assert!(!s.tick());
  assert_eq!(s.take_freed(), vec![child, parent]);
}

#[test]
fn destroy_frees_a_leaving_node_and_its_corpses_now() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let parent = s.create([0.0; 3], Q, ONE, true);
  let child = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  let live = s.create([1.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(child, Some(parent)).expect("parent");
  s.set_parent(live, Some(parent)).expect("parent");
  s.set_node_transition(child, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.set_node_transition(parent, exit_to_x(LINEAR_100, 5.0)).expect("config");
  s.start_transitions();
  assert!(s.exit(child).expect("exit"));
  assert!(s.exit(parent).expect("exit"));
  s.destroy(parent).expect("destroy");
  assert!(s.world(parent).is_err() && s.world(child).is_err(), "the corpse and its corpses go together");
  assert!(s.world(live).is_ok(), "a live child becomes a root, as ever");
  let mut freed = s.take_freed();
  freed.sort_unstable();
  let mut expected = vec![parent, child];
  expected.sort_unstable();
  assert_eq!(freed, expected, "every free of a leaving node reports, whoever caused it");
  assert!(!s.tick(), "their tracks went with them");
}

#[test]
fn destroying_the_last_corpse_frees_its_waiting_parent() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let parent = s.create([0.0; 3], Q, ONE, true);
  let child = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(child, Some(parent)).expect("parent");
  s.set_node_transition(child, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  assert!(s.exit(child).expect("exit"));
  assert!(s.exit(parent).expect("exit"));
  s.destroy(child).expect("destroy");
  assert!(s.world(parent).is_err(), "nothing left to wait for");
  assert_eq!(s.take_freed(), vec![child, parent]);
}

#[test]
fn leaving_nodes_are_refused_as_parent_and_child() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let ghost = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  let live = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(ghost, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  assert!(s.exit(ghost).expect("exit"));
  assert!(s.set_parent(live, Some(ghost)).is_err(), "nothing hangs under a corpse");
  assert!(s.set_parent(ghost, Some(live)).is_err(), "a corpse stays in its frame");
  assert!(s.exit(ghost).expect("second exit"), "a second exit changes nothing");
}

#[test]
fn exit_keeps_undeclared_components_running_without_gating_on_them() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], Q, ONE, true);
  let config = NodeTransitionConfig {
    position: Some(TransitionSpec::spring(2000.0, 0.0).into()),
    scale: Some(NodeTransitionEntry {
      motion: LINEAR_100.into(),
      from: None,
      exit: Some(NodeEndpoint { value: [0.0; 3], motion: LINEAR_100.into() }),
    }),
    ..Default::default()
  };
  s.set_node_transition(id, Some(config)).expect("config");
  s.write_transform(id, [100.0, 0.0, 0.0], Q, ONE).expect("write");
  s.set_transition_now(16.0);
  s.tick();
  let before = pos_x(&s, id);
  assert!(s.exit(id).expect("exit"));
  s.set_transition_now(50.0);
  s.tick();
  assert!(pos_x(&s, id) > before, "the slow position spring keeps running under the exit");
  // The scale exit started at 16 and settles at 116, the spring runs on
  // for seconds: the free rides on the exit alone.
  s.set_transition_now(116.0);
  assert!(!s.tick(), "freed at the scale exit's settle, the spring notwithstanding");
  assert_eq!(s.take_freed(), vec![id]);
  assert!(s.take_settled_transitions().is_empty());
}

#[test]
fn clearing_the_declaration_of_a_leaving_node_frees_it() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_node_transition(id, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  assert!(s.exit(id).expect("exit"));
  s.set_node_transition(id, None).expect("clear");
  s.set_transition_now(16.0);
  assert!(!s.tick());
  assert_eq!(s.take_freed(), vec![id], "no exit set left to gate on");
}

#[test]
fn a_node_let_go_of_before_its_first_start_pass_is_freed_at_once() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let held = NodeMotion { spec: LINEAR_100, delay_ms: 100.0 };
  let exits = [LINEAR_100.into(), held];
  let group = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(group, stagger_group(50.0)).expect("config");
  for motion in exits {
    for parent in [None, Some(group)] {
      let config = NodeTransitionConfig {
        position: Some(NodeTransitionEntry {
          motion: LINEAR_100.into(),
          from: Some(NodeEndpoint { value: [0.0; 3], motion: LINEAR_100.into() }),
          exit: Some(NodeEndpoint { value: [200.0, 0.0, 0.0], motion }),
        }),
        ..Default::default()
      };
      let id = s.create([100.0, 0.0, 0.0], Q, ONE, true);
      s.set_parent(id, parent).expect("parent");
      s.set_node_transition(id, Some(config)).expect("config");
      assert!(!s.exit(id).expect("exit"), "in no frame: nothing to leave from");
      assert!(s.world(id).is_err());
    }
  }
  assert!(s.take_freed().is_empty(), "a synchronous free is the caller's to see");
  assert!(!s.tick(), "neither an enter nor an exit runs");
}

#[test]
fn a_slot_used_again_waits_for_a_start_pass_of_its_own() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let first = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.start_transitions();
  s.destroy(first).expect("destroy");
  let second = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  assert_eq!(first as u32, second as u32, "the same slot");
  s.set_node_transition(second, exit_to_x(LINEAR_100, 0.0)).expect("config");
  assert!(!s.exit(second).expect("exit"));
}

#[test]
fn a_new_parent_waits_for_a_leaving_child_without_an_exit_of_its_own() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let child = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_node_transition(child, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  // Made for a child that has been in frames, and let go of with it.
  let parent = s.create([0.0; 3], Q, ONE, true);
  let slow = TransitionSpec::Tween { duration_ms: 200.0, curve: Curve::Linear };
  s.set_node_transition(parent, exit_to_x(slow, 50.0)).expect("config");
  s.set_parent(child, Some(parent)).expect("parent");
  assert!(s.exit(child).expect("exit"));
  assert!(s.exit(parent).expect("exit"), "the child leaves in its frame");
  s.set_transition_now(50.0);
  s.tick();
  assert_eq!(pos_x(&s, parent), 0.0, "the parent has no exit to play");
  assert!((pos_x(&s, child) - 5.0).abs() < 1e-4);
  s.set_transition_now(100.0);
  assert!(!s.tick());
  assert_eq!(s.take_freed(), vec![child, parent]);
}

// Delay: an entry's or an endpoint's `delay_ms` holds the write on the
// animation clock, and a held write starting late runs as if started on
// time (the element tracks' catch-up rule).

fn delayed_position(delay_ms: f64) -> Option<NodeTransitionConfig> {
  let motion = NodeMotion { spec: LINEAR_100, delay_ms };
  Some(NodeTransitionConfig {
    position: Some(NodeTransitionEntry { motion, from: None, exit: None }),
    ..Default::default()
  })
}

#[test]
fn delayed_write_holds_then_runs_on_schedule() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, delayed_position(100.0)).expect("config");
  assert!(s.write_transform(id, [10.0, 0.0, 0.0], Q, ONE).expect("write"), "a held write is a change");
  s.set_transition_now(50.0);
  assert!(s.tick(), "a hold keeps the advance live");
  assert_eq!(pos_x(&s, id), 0.0, "nothing moves during the hold");
  // The full-TRS re-send of the held target keeps the hold: the delay does
  // not restart from 50 (50 of the 100 ms hold are left).
  s.write_transform(id, [10.0, 0.0, 0.0], Q, ONE).expect("write");
  assert_eq!(
    s.motion_of(id).expect("motion"),
    vec![MotionState { component: Component::Position, to: vec![10.0, 0.0, 0.0], held_for_ms: Some(50.0) }]
  );
  s.set_transition_now(150.0);
  s.tick();
  assert!((pos_x(&s, id) - 5.0).abs() < 1e-4, "halfway, 50 ms into the 100 ms tween");
  s.set_transition_now(200.0);
  assert!(!s.tick());
  assert_eq!(pos_x(&s, id), 10.0);
  assert_eq!(s.take_settled_transitions(), vec![(id, Component::Position)]);
}

#[test]
fn late_frame_after_a_hold_catches_up() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, delayed_position(100.0)).expect("config");
  s.write_transform(id, [10.0, 0.0, 0.0], Q, ONE).expect("write");
  // The first advance after the slot lands 75 ms late: the tween is
  // already three quarters through, not starting.
  s.set_transition_now(175.0);
  s.tick();
  assert!((pos_x(&s, id) - 7.5).abs() < 1e-4, "got {}", pos_x(&s, id));
}

#[test]
fn newer_write_restarts_the_hold_and_an_immediate_one_supersedes_it() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, delayed_position(100.0)).expect("config");
  s.write_transform(id, [10.0, 0.0, 0.0], Q, ONE).expect("write");
  s.set_transition_now(60.0);
  s.write_transform(id, [20.0, 0.0, 0.0], Q, ONE).expect("write");
  s.set_transition_now(120.0);
  s.tick();
  assert_eq!(pos_x(&s, id), 0.0, "the newer write restarted the delay (due at 160)");
  // A declaration without delay takes over: its write applies now.
  s.set_node_transition(id, all(LINEAR_100)).expect("config");
  s.write_transform(id, [30.0, 0.0, 0.0], Q, ONE).expect("write");
  s.set_transition_now(170.0);
  s.tick();
  assert!((pos_x(&s, id) - 15.0).abs() < 1e-4, "the held write is gone; the immediate one runs from 120");
}

#[test]
fn enter_delay_holds_at_from() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([100.0, 0.0, 0.0], Q, ONE, true);
  let config = NodeTransitionConfig {
    position: Some(NodeTransitionEntry {
      motion: LINEAR_100.into(),
      from: Some(NodeEndpoint { value: [0.0; 3], motion: NodeMotion { spec: LINEAR_100, delay_ms: 100.0 } }),
      exit: None,
    }),
    ..Default::default()
  };
  s.set_node_transition(id, Some(config)).expect("config");
  assert!(s.tick());
  assert_eq!(pos_x(&s, id), 0.0, "snapped to from at the first advance");
  s.set_transition_now(50.0);
  s.tick();
  assert_eq!(pos_x(&s, id), 0.0, "held there");
  s.set_transition_now(150.0);
  s.tick();
  assert!((pos_x(&s, id) - 50.0).abs() < 1e-3, "halfway to the created pose, got {}", pos_x(&s, id));
}

#[test]
fn exit_delay_holds_then_leaves() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  let config = NodeTransitionConfig {
    position: Some(NodeTransitionEntry {
      motion: LINEAR_100.into(),
      from: None,
      exit: Some(NodeEndpoint { value: [0.0; 3], motion: NodeMotion { spec: LINEAR_100, delay_ms: 100.0 } }),
    }),
    ..Default::default()
  };
  s.set_node_transition(id, Some(config)).expect("config");
  s.start_transitions();
  assert!(s.exit(id).expect("exit"), "a held exit keeps the node");
  s.set_transition_now(50.0);
  assert!(s.tick());
  assert_eq!(pos_x(&s, id), 10.0, "holds its pose during the delay");
  assert!(s.leaving(id).expect("leaving"));
  s.set_transition_now(150.0);
  s.tick();
  assert!((pos_x(&s, id) - 5.0).abs() < 1e-4);
  s.set_transition_now(200.0);
  assert!(!s.tick());
  assert_eq!(s.take_freed(), vec![id]);
}

#[test]
fn held_exit_to_the_current_value_frees_when_due() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], Q, ONE, true);
  let config = NodeTransitionConfig {
    position: Some(NodeTransitionEntry {
      motion: LINEAR_100.into(),
      from: None,
      exit: Some(NodeEndpoint { value: [0.0; 3], motion: NodeMotion { spec: LINEAR_100, delay_ms: 100.0 } }),
    }),
    ..Default::default()
  };
  s.set_node_transition(id, Some(config)).expect("config");
  s.start_transitions();
  assert!(s.exit(id).expect("exit"), "the hold itself keeps the node");
  s.set_transition_now(50.0);
  s.tick();
  assert!(s.take_freed().is_empty());
  s.set_transition_now(100.0);
  assert!(!s.tick());
  assert_eq!(s.take_freed(), vec![id], "due, nothing to move: freed");
}

// Stagger: `stagger_ms` on an ancestor spaces the enters and exits that
// begin under it in one frame by `index * stagger_ms`, nearest declaring
// ancestor, occurrence order, counts per frame (mod.rs stagger_delay_for).

fn stagger_group(ms: f64) -> Option<NodeTransitionConfig> {
  Some(NodeTransitionConfig { stagger_ms: Some(ms), ..Default::default() })
}

#[test]
fn stagger_spaces_enters_under_the_declaring_ancestor() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let group = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(group, stagger_group(50.0)).expect("config");
  let kids: Vec<u64> = (0..3)
    .map(|_| {
      let id = s.create([100.0, 0.0, 0.0], Q, ONE, true);
      s.set_parent(id, Some(group)).expect("parent");
      s.set_node_transition(id, enter_from_x(0.0)).expect("config");
      id
    })
    .collect();
  assert!(s.tick());
  for &k in &kids {
    assert_eq!(pos_x(&s, k), 0.0, "every child snaps to from at the first advance");
  }
  s.set_transition_now(50.0);
  s.tick();
  assert!((pos_x(&s, kids[0]) - 50.0).abs() < 1e-3, "index 0 runs at once");
  assert_eq!(pos_x(&s, kids[1]), 0.0, "index 1 is held 50 ms");
  assert_eq!(pos_x(&s, kids[2]), 0.0, "index 2 is held 100 ms");
  s.set_transition_now(100.0);
  s.tick();
  assert_eq!(pos_x(&s, kids[0]), 100.0);
  assert!((pos_x(&s, kids[1]) - 50.0).abs() < 1e-3);
  assert_eq!(pos_x(&s, kids[2]), 0.0);
  s.set_transition_now(200.0);
  assert!(!s.tick());
  assert_eq!(pos_x(&s, kids[2]), 100.0, "the last of the cascade lands");
}

#[test]
fn stagger_spaces_exits_and_the_group_waits_for_the_last() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let group = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(group, stagger_group(50.0)).expect("config");
  let a = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  let b = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  for &k in &[a, b] {
    s.set_parent(k, Some(group)).expect("parent");
    s.set_node_transition(k, exit_to_x(LINEAR_100, 0.0)).expect("config");
  }
  // The consumer's teardown order: children first, then the group.
  s.start_transitions();
  assert!(s.exit(a).expect("exit"));
  assert!(s.exit(b).expect("exit"), "a held exit keeps the node");
  assert!(s.exit(group).expect("exit"), "the group waits on its staggered children");
  // The frame that let go starts the cascade, as of its own stamp.
  s.tick();
  s.set_transition_now(50.0);
  s.tick();
  assert!((pos_x(&s, a) - 5.0).abs() < 1e-3, "index 0 left at once");
  assert_eq!(pos_x(&s, b), 10.0, "index 1 is still held");
  s.set_transition_now(100.0);
  s.tick();
  assert_eq!(s.take_freed(), vec![a], "a settles; b runs, the group waits");
  s.set_transition_now(150.0);
  assert!(!s.tick());
  assert_eq!(s.take_freed(), vec![b, group]);
}

#[test]
fn stagger_counts_per_frame_and_the_nearest_ancestor_wins() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let outer = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(outer, stagger_group(1000.0)).expect("config");
  let inner = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(inner, Some(outer)).expect("parent");
  s.set_node_transition(inner, stagger_group(10.0)).expect("config");
  let make = |s: &mut Spatial, parent: u64| {
    let id = s.create([100.0, 0.0, 0.0], Q, ONE, true);
    s.set_parent(id, Some(parent)).expect("parent");
    s.set_node_transition(id, enter_from_x(0.0)).expect("config");
    id
  };
  let deep0 = make(&mut s, inner);
  let deep1 = make(&mut s, inner);
  let shallow = make(&mut s, outer);
  s.tick();
  let held = |s: &Spatial, id: u64| s.motion_of(id).expect("motion")[0].held_for_ms;
  assert_eq!(held(&s, deep0), None, "inner index 0: immediate");
  assert_eq!(held(&s, deep1), Some(10.0), "inner index 1: the inner group's spacing, never the outer's");
  assert_eq!(held(&s, shallow), None, "the outer group's own first item");
  // A later frame starts its own count at zero.
  s.set_transition_now(16.0);
  let deep2 = make(&mut s, inner);
  s.tick();
  assert_eq!(held(&s, deep2), None, "a fresh frame, index 0 again");
}

#[test]
fn stagger_orchestrates_descendants_only() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let group = s.create([100.0, 0.0, 0.0], Q, ONE, true);
  let config = NodeTransitionConfig {
    stagger_ms: Some(50.0),
    position: Some(position_entry(LINEAR_100, Some([0.0; 3]), None)),
    ..Default::default()
  };
  s.set_node_transition(group, Some(config)).expect("config");
  let plain = s.create([100.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(plain, Some(group)).expect("parent");
  s.set_node_transition(plain, all(LINEAR_100)).expect("config");
  s.tick();
  assert_eq!(s.motion_of(group).expect("motion")[0].held_for_ms, None, "its own enter is not staggered by itself");
  // An ordinary write under the group never staggers.
  s.write_transform(plain, [0.0; 3], Q, ONE).expect("write");
  assert_eq!(s.motion_of(plain).expect("motion")[0].held_for_ms, None);
}

#[test]
fn staggered_exits_index_by_tree_order_whatever_the_call_order() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let group = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(group, stagger_group(50.0)).expect("config");
  let kids: Vec<u64> = (0..3)
    .map(|_| {
      let id = s.create([10.0, 0.0, 0.0], Q, ONE, true);
      s.set_parent(id, Some(group)).expect("parent");
      s.set_node_transition(id, exit_to_x(LINEAR_100, 0.0)).expect("config");
      id
    })
    .collect();
  // A component unmount lets children go last-first; the cascade must
  // still run first-to-last, as the element tree's does.
  s.start_transitions();
  for &k in kids.iter().rev() {
    assert!(s.exit(k).expect("exit"), "leaving at once, the exit itself waits for the advance");
    assert!(s.leaving(k).expect("leaving"));
  }
  assert!(s.exit(group).expect("exit"));
  assert!(s.motion_of(kids[0]).expect("motion").is_empty(), "nothing starts before the advance");
  assert!(s.tick());
  let held = |s: &Spatial, id: u64| s.motion_of(id).expect("motion")[0].held_for_ms;
  assert_eq!(held(&s, kids[0]), None, "the first child is index 0");
  assert_eq!(held(&s, kids[1]), Some(50.0));
  assert_eq!(held(&s, kids[2]), Some(100.0));
  // And they run as of the clock they were let go of at: the first is
  // halfway at 50 even though the advance that started it came at 0.
  s.set_transition_now(50.0);
  s.tick();
  assert!((pos_x(&s, kids[0]) - 5.0).abs() < 1e-3);
  assert!(!run_to(&mut s, 50.0, 250.0));
  assert_eq!(s.take_freed(), vec![kids[0], kids[1], kids[2], group]);
}

#[test]
fn a_deferred_exit_gates_its_node_until_it_runs() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let outer = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(outer, stagger_group(50.0)).expect("config");
  let parent = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(parent, Some(outer)).expect("parent");
  s.set_node_transition(parent, exit_to_x(LINEAR_100, 0.0)).expect("config");
  let child = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(child, Some(parent)).expect("parent");
  s.set_node_transition(child, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  assert!(s.exit(child).expect("exit"));
  assert!(s.exit(parent).expect("exit"));
  // The corpse under it is cut short before the advance: the parent's own
  // exit has not run yet, so its gate must hold.
  s.destroy(child).expect("destroy");
  assert!(s.world(parent).is_ok(), "a deferred exit is not an empty gate");
  assert!(s.tick());
  assert!(s.motion_of(parent).expect("motion").len() == 1, "the parent's exit runs at the advance");
  assert!(!run_to(&mut s, 0.0, 150.0));
  assert_eq!(s.take_freed(), vec![child, parent]);
}

fn weights_entry(from: Option<&[f64]>, exit: Option<&[f64]>) -> Option<NodeTransitionConfig> {
  Some(NodeTransitionConfig {
    weights: Some(NodeTransitionEntry {
      motion: LINEAR_100.into(),
      from: from.map(|v| NodeEndpoint { value: v.to_vec(), motion: LINEAR_100.into() }),
      exit: exit.map(|v| NodeEndpoint { value: v.to_vec(), motion: LINEAR_100.into() }),
    }),
    ..Default::default()
  })
}

fn weights(s: &Spatial, id: u64) -> Vec<f64> {
  s.weights_of(id).expect("weights").to_vec()
}

#[test]
fn weights_lane_enters_animates_writes_and_exits() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_weights(id, &[1.0, 0.5]).expect("weights");
  s.set_node_transition(id, weights_entry(Some(&[0.0, 0.0]), Some(&[0.0, 0.0]))).expect("config");
  assert!(s.tick(), "the enter starts at the advance");
  assert_eq!(weights(&s, id), vec![0.0, 0.0], "the first advance snaps to from");
  s.set_transition_now(50.0);
  assert!(s.tick());
  assert_eq!(weights(&s, id), vec![0.5, 0.25], "halfway to the held register");
  s.set_transition_now(100.0);
  assert!(!s.tick());
  assert_eq!(weights(&s, id), vec![1.0, 0.5], "settles on the held register");
  assert_eq!(s.take_settled_transitions(), vec![(id, Component::Weights)]);
  // A write through the declaration animates; the same write again is a
  // no-op; a raw set_weights is overwritten by the running track.
  assert!(s.write_weights(id, &[0.0, 1.0], None).expect("write"));
  s.set_transition_now(125.0);
  s.tick();
  // The same target again is left alone: the tween does not restart.
  assert!(s.write_weights(id, &[0.0, 1.0], None).expect("write again"), "a track runs");
  assert!(s.motion_of(id).expect("motion").iter().any(|m| m.component == Component::Weights && m.to == vec![0.0, 1.0]));
  s.set_transition_now(150.0);
  assert!(s.tick());
  assert_eq!(weights(&s, id), vec![0.5, 0.75]);
  s.set_transition_now(200.0);
  assert!(!s.tick());
  assert_eq!(weights(&s, id), vec![0.0, 1.0]);
  assert_eq!(s.take_settled_transitions(), vec![(id, Component::Weights)]);
  // The exit: the register animates to its exit lanes and the node frees
  // at the settle, no settled event.
  assert!(s.exit(id).expect("exit"), "an exit with somewhere to go keeps the node");
  s.set_transition_now(250.0);
  assert!(s.tick());
  assert_eq!(weights(&s, id), vec![0.0, 0.5], "halfway out");
  assert!(s.take_freed().is_empty());
  s.set_transition_now(300.0);
  assert!(!s.tick());
  assert_eq!(s.take_freed(), vec![id]);
  assert!(s.take_settled_transitions().is_empty(), "an exit settle is not an event");
}

#[test]
fn weights_write_takes_a_one_off_motion_and_snaps_without_one() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_weights(id, &[0.0]).expect("weights");
  // No declaration: the write snaps, exactly set_weights.
  assert!(s.write_weights(id, &[0.25], None).expect("write"));
  assert_eq!(weights(&s, id), vec![0.25]);
  assert!(!s.tick(), "a snap runs no track");
  // A motion on the write animates without any declaration; the write
  // may widen the register (a new target weighs from zero).
  assert!(s.write_weights(id, &[1.0, 1.0], Some(LINEAR_100.into())).expect("write"));
  s.set_transition_now(50.0);
  assert!(s.tick());
  assert_eq!(weights(&s, id), vec![0.625, 0.5]);
  s.set_transition_now(100.0);
  assert!(!s.tick());
  assert_eq!(weights(&s, id), vec![1.0, 1.0]);
  assert_eq!(s.take_settled_transitions(), vec![(id, Component::Weights)]);
  // Clearing a declaration cancels a running weights track in place.
  s.set_node_transition(id, weights_entry(None, None)).expect("config");
  assert!(s.write_weights(id, &[0.0, 0.0], None).expect("write"));
  s.set_transition_now(150.0);
  s.tick();
  assert_eq!(weights(&s, id), vec![0.5, 0.5]);
  s.set_node_transition(id, None).expect("clear");
  assert!(!s.tick());
  assert_eq!(weights(&s, id), vec![0.5, 0.5], "kept mid-flight");
  assert!(s.take_settled_transitions().is_empty());
}

#[test]
fn write_before_the_first_stamp_starts_at_the_first_advanced_frame() {
  // Scene setup writes its targets before any frame stamped the clock
  // (okf/done/transition-clock-startup-anchor.md): the track begins at the
  // first frame that advances it, whatever app time the stamp carries.
  let mut s = Spatial::new();
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, all(LINEAR_100)).expect("config");
  assert!(s.write_transform(id, [10.0, 0.0, 0.0], Q, ONE).expect("write"));
  s.tick();

  s.set_transition_now(60_000.0);
  assert!(s.tick(), "track runs");
  assert!(pos_x(&s, id).abs() < 1e-4, "at its start, got {}", pos_x(&s, id));
  s.set_transition_now(60_050.0);
  s.tick();
  assert!((pos_x(&s, id) - 5.0).abs() < 1e-4, "halfway 50 ms in, got {}", pos_x(&s, id));
}

// Time scale (okf/done/native-motion-time-scale.md): a node's `time_scale`
// is the rate its subtree's motion runs at, the nearest declaring ancestor
// winning. Time lives on the track, so a rate change or a domain change
// never rebases anything: the next step is just scaled differently.

#[test]
fn a_frozen_subtree_holds_and_resumes_from_where_it_was() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let world = s.create([0.0; 3], Q, ONE, true);
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(id, Some(world)).expect("parent");
  s.set_node_transition(id, all(LINEAR_100)).expect("config");
  s.write_transform(id, [10.0, 0.0, 0.0], Q, ONE).expect("write");
  assert!(run_to(&mut s, 0.0, 50.0));
  assert!((pos_x(&s, id) - 5.0).abs() < 1e-4);
  assert!(s.set_time_scale(world, Some(0.0)).expect("scale"), "the rate changed");
  assert_eq!(s.time_rate(id).expect("rate"), 0.0, "inherited from the declaring ancestor");
  // Frozen: the pose holds, and a frozen track is no frame demand.
  assert!(!run_to(&mut s, 50.0, 400.0), "a frozen scene asks for nothing");
  assert!((pos_x(&s, id) - 5.0).abs() < 1e-4, "held, got {}", pos_x(&s, id));
  assert!(s.motion_of(id).expect("motion").len() == 1, "the track is still there");
  // Resumed: it continues from 5 at app rate, not from where app time is.
  assert!(s.set_time_scale(world, None).expect("scale"));
  s.set_transition_now(416.0);
  assert!(s.tick(), "live again");
  assert!((pos_x(&s, id) - 6.6).abs() < 1e-3, "16 ms further, got {}", pos_x(&s, id));
  assert!(!run_to(&mut s, 416.0, 500.0));
  assert_eq!(pos_x(&s, id), 10.0);
  assert_eq!(s.take_settled_transitions(), vec![(id, Component::Position)]);
}

#[test]
fn a_declaring_child_keeps_running_inside_a_frozen_parent() {
  // Godot's process_mode shape: the nearest declaration wins, never a
  // product, so a preview inside a paused world can spin.
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let world = s.create([0.0; 3], Q, ONE, true);
  s.set_time_scale(world, Some(0.0)).expect("scale");
  let frozen = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(frozen, Some(world)).expect("parent");
  let preview = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(preview, Some(world)).expect("parent");
  s.set_time_scale(preview, Some(1.0)).expect("scale");
  let spinner = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(spinner, Some(preview)).expect("parent");
  for &n in &[frozen, spinner] {
    s.set_node_transition(n, all(LINEAR_100)).expect("config");
    s.write_transform(n, [10.0, 0.0, 0.0], Q, ONE).expect("write");
  }
  assert_eq!(s.time_rate(frozen).expect("rate"), 0.0);
  assert_eq!(s.time_rate(spinner).expect("rate"), 1.0, "the declaring child's subtree runs at its own rate");
  assert!(run_to(&mut s, 0.0, 50.0), "the spinner is demand");
  assert_eq!(pos_x(&s, frozen), 0.0);
  assert!((pos_x(&s, spinner) - 5.0).abs() < 1e-4);
  // Clearing the child's declaration folds it back under the world's.
  s.set_time_scale(preview, None).expect("scale");
  assert_eq!(s.time_rate(spinner).expect("rate"), 0.0);
  assert!(!run_to(&mut s, 50.0, 200.0));
  assert!((pos_x(&s, spinner) - 5.0).abs() < 1e-4);
}

#[test]
fn a_rate_scales_every_step_and_is_refused_when_not_a_rate() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(id, all(LINEAR_100)).expect("config");
  s.set_time_scale(id, Some(0.5)).expect("scale");
  s.write_transform(id, [10.0, 0.0, 0.0], Q, ONE).expect("write");
  assert!(run_to(&mut s, 0.0, 100.0));
  assert!((pos_x(&s, id) - 5.0).abs() < 1e-4, "half speed: halfway after the full duration");
  assert!(!run_to(&mut s, 100.0, 200.0));
  assert_eq!(pos_x(&s, id), 10.0);
  assert!(s.set_time_scale(id, Some(-1.0)).is_err(), "reverse is a player's speed");
  assert!(s.set_time_scale(id, Some(f64::NAN)).is_err());
  assert!(s.set_time_scale(id, Some(f64::INFINITY)).is_err());
  assert_eq!(s.time_rate(id).expect("rate"), 0.5, "a refused write changes nothing");
  assert!(!s.set_time_scale(id, Some(0.5)).expect("scale"), "an unchanged rate reports no change");
}

#[test]
fn a_rate_follows_the_node_through_reparenting_and_orphaning() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let slow = s.create([0.0; 3], Q, ONE, true);
  s.set_time_scale(slow, Some(0.0)).expect("scale");
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(id, Some(slow)).expect("parent");
  s.set_node_transition(id, all(LINEAR_100)).expect("config");
  s.write_transform(id, [10.0, 0.0, 0.0], Q, ONE).expect("write");
  assert!(!run_to(&mut s, 0.0, 150.0), "frozen");
  assert_eq!(pos_x(&s, id), 0.0);
  // Reparented into app time at 150: the next step is the next frame's,
  // never the 150 ms the track sat frozen through.
  s.set_parent(id, None).expect("parent");
  assert_eq!(s.time_rate(id).expect("rate"), 1.0);
  s.set_transition_now(166.0);
  assert!(s.tick());
  assert!((pos_x(&s, id) - 1.6).abs() < 1e-3, "one 16 ms step, got {}", pos_x(&s, id));
  // Back under the frozen node, mid-flight: holds again.
  s.set_parent(id, Some(slow)).expect("parent");
  assert!(!run_to(&mut s, 166.0, 300.0));
  assert!((pos_x(&s, id) - 1.6).abs() < 1e-3);
  // Destroying the frozen parent orphans the child into app time.
  s.destroy(slow).expect("destroy");
  assert_eq!(s.time_rate(id).expect("rate"), 1.0);
  s.set_transition_now(316.0);
  assert!(s.tick());
  assert!((pos_x(&s, id) - 3.2).abs() < 1e-3, "got {}", pos_x(&s, id));
}

#[test]
fn a_hold_under_a_frozen_node_waits_and_catches_up_on_resume() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let world = s.create([0.0; 3], Q, ONE, true);
  let id = s.create([0.0; 3], Q, ONE, true);
  s.set_parent(id, Some(world)).expect("parent");
  s.set_node_transition(id, delayed_position(100.0)).expect("config");
  s.write_transform(id, [10.0, 0.0, 0.0], Q, ONE).expect("write");
  assert!(run_to(&mut s, 0.0, 50.0), "a hold on a moving node is demand");
  assert_eq!(s.motion_of(id).expect("motion")[0].held_for_ms, Some(50.0));
  s.set_time_scale(world, Some(0.0)).expect("scale");
  assert!(!run_to(&mut s, 50.0, 500.0), "a frozen hold is not");
  assert_eq!(s.motion_of(id).expect("motion")[0].held_for_ms, Some(50.0), "the hold did not count down");
  assert_eq!(pos_x(&s, id), 0.0);
  // Resumed at 500: the slot is at 550; a frame landing at 580 finds the
  // tween 30 ms in, as if every frame had landed.
  s.set_time_scale(world, None).expect("scale");
  s.set_transition_now(580.0);
  assert!(s.tick());
  assert!((pos_x(&s, id) - 3.0).abs() < 1e-3, "got {}", pos_x(&s, id));
}

#[test]
fn a_leaving_node_ignores_its_own_declaration() {
  // Removing the frozen node itself never strands it: it leaves at the rate
  // of the parent it leaves from.
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let world = s.create([0.0; 3], Q, ONE, true);
  let going = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(going, Some(world)).expect("parent");
  s.set_time_scale(going, Some(0.0)).expect("scale");
  s.set_node_transition(going, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  assert!(s.exit(going).expect("exit"));
  assert_eq!(s.time_rate(going).expect("rate"), 1.0, "its own freeze does not count");
  assert!(s.set_time_scale(going, Some(0.0)).is_ok(), "a later declaration is stored");
  assert_eq!(s.time_rate(going).expect("rate"), 1.0, "and does not count either");
  assert!(!run_to(&mut s, 0.0, 150.0));
  assert_eq!(s.take_freed(), vec![going]);
}

#[test]
fn a_leaving_node_under_a_stagger_group_ignores_its_own_declaration() {
  // The staggered path marks the node leaving before its exit starts: the
  // rate must follow at once, or the deferred start would run frozen.
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let group = s.create([0.0; 3], Q, ONE, true);
  s.set_node_transition(group, stagger_group(50.0)).expect("config");
  let going = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(going, Some(group)).expect("parent");
  s.set_time_scale(going, Some(0.0)).expect("scale");
  s.set_node_transition(going, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  assert!(s.exit(going).expect("exit"));
  assert_eq!(s.time_rate(going).expect("rate"), 1.0, "its own freeze does not count");
  assert!(!run_to(&mut s, 0.0, 150.0));
  assert_eq!(s.take_freed(), vec![going]);
}

#[test]
fn lifecycle_under_a_frozen_node_waits_for_its_time() {
  let mut s = Spatial::new();
  s.set_transition_now(0.0);
  let world = s.create([0.0; 3], Q, ONE, true);
  s.set_time_scale(world, Some(0.0)).expect("scale");
  // An exit under a frozen node: the node leaves at once and stays a ghost
  // where it stands until its time moves again.
  let going = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(going, Some(world)).expect("parent");
  s.set_node_transition(going, exit_to_x(LINEAR_100, 0.0)).expect("config");
  s.start_transitions();
  assert!(s.exit(going).expect("exit"));
  // A node created frozen with an enter sits at its `from`.
  let coming = s.create([10.0, 0.0, 0.0], Q, ONE, true);
  s.set_parent(coming, Some(world)).expect("parent");
  s.set_node_transition(coming, enter_from_x(0.0)).expect("config");
  assert!(!run_to(&mut s, 0.0, 300.0));
  assert!(s.leaving(going).expect("leaving"), "still a ghost");
  assert_eq!(pos_x(&s, going), 10.0);
  assert_eq!(pos_x(&s, coming), 0.0, "parked at its from");
  assert!(s.take_freed().is_empty());
  s.set_time_scale(world, Some(1.0)).expect("scale");
  assert!(!run_to(&mut s, 300.0, 450.0));
  assert_eq!(s.take_freed(), vec![going]);
  assert_eq!(pos_x(&s, coming), 10.0);
  assert_eq!(s.take_settled_transitions(), vec![(coming, Component::Position)]);
}

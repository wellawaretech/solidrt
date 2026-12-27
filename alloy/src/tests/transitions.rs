use crate::rendertree::{transitions, *};

// A detached rect under a root view, painted once, with a transition declared
// for every property: the shape a `<d-rect transition={{ all: ... }}>` write
// hits after the element's first frame.
fn tree_with_animated_rect(spec: TransitionSpec) -> RenderTree {
  tree_with_entry(spec.into())
}

fn tree_with_entry(entry: TransitionEntry) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().no_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig { all: Some(entry), ..Default::default() }));
    Damage::None
  });
  paint(&tree, 2);
  tree
}

fn rect_x(tree: &RenderTree, id: u64) -> f32 {
  match tree.node(id).anim_value(AnimProp::X).expect("rect x readable") {
    transitions::AnimValue::Scalar(v) => v,
    other => panic!("x is a scalar, got {other:?}"),
  }
}

fn scalar(v: f32) -> transitions::AnimValue {
  transitions::AnimValue::Scalar(v)
}

// A lifecycle endpoint on the entry's own motion (LINEAR_100, no delay),
// the shape the decoder builds for a bare `from`/`exit` value.
fn endpoint(value: transitions::AnimValue) -> Endpoint {
  Endpoint { value, spec: LINEAR_100, delay_ms: 0.0 }
}

fn held(value: transitions::AnimValue, delay_ms: f32) -> Endpoint {
  Endpoint { value, spec: LINEAR_100, delay_ms }
}

// Stands in for the frame that painted the node: only a shown node animates
// its writes (Element::painted, stamped by the paint walk).
fn paint(tree: &RenderTree, id: u64) {
  tree.node(id).lifecycle.painted.set(true);
}

const LINEAR_100: TransitionSpec = TransitionSpec::Tween { duration_ms: 100.0, curve: Curve::Linear };

#[test]
fn tween_write_animates_then_settles() {
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.set_transition_now(1000.0);
  assert!(tree.transition_write(2, AnimProp::X, Some(scalar(80.0))), "write consumed as a transition");
  // The write itself moves nothing; the first advance at the same clock
  // paints the from-value.
  assert_eq!(rect_x(&tree, 2), 0.0);
  assert!(tree.advance_transitions(), "track runs");
  assert_eq!(rect_x(&tree, 2), 0.0);

  tree.set_transition_now(1050.0);
  assert!(tree.advance_transitions());
  assert!((rect_x(&tree, 2) - 40.0).abs() < 0.01, "linear halfway, got {}", rect_x(&tree, 2));

  tree.set_transition_now(1100.0);
  assert!(!tree.advance_transitions(), "settled");
  assert_eq!(rect_x(&tree, 2), 80.0, "settles on the exact target");
}

#[test]
fn tween_retarget_restarts_from_current_value() {
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(100.0)));
  tree.set_transition_now(50.0);
  tree.advance_transitions();
  assert!((rect_x(&tree, 2) - 50.0).abs() < 0.01);

  // Retarget mid-flight: CSS semantics, restart from the current value with
  // the full duration.
  tree.transition_write(2, AnimProp::X, Some(scalar(0.0)));
  tree.set_transition_now(100.0);
  tree.advance_transitions();
  assert!((rect_x(&tree, 2) - 25.0).abs() < 0.01, "halfway back from 50, got {}", rect_x(&tree, 2));
  tree.set_transition_now(150.0);
  assert!(!tree.advance_transitions());
  assert_eq!(rect_x(&tree, 2), 0.0);
}

#[test]
fn spring_moves_toward_target_and_settles() {
  let mut tree = tree_with_animated_rect(TransitionSpec::spring(300.0, 0.0));
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(100.0)));
  let mut last = 0.0f32;
  let mut now = 0.0f64;
  let mut active = true;
  // Critically damped: monotone approach, no overshoot.
  for _ in 0..600 {
    now += 16.0;
    tree.set_transition_now(now);
    active = tree.advance_transitions();
    let x = rect_x(&tree, 2);
    assert!(x >= last - 1e-3, "monotone approach, {x} after {last}");
    assert!(x <= 100.0 + 1e-3, "no overshoot at bounce 0, got {x}");
    last = x;
    if !active {
      break;
    }
  }
  assert!(!active, "spring settles within the loop");
  assert_eq!(rect_x(&tree, 2), 100.0);
}

// Far out a 32-bit value has steps wider than the settle threshold: the last
// of the way there must not round away in every frame.
#[test]
fn a_spring_settles_far_from_zero() {
  for to in [16_384.0f32, 59_600.0, 1_000_000.0] {
    let step = f32::from_bits(to.to_bits() + 1) - to;
    for (duration, dt) in [(250.0, 16.0), (2000.0, 4.0)] {
      for from in [to - step, to + 2.0 * step, to - 300.0] {
        let spec = TransitionSpec::spring(duration, 0.0);
        let mut tree = tree_with_animated_rect(spec);
        tree.set_transition_now(0.0);
        tree.edit(2, |el| el.set_anim_value(AnimProp::X, scalar(from)));
        tree.transition_write(2, AnimProp::X, Some(scalar(to)));
        let mut frames = 0;
        loop {
          frames += 1;
          tree.set_transition_now(frames as f64 * dt);
          if !tree.advance_transitions() {
            break;
          }
          assert!((frames as f64) * dt < 4.0 * duration as f64, "from {from} to {to} over {duration} ms settles");
        }
        assert_eq!(rect_x(&tree, 2), to);
      }
    }
  }
}

#[test]
fn bouncy_spring_overshoots() {
  let mut tree = tree_with_animated_rect(TransitionSpec::spring(300.0, 0.5));
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(100.0)));
  let mut peak = 0.0f32;
  let mut now = 0.0f64;
  for _ in 0..600 {
    now += 16.0;
    tree.set_transition_now(now);
    let active = tree.advance_transitions();
    peak = peak.max(rect_x(&tree, 2));
    if !active {
      break;
    }
  }
  assert!(peak > 100.5, "bounce 0.5 overshoots the target, peaked at {peak}");
  assert_eq!(rect_x(&tree, 2), 100.0);
}

#[test]
fn spring_retarget_keeps_velocity() {
  let mut tree = tree_with_animated_rect(TransitionSpec::spring(400.0, 0.0));
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(100.0)));
  // Build up speed toward 100.
  tree.set_transition_now(80.0);
  tree.advance_transitions();
  let at_retarget = rect_x(&tree, 2);
  assert!(at_retarget > 1.0 && at_retarget < 99.0);

  // New target behind the motion: carried velocity keeps the value moving
  // forward briefly before it turns around (the retargeting-continuity
  // property a restarted tween lacks).
  tree.transition_write(2, AnimProp::X, Some(scalar(0.0)));
  tree.set_transition_now(96.0);
  tree.advance_transitions();
  assert!(rect_x(&tree, 2) > at_retarget, "carried velocity overshoots past {at_retarget}, got {}", rect_x(&tree, 2));
}

#[test]
fn mount_writes_snap() {
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().no_layout());
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig { all: Some(LINEAR_100.into()), ..Default::default() }));
    Damage::None
  });
  // Not inserted yet: the write is not consumed, the normal path snaps it.
  assert!(!tree.transition_write(2, AnimProp::X, Some(scalar(80.0))));
  // Inserted but not painted since (JSX attaches a template's children
  // before the effect that writes their props runs): still a mount write,
  // still a snap.
  tree.insert_node(1, 2, None).expect("insert");
  assert!(!tree.transition_write(2, AnimProp::X, Some(scalar(80.0))), "unpainted node snaps");
  assert!(!tree.advance_transitions(), "no track started");
  // Painted once: the same write animates.
  paint(&tree, 2);
  assert!(tree.transition_write(2, AnimProp::X, Some(scalar(80.0))), "painted node animates");
  assert!(tree.advance_transitions());
}

#[test]
fn unpainted_write_retargets_enter_animation() {
  // The explicit enter animation is the one track that runs before the
  // first paint; a write reaching the node after the advance started it
  // (a transition-end handler's) joins it instead of snapping it away.
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().no_layout());
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig {
      props: vec![(
        AnimProp::X,
        TransitionEntry { spec: LINEAR_100, delay_ms: 0.0, from: Some(endpoint(scalar(100.0))), exit: None },
      )],
      ..Default::default()
    }));
    match &mut el.kind {
      ElementKind::Rectangle(r) => r.set_x(Some(40.0)),
      _ => unreachable!(),
    }
  });
  tree.insert_node(1, 2, None).expect("insert");
  assert!(tree.advance_transitions());
  assert_eq!(rect_x(&tree, 2), 100.0, "the advance snaps to from");
  assert!(tree.transition_write(2, AnimProp::X, Some(scalar(0.0))), "retargets the enter track");
  tree.set_transition_now(50.0);
  assert!(tree.advance_transitions());
  assert!((rect_x(&tree, 2) - 50.0).abs() < 0.01, "halfway from 100 to the new target, got {}", rect_x(&tree, 2));
  tree.set_transition_now(100.0);
  assert!(!tree.advance_transitions());
  assert_eq!(rect_x(&tree, 2), 0.0);
}

#[test]
fn non_numeric_write_cancels_running_track() {
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(80.0)));
  tree.set_transition_now(30.0);
  tree.advance_transitions();
  // A null/non-numeric write takes over: not consumed, and the track is
  // gone so the next advance cannot overwrite the snap.
  assert!(!tree.transition_write(2, AnimProp::X, None));
  assert!(!tree.advance_transitions());
}

#[test]
fn undeclared_property_is_not_consumed() {
  let mut tree = RenderTree::new();
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().no_layout());
  tree.insert_node(1, 2, None).expect("insert");
  paint(&tree, 2);
  assert!(!tree.transition_write(2, AnimProp::X, Some(scalar(80.0))), "no transition declared");
}

#[test]
fn attached_geometry_is_not_animatable() {
  // An attached rect's x is detached-only; the write must fall through so
  // the property path raises its usual error.
  let mut tree = RenderTree::new();
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  paint(&tree, 2);
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig { all: Some(LINEAR_100.into()), ..Default::default() }));
    Damage::None
  });
  assert!(!tree.transition_write(2, AnimProp::X, Some(scalar(80.0))));
}

#[test]
fn paused_clock_holds_values() {
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(80.0)));
  tree.set_transition_now(50.0);
  tree.advance_transitions();
  let held = rect_x(&tree, 2);
  // Same clock again (scale-0 ticks): active, but nothing moves and no
  // damage is produced.
  let revision = tree.revision();
  assert!(tree.advance_transitions());
  assert_eq!(rect_x(&tree, 2), held);
  assert_eq!(tree.revision(), revision, "a held advance writes nothing");
}

#[test]
fn destroyed_node_drops_its_track() {
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(80.0)));
  tree.destroy_node(2).expect("destroy");
  tree.set_transition_now(50.0);
  assert!(!tree.advance_transitions(), "track of a destroyed node is swept");
}

#[test]
fn curve_endpoints_and_shape() {
  let ease_out = Curve::Bezier(0.0, 0.0, 0.58, 1.0);
  assert!((ease_out.eval(0.0)).abs() < 1e-4);
  assert!((ease_out.eval(1.0) - 1.0).abs() < 1e-4);
  // ease-out front-loads progress.
  assert!(ease_out.eval(0.5) > 0.6);
  assert_eq!(Curve::Linear.eval(0.25), 0.25);
}

#[test]
fn radius_animates_uniform_only() {
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.set_transition_now(0.0);
  assert!(tree.transition_write(2, AnimProp::Radius, Some(scalar(8.0))), "unset radius reads as 0");
  tree.edit(2, |el| match &mut el.kind {
    ElementKind::Rectangle(r) => r.set_radius(Some([1.0, 2.0, 3.0, 4.0])),
    _ => unreachable!(),
  });
  assert!(!tree.transition_write(2, AnimProp::Radius, Some(scalar(8.0))), "per-corner radii snap");
}

#[test]
fn color_animates_in_oklab_and_settles() {
  use crate::renderer::Color;
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.set_transition_now(0.0);
  // Rect default color is whatever PaintState defaults to; write a known
  // start through the setter first (snap path), then animate to blue.
  tree.edit(2, |el| {
    el.set_anim_value(AnimProp::Color, transitions::AnimValue::Color(Color::new_srgba(1.0, 0.0, 0.0, 1.0)))
  });
  let consumed = tree.transition_write(
    2,
    AnimProp::Color,
    Some(transitions::AnimValue::Color(Color::new_srgba(0.0, 0.0, 1.0, 1.0))),
  );
  assert!(consumed, "color write consumed");

  tree.set_transition_now(50.0);
  assert!(tree.advance_transitions());
  let mid = match tree.node(2).anim_value(AnimProp::Color).expect("color readable") {
    transitions::AnimValue::Color(c) => c,
    other => panic!("expected color, got {other:?}"),
  };
  // Halfway in oklab: still clearly saturated (not the gray/mud a linear
  // sRGB midpoint gives, whose red and blue would both sit at 0.5).
  assert!(mid.red > 0.05 && mid.blue > 0.05, "midpoint carries both endpoints: {mid:?}");
  assert!(mid.green < 0.4, "no green invented: {mid:?}");

  tree.set_transition_now(100.0);
  assert!(!tree.advance_transitions(), "settled");
  let end = match tree.node(2).anim_value(AnimProp::Color).expect("color readable") {
    transitions::AnimValue::Color(c) => c,
    other => panic!("expected color, got {other:?}"),
  };
  assert!((end.blue - 1.0).abs() < 1e-3 && end.red < 1e-3, "exact target: {end:?}");
}

#[test]
fn oklab_roundtrip_is_exact_enough() {
  use crate::renderer::Color;
  for (r, g, b, a) in
    [(1.0, 0.0, 0.0, 1.0), (0.0, 1.0, 0.0, 0.5), (0.1, 0.2, 0.9, 0.0), (1.0, 1.0, 1.0, 1.0), (0.0, 0.0, 0.0, 1.0)]
  {
    let c = Color::new_srgba(r, g, b, a);
    let rt = transitions::test_oklab_roundtrip(c);
    assert!(
      (rt.red - r).abs() < 1e-3
        && (rt.green - g).abs() < 1e-3
        && (rt.blue - b).abs() < 1e-3
        && (rt.alpha - a).abs() < 1e-3,
      "roundtrip drifted: ({r},{g},{b},{a}) -> {rt:?}"
    );
  }
}

#[test]
fn batched_advance_bumps_revision_once() {
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.create_node(3, Rectangle::default().no_layout());
  tree.insert_node(1, 3, None).expect("insert");
  paint(&tree, 3);
  tree.edit(3, |el| {
    el.transitions = Some(Box::new(TransitionConfig { all: Some(LINEAR_100.into()), ..Default::default() }));
    Damage::None
  });
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(80.0)));
  tree.transition_write(2, AnimProp::Y, Some(scalar(40.0)));
  tree.transition_write(3, AnimProp::X, Some(scalar(60.0)));
  tree.set_transition_now(50.0);
  let before = tree.revision();
  tree.advance_transitions();
  assert_eq!(tree.revision(), before + 1, "one bump per advance, not per write");
}

#[test]
fn delayed_write_holds_then_animates() {
  let mut tree = tree_with_entry(TransitionEntry { spec: LINEAR_100, delay_ms: 50.0, from: None, exit: None });
  tree.set_transition_now(0.0);
  assert!(tree.transition_write(2, AnimProp::X, Some(scalar(80.0))), "held write is consumed");
  assert!(tree.advance_transitions(), "active while held");
  tree.set_transition_now(30.0);
  assert!(tree.advance_transitions());
  assert_eq!(rect_x(&tree, 2), 0.0, "nothing moves during the hold");

  // The hold expires at 50; the write applies as if written then.
  tree.set_transition_now(50.0);
  assert!(tree.advance_transitions());
  tree.set_transition_now(100.0);
  assert!(tree.advance_transitions());
  assert!((rect_x(&tree, 2) - 40.0).abs() < 0.01, "halfway 50ms after activation, got {}", rect_x(&tree, 2));
  tree.set_transition_now(150.0);
  assert!(!tree.advance_transitions(), "settled");
  assert_eq!(rect_x(&tree, 2), 80.0);
  assert_eq!(tree.take_settled_transitions(), vec![(2, AnimProp::X)]);
}

#[test]
fn held_write_catches_up_past_a_late_frame() {
  // The activating frame lands 50ms past the slot: the track runs as if it
  // had started at the slot, not at the frame.
  let mut tree = tree_with_entry(TransitionEntry { spec: LINEAR_100, delay_ms: 50.0, from: None, exit: None });
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(80.0)));
  tree.advance_transitions();
  tree.set_transition_now(100.0);
  assert!(tree.advance_transitions());
  assert!((rect_x(&tree, 2) - 40.0).abs() < 0.01, "halfway at the late frame, got {}", rect_x(&tree, 2));
  tree.set_transition_now(150.0);
  assert!(!tree.advance_transitions(), "settles on the slot's clock");
  assert_eq!(rect_x(&tree, 2), 80.0);
}

#[test]
fn held_spring_catches_up_past_a_late_frame() {
  // The same for a spring: one late frame integrates the overshoot too, so
  // the state matches a spring written at the slot and advanced since.
  let spec = TransitionSpec::spring(300.0, 0.0);
  let mut held = tree_with_entry(TransitionEntry { spec, delay_ms: 50.0, from: None, exit: None });
  held.set_transition_now(0.0);
  held.transition_write(2, AnimProp::X, Some(scalar(80.0)));
  held.advance_transitions();
  held.set_transition_now(200.0);
  held.advance_transitions();

  let mut reference = tree_with_animated_rect(spec);
  reference.set_transition_now(50.0);
  reference.transition_write(2, AnimProp::X, Some(scalar(80.0)));
  reference.advance_transitions();
  reference.set_transition_now(200.0);
  reference.advance_transitions();
  assert!(
    (rect_x(&held, 2) - rect_x(&reference, 2)).abs() < 1e-3,
    "held {} vs written at the slot {}",
    rect_x(&held, 2),
    rect_x(&reference, 2)
  );
}

#[test]
fn newer_write_replaces_held_write() {
  let mut tree = tree_with_entry(TransitionEntry { spec: LINEAR_100, delay_ms: 50.0, from: None, exit: None });
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(80.0)));
  tree.set_transition_now(30.0);
  // Replaces the hold and restarts its delay: due at 80, target 40.
  tree.transition_write(2, AnimProp::X, Some(scalar(40.0)));
  tree.set_transition_now(60.0);
  assert!(tree.advance_transitions());
  assert_eq!(rect_x(&tree, 2), 0.0, "first write's activation time no longer applies");
  tree.set_transition_now(80.0);
  tree.advance_transitions();
  tree.set_transition_now(180.0);
  assert!(!tree.advance_transitions());
  assert_eq!(rect_x(&tree, 2), 40.0, "only the newer write ran");
  assert_eq!(tree.take_settled_transitions().len(), 1, "one settle for the pair");
}

#[test]
fn snap_write_drops_held_write() {
  let mut tree = tree_with_entry(TransitionEntry { spec: LINEAR_100, delay_ms: 50.0, from: None, exit: None });
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(80.0)));
  assert!(!tree.transition_write(2, AnimProp::X, None), "snap write falls through");
  tree.set_transition_now(100.0);
  assert!(!tree.advance_transitions(), "the held write is gone");
  assert_eq!(rect_x(&tree, 2), 0.0);
}

#[test]
fn held_write_of_destroyed_node_drains_silently() {
  let mut tree = tree_with_entry(TransitionEntry { spec: LINEAR_100, delay_ms: 50.0, from: None, exit: None });
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(80.0)));
  tree.destroy_node(2).expect("destroy");
  tree.set_transition_now(100.0);
  assert!(!tree.advance_transitions(), "due hold for a dead node drops without a track");
  assert!(tree.take_settled_transitions().is_empty());
}

#[test]
fn enter_from_animates_first_attach_only() {
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().no_layout());
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig {
      props: vec![(
        AnimProp::X,
        TransitionEntry { spec: LINEAR_100, delay_ms: 0.0, from: Some(endpoint(scalar(100.0))), exit: None },
      )],
      ..Default::default()
    }));
    match &mut el.kind {
      ElementKind::Rectangle(r) => r.set_x(Some(40.0)),
      _ => unreachable!(),
    }
  });
  tree.insert_node(1, 2, None).expect("insert");
  assert_eq!(rect_x(&tree, 2), 40.0, "the attach itself leaves the mounted value");
  assert!(tree.advance_transitions(), "the enter starts at the frame's advance");
  assert_eq!(rect_x(&tree, 2), 100.0, "the first advance snaps to from");
  tree.set_transition_now(50.0);
  assert!(tree.advance_transitions());
  assert!((rect_x(&tree, 2) - 70.0).abs() < 0.01, "halfway from 100 to the mounted 40, got {}", rect_x(&tree, 2));
  tree.set_transition_now(100.0);
  assert!(!tree.advance_transitions());
  assert_eq!(rect_x(&tree, 2), 40.0, "settles on the mounted value");
  assert_eq!(tree.take_settled_transitions(), vec![(2, AnimProp::X)], "enter animations report their settle");

  // A move re-runs no enter animation.
  tree.detach_node(1, 2).expect("detach");
  tree.insert_node(1, 2, None).expect("insert");
  assert_eq!(rect_x(&tree, 2), 40.0);
  tree.set_transition_now(150.0);
  assert!(!tree.advance_transitions(), "no track after a re-insert");
}

// The config and the mounted value may land after the insert (a template
// child's props effect, a dynamic `transition` prop on a template root):
// the enter still plays, from `from` to what the node holds at the advance.
#[test]
fn enter_from_plays_when_config_lands_after_attach() {
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().no_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig {
      props: vec![(
        AnimProp::X,
        TransitionEntry { spec: LINEAR_100, delay_ms: 0.0, from: Some(endpoint(scalar(100.0))), exit: None },
      )],
      ..Default::default()
    }));
    Damage::None
  });
  assert!(!tree.transition_write(2, AnimProp::X, Some(scalar(40.0))), "a mount-tick write snaps");
  tree.edit(2, |el| match &mut el.kind {
    ElementKind::Rectangle(r) => r.set_x(Some(40.0)),
    _ => unreachable!(),
  });
  assert!(tree.advance_transitions());
  assert_eq!(rect_x(&tree, 2), 100.0, "the advance snaps to from");
  tree.set_transition_now(50.0);
  assert!(tree.advance_transitions());
  assert!((rect_x(&tree, 2) - 70.0).abs() < 0.01, "halfway to the late-written 40, got {}", rect_x(&tree, 2));
  tree.set_transition_now(100.0);
  assert!(!tree.advance_transitions());
  assert_eq!(rect_x(&tree, 2), 40.0);
}

// A node gone from the tree again before the advance (destroyed, or
// detached with its enter still owed) is skipped; a later attach enters.
#[test]
fn enter_queue_skips_destroyed_and_detached_nodes() {
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().no_layout());
  tree.create_node(3, Rectangle::default().no_layout());
  for id in [2, 3] {
    tree.edit(id, |el| {
      el.transitions = Some(Box::new(TransitionConfig {
        props: vec![(
          AnimProp::X,
          TransitionEntry { spec: LINEAR_100, delay_ms: 0.0, from: Some(endpoint(scalar(100.0))), exit: None },
        )],
        ..Default::default()
      }));
      match &mut el.kind {
        ElementKind::Rectangle(r) => r.set_x(Some(40.0)),
        _ => unreachable!(),
      }
    });
  }
  tree.insert_node(1, 2, None).expect("insert");
  tree.insert_node(1, 3, None).expect("insert");
  tree.destroy_node(2).expect("destroy");
  tree.detach_node(1, 3).expect("detach");
  assert!(!tree.advance_transitions(), "nothing entered");
  assert_eq!(rect_x(&tree, 3), 40.0, "a detached node is left alone");
  tree.insert_node(1, 3, None).expect("re-insert");
  assert!(tree.advance_transitions(), "the enter is owed until the node is attached at an advance");
  assert_eq!(rect_x(&tree, 3), 100.0);
}

#[test]
fn enter_from_with_delay_holds_at_from() {
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().no_layout());
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig {
      props: vec![(
        AnimProp::X,
        TransitionEntry { spec: LINEAR_100, delay_ms: 50.0, from: Some(held(scalar(100.0), 50.0)), exit: None },
      )],
      ..Default::default()
    }));
    match &mut el.kind {
      ElementKind::Rectangle(r) => r.set_x(Some(40.0)),
      _ => unreachable!(),
    }
  });
  tree.insert_node(1, 2, None).expect("insert");
  tree.set_transition_now(30.0);
  assert!(tree.advance_transitions(), "active during the hold");
  assert_eq!(rect_x(&tree, 2), 100.0, "sits at from until the hold expires");
  tree.set_transition_now(80.0);
  tree.advance_transitions();
  tree.set_transition_now(130.0);
  tree.advance_transitions();
  assert!((rect_x(&tree, 2) - 70.0).abs() < 0.01, "halfway 50ms after activation, got {}", rect_x(&tree, 2));
}

// Exit animations: a removed node with `exit` values stays painted, animates
// them, and is freed when they settle. See tree.rs detach_node/begin_exit.

fn tree_with_exit_rect(entry: TransitionEntry) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().no_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig { props: vec![(AnimProp::X, entry)], ..Default::default() }));
    Damage::None
  });
  paint(&tree, 2);
  tree
}

const EXIT_200: TransitionEntry = TransitionEntry {
  spec: LINEAR_100,
  delay_ms: 0.0,
  from: None,
  exit: Some(Endpoint { value: transitions::AnimValue::Scalar(200.0), spec: LINEAR_100, delay_ms: 0.0 }),
};

#[test]
fn exit_animates_removal_then_frees() {
  let mut tree = tree_with_exit_rect(EXIT_200);
  // The renderer's removal: detach, then the sweep destroys.
  tree.detach_node(1, 2).expect("detach");
  assert!(tree.node(1).children.contains(&2), "exiting node stays painted");
  tree.destroy_node(2).expect("destroy");
  assert!(tree.try_node(2).is_some(), "destroy defers while the exit runs");

  tree.set_transition_now(50.0);
  assert!(tree.advance_transitions());
  assert!((rect_x(&tree, 2) - 100.0).abs() < 0.01, "halfway to the exit value, got {}", rect_x(&tree, 2));

  tree.set_transition_now(100.0);
  tree.advance_transitions();
  assert!(tree.try_node(2).is_none(), "freed at the exit settle");
  assert!(tree.node(1).children.is_empty(), "unlinked from the parent");
  assert!(tree.take_settled_transitions().is_empty(), "exits never fire onTransitionEnd");
}

#[test]
fn exit_reinsert_is_a_move() {
  let mut tree = tree_with_exit_rect(EXIT_200);
  tree.detach_node(1, 2).expect("detach");
  // Solid re-inserts the same node: a move, not a removal.
  tree.insert_node(1, 2, None).expect("insert");
  tree.set_transition_now(100.0);
  assert!(!tree.advance_transitions(), "abandoned exit leaves no track");
  assert_eq!(rect_x(&tree, 2), 0.0, "value untouched");
  assert!(tree.try_node(2).is_some());
  // The node behaves normally afterwards: a later removal exits again.
  tree.detach_node(1, 2).expect("detach");
  tree.destroy_node(2).expect("destroy");
  tree.set_transition_now(250.0);
  tree.advance_transitions();
  assert!(tree.try_node(2).is_none(), "second removal exits and frees");
}

#[test]
fn exit_already_at_target_detaches_instantly() {
  let mut tree = tree_with_exit_rect(EXIT_200);
  tree.edit(2, |el| match &mut el.kind {
    ElementKind::Rectangle(r) => r.set_x(Some(200.0)),
    _ => unreachable!(),
  });
  tree.detach_node(1, 2).expect("detach");
  assert!(tree.node(1).children.is_empty(), "nothing to animate, instant detach");
  tree.destroy_node(2).expect("destroy");
  assert!(tree.try_node(2).is_none(), "and an instant free");
}

#[test]
fn destroy_without_detach_skips_the_exit() {
  // Forced teardown (no renderer detach first) stays instant.
  let mut tree = tree_with_exit_rect(EXIT_200);
  tree.destroy_node(2).expect("destroy");
  assert!(tree.try_node(2).is_none());
  tree.set_transition_now(100.0);
  assert!(!tree.advance_transitions());
}

#[test]
fn exit_with_delay_holds_then_leaves() {
  let mut tree = tree_with_exit_rect(TransitionEntry {
    spec: LINEAR_100,
    delay_ms: 50.0,
    from: None,
    exit: Some(held(scalar(200.0), 50.0)),
  });
  tree.detach_node(1, 2).expect("detach");
  tree.destroy_node(2).expect("destroy");
  tree.set_transition_now(30.0);
  assert!(tree.advance_transitions(), "active during the hold");
  assert_eq!(rect_x(&tree, 2), 0.0, "sits in place until the hold expires");
  tree.set_transition_now(50.0);
  tree.advance_transitions();
  tree.set_transition_now(100.0);
  tree.advance_transitions();
  assert!((rect_x(&tree, 2) - 100.0).abs() < 0.01, "halfway 50ms after activation, got {}", rect_x(&tree, 2));
  tree.set_transition_now(150.0);
  tree.advance_transitions();
  assert!(tree.try_node(2).is_none(), "freed after the delayed exit settles");
}

const LINEAR_200: TransitionSpec = TransitionSpec::Tween { duration_ms: 200.0, curve: Curve::Linear };

#[test]
fn exit_plays_its_own_motion() {
  // The exit endpoint owns its motion: a 200ms exit held 50ms under a
  // 100ms undelayed entry never consults the entry.
  let mut tree = tree_with_exit_rect(TransitionEntry {
    spec: LINEAR_100,
    delay_ms: 0.0,
    from: None,
    exit: Some(Endpoint { value: scalar(200.0), spec: LINEAR_200, delay_ms: 50.0 }),
  });
  tree.detach_node(1, 2).expect("detach");
  tree.destroy_node(2).expect("destroy");
  tree.set_transition_now(30.0);
  tree.advance_transitions();
  assert_eq!(rect_x(&tree, 2), 0.0, "held by the exit's own delay");
  tree.set_transition_now(50.0);
  tree.advance_transitions();
  tree.set_transition_now(150.0);
  tree.advance_transitions();
  assert!((rect_x(&tree, 2) - 100.0).abs() < 0.01, "halfway through the 200ms exit, got {}", rect_x(&tree, 2));
  assert!(tree.try_node(2).is_some(), "the entry's 100ms is not the exit's clock");
  tree.set_transition_now(250.0);
  tree.advance_transitions();
  assert!(tree.try_node(2).is_none(), "freed when the exit's own motion settles");
}

#[test]
fn enter_plays_its_own_motion() {
  // The from endpoint, likewise: a 200ms enter under a 100ms entry.
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().no_layout());
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig {
      props: vec![(
        AnimProp::X,
        TransitionEntry {
          spec: LINEAR_100,
          delay_ms: 0.0,
          from: Some(Endpoint { value: scalar(100.0), spec: LINEAR_200, delay_ms: 0.0 }),
          exit: None,
        },
      )],
      ..Default::default()
    }));
    match &mut el.kind {
      ElementKind::Rectangle(r) => r.set_x(Some(0.0)),
      _ => unreachable!(),
    }
  });
  tree.insert_node(1, 2, None).expect("insert");
  tree.advance_transitions();
  tree.set_transition_now(100.0);
  assert!(tree.advance_transitions(), "still moving where the entry's spec would have settled");
  assert!((rect_x(&tree, 2) - 50.0).abs() < 0.01, "halfway through the 200ms enter, got {}", rect_x(&tree, 2));
  tree.set_transition_now(200.0);
  assert!(!tree.advance_transitions());
  assert_eq!(rect_x(&tree, 2), 0.0);
}

// Group stagger: a `stagger` declaration on an ancestor spreads descendant
// enters and exits across time, index * stagger_ms each, counted per frame.

fn entry_from_100() -> TransitionEntry {
  TransitionEntry { spec: LINEAR_100, delay_ms: 0.0, from: Some(endpoint(scalar(100.0))), exit: None }
}

// A root view marked as a stagger group (50ms), with `n` detached rects
// mounted at x=40 whose transition enters from 100.
fn tree_with_stagger_group(n: u64) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.edit(1, |el| {
    el.transitions = Some(Box::new(TransitionConfig { stagger_ms: Some(50.0), ..Default::default() }));
    Damage::None
  });
  for id in 10..10 + n {
    tree.create_node(id, Rectangle::default().no_layout());
    tree.edit(id, |el| {
      el.transitions =
        Some(Box::new(TransitionConfig { props: vec![(AnimProp::X, entry_from_100())], ..Default::default() }));
      match &mut el.kind {
        ElementKind::Rectangle(r) => r.set_x(Some(40.0)),
        _ => unreachable!(),
      }
    });
    tree.insert_node(1, id, None).expect("insert");
  }
  // The mount frame's advance starts the enters (one stagger count).
  tree.advance_transitions();
  tree
}

#[test]
fn stagger_spreads_group_enters() {
  let mut tree = tree_with_stagger_group(3);
  // All three sit at `from` after the mount frame.
  for id in 10..13 {
    assert_eq!(rect_x(&tree, id), 100.0, "node {id} snapped to from");
  }
  // 25ms in: only the first (index 0, no extra delay) moves.
  tree.set_transition_now(25.0);
  tree.advance_transitions();
  assert!(rect_x(&tree, 10) < 100.0, "first item moves immediately");
  assert_eq!(rect_x(&tree, 11), 100.0, "second item held (50ms)");
  assert_eq!(rect_x(&tree, 12), 100.0, "third item held (100ms)");
  // 60ms activates the second; by 90ms it moves while the third holds.
  tree.set_transition_now(60.0);
  tree.advance_transitions();
  tree.set_transition_now(90.0);
  tree.advance_transitions();
  assert!(rect_x(&tree, 11) < 100.0, "second item cascades in");
  assert_eq!(rect_x(&tree, 12), 100.0, "third item still held");
  // 110ms activates the third; everyone settles on the mounted value.
  tree.set_transition_now(110.0);
  tree.advance_transitions();
  tree.set_transition_now(140.0);
  tree.advance_transitions();
  assert!(rect_x(&tree, 12) < 100.0, "third item cascades in last");
  tree.set_transition_now(300.0);
  assert!(!tree.advance_transitions());
  for id in 10..13 {
    assert_eq!(rect_x(&tree, id), 40.0, "node {id} settled");
  }
}

#[test]
fn a_node_attached_after_the_advance_enters_in_the_same_cascade() {
  // The paint pass drains the enters too (composite.rs paint_phase), so a
  // node a handler attached between the two is in the frame's cascade.
  let mut tree = tree_with_stagger_group(1);
  tree.create_node(20, Rectangle::default().no_layout());
  tree.edit(20, |el| {
    el.transitions =
      Some(Box::new(TransitionConfig { props: vec![(AnimProp::X, entry_from_100())], ..Default::default() }));
    Damage::None
  });
  tree.insert_node(1, 20, None).expect("insert");
  tree.start_enters();
  assert_eq!(rect_x(&tree, 20), 100.0, "at from ahead of the paint");
  tree.set_transition_now(25.0);
  tree.advance_transitions();
  assert!(rect_x(&tree, 10) < 100.0, "the first item moves");
  assert_eq!(rect_x(&tree, 20), 100.0, "the second holds the next slot (50ms)");
  tree.set_transition_now(75.0);
  tree.advance_transitions();
  assert!(rect_x(&tree, 20) < 100.0, "and moves after it");
}

#[test]
fn stagger_counts_per_frame() {
  let mut tree = tree_with_stagger_group(1);
  // A second child mounted on a LATER frame starts its own count at zero:
  // no accumulated delay from the earlier mount.
  tree.set_transition_now(16.0);
  tree.create_node(20, Rectangle::default().no_layout());
  tree.edit(20, |el| {
    el.transitions =
      Some(Box::new(TransitionConfig { props: vec![(AnimProp::X, entry_from_100())], ..Default::default() }));
    match &mut el.kind {
      ElementKind::Rectangle(r) => r.set_x(Some(40.0)),
      _ => unreachable!(),
    }
  });
  tree.insert_node(1, 20, None).expect("insert");
  tree.set_transition_now(30.0);
  tree.advance_transitions();
  assert_eq!(rect_x(&tree, 20), 100.0, "the mount frame's advance snaps to from");
  tree.set_transition_now(46.0);
  tree.advance_transitions();
  assert!(rect_x(&tree, 20) < 100.0, "index restarted at 0: moves without a held delay");
}

#[test]
fn stagger_spreads_group_exits() {
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.edit(1, |el| {
    el.transitions = Some(Box::new(TransitionConfig { stagger_ms: Some(50.0), ..Default::default() }));
    Damage::None
  });
  for id in 10..13 {
    tree.create_node(id, Rectangle::default().no_layout());
    tree.edit(id, |el| {
      el.transitions = Some(Box::new(TransitionConfig { props: vec![(AnimProp::X, EXIT_200)], ..Default::default() }));
      Damage::None
    });
    tree.insert_node(1, id, None).expect("insert");
    paint(&tree, id);
  }
  // Remove all three in one tick (a list teardown).
  tree.set_transition_now(1000.0);
  for id in 10..13 {
    tree.detach_node(1, id).expect("detach");
    tree.destroy_node(id).expect("destroy");
  }
  // First item exits immediately; the others hold their slots.
  tree.set_transition_now(1025.0);
  tree.advance_transitions();
  assert!(rect_x(&tree, 10) > 0.0, "first item exits immediately");
  assert_eq!(rect_x(&tree, 11), 0.0, "second item holds (50ms)");
  assert_eq!(rect_x(&tree, 12), 0.0, "third item holds (100ms)");
  // 1060 activates the second, 1105 the third; the first frees at 1100+.
  tree.set_transition_now(1060.0);
  tree.advance_transitions();
  tree.set_transition_now(1085.0);
  tree.advance_transitions();
  assert!(rect_x(&tree, 11) > 0.0, "second item cascades out");
  assert_eq!(rect_x(&tree, 12), 0.0, "third item still holds");
  tree.set_transition_now(1105.0);
  tree.advance_transitions();
  assert!(tree.try_node(10).is_none(), "first item left first");
  tree.set_transition_now(1130.0);
  tree.advance_transitions();
  assert!(tree.try_node(12).is_some(), "third item still exiting");
  assert!(rect_x(&tree, 12) > 0.0 && rect_x(&tree, 12) < 200.0, "third item mid-flight, got {}", rect_x(&tree, 12));
  tree.set_transition_now(1300.0);
  tree.advance_transitions();
  for id in 10..13 {
    assert!(tree.try_node(id).is_none(), "node {id} freed after its slot in the cascade");
  }
  assert!(tree.node(1).children.is_empty());
}

// Subtree exits: a removal starts every `exit` declared under the removed
// node, and the removed node (the exit root) frees when the last of them
// settles. See tree/transitions.rs begin_exit / exit_root_of.

// A panel (1 > 2) with no exit of its own holding two cards (3, 4) that
// declare one; the root view 1 owns the stagger when `stagger_ms` is set.
fn tree_with_exit_panel(stagger_ms: Option<f32>) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, View::default().with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  if stagger_ms.is_some() {
    tree.edit(2, |el| {
      el.transitions = Some(Box::new(TransitionConfig { stagger_ms, ..Default::default() }));
      Damage::None
    });
  }
  for id in [3, 4] {
    tree.create_node(id, Rectangle::default().no_layout());
    tree.insert_node(2, id, None).expect("insert");
    tree.edit(id, |el| {
      el.transitions = Some(Box::new(TransitionConfig { props: vec![(AnimProp::X, EXIT_200)], ..Default::default() }));
      Damage::None
    });
    paint(&tree, id);
  }
  tree.advance_transitions();
  tree
}

#[test]
fn subtree_exits_play_and_gate_the_root() {
  let mut tree = tree_with_exit_panel(None);
  tree.set_transition_now(1000.0);
  tree.detach_node(1, 2).expect("detach");
  tree.destroy_node(2).expect("destroy");
  assert!(tree.node(1).children.contains(&2), "an undeclared panel stays for its cards' exits");
  assert!(tree.node(2).lifecycle.exiting, "the removed node is the exit root");
  assert!(!tree.node(3).lifecycle.exiting, "a card carries no mark of its own");

  tree.set_transition_now(1050.0);
  assert!(tree.advance_transitions());
  for id in [3, 4] {
    assert!((rect_x(&tree, id) - 100.0).abs() < 0.01, "card {id} halfway out, got {}", rect_x(&tree, id));
  }
  tree.set_transition_now(1100.0);
  tree.advance_transitions();
  assert!(tree.try_node(2).is_none(), "the panel frees at the last settle");
  assert!(tree.try_node(3).is_none() && tree.try_node(4).is_none(), "cards go with it");
  assert!(tree.node(1).children.is_empty());
  assert!(tree.take_settled_transitions().is_empty(), "card exits never fire onTransitionEnd");
}

#[test]
fn subtree_exits_cascade_under_a_stagger_group() {
  let mut tree = tree_with_exit_panel(Some(50.0));
  tree.set_transition_now(1000.0);
  tree.detach_node(1, 2).expect("detach");
  tree.destroy_node(2).expect("destroy");
  tree.set_transition_now(1025.0);
  tree.advance_transitions();
  assert!(rect_x(&tree, 3) > 0.0, "first card leaves at once");
  assert_eq!(rect_x(&tree, 4), 0.0, "second card holds its stagger slot");
  // 1050 activates the second card. The first settles at 1100 and holds its
  // exit value, painted, until the second settles at 1150 and frees the panel.
  tree.set_transition_now(1050.0);
  tree.advance_transitions();
  tree.set_transition_now(1120.0);
  tree.advance_transitions();
  assert_eq!(rect_x(&tree, 3), 200.0, "settled card stays at its exit value");
  assert!(tree.try_node(2).is_some(), "panel waits for the slower card");
  assert!((rect_x(&tree, 4) - 140.0).abs() < 0.01, "second card mid-flight, got {}", rect_x(&tree, 4));
  tree.set_transition_now(1200.0);
  tree.advance_transitions();
  assert!(tree.try_node(2).is_none(), "panel frees after the cascade");
}

#[test]
fn subtree_exit_reinsert_abandons_every_member() {
  let mut tree = tree_with_exit_panel(None);
  tree.set_transition_now(1000.0);
  tree.detach_node(1, 2).expect("detach");
  tree.insert_node(1, 2, None).expect("re-insert");
  assert!(!tree.node(2).lifecycle.exiting);
  tree.set_transition_now(1100.0);
  assert!(!tree.advance_transitions(), "no card track survives the move");
  assert_eq!(rect_x(&tree, 3), 0.0);
  assert_eq!(rect_x(&tree, 4), 0.0);
  assert!(tree.try_node(3).is_some() && tree.try_node(4).is_some());
}

#[test]
fn removal_inside_a_running_cascade_joins_it() {
  // The panel closes, then a card's own branch closes in the same tick: the
  // card neither restarts its exit nor frees early - the panel's free takes
  // it.
  let mut tree = tree_with_exit_panel(None);
  tree.set_transition_now(1000.0);
  tree.detach_node(1, 2).expect("detach");
  tree.set_transition_now(1050.0);
  tree.advance_transitions();
  tree.detach_node(2, 3).expect("detach");
  tree.destroy_node(3).expect("destroy");
  assert!(tree.node(2).children.contains(&3), "the card stays in the cascade");
  assert!(!tree.node(3).lifecycle.exiting, "no second root");
  tree.destroy_node(2).expect("destroy");
  tree.set_transition_now(1075.0);
  tree.advance_transitions();
  assert!((rect_x(&tree, 3) - 150.0).abs() < 0.01, "the card's track ran on unbroken, got {}", rect_x(&tree, 3));
  tree.set_transition_now(1100.0);
  tree.advance_transitions();
  assert!(tree.try_node(3).is_none() && tree.try_node(2).is_none());
}

#[test]
fn nested_exit_root_keeps_its_cascade_and_the_outer_waits() {
  // A card's branch closes first (its own root), then the panel: the walk
  // leaves the card's cascade alone, and the panel's gate includes it.
  let mut tree = tree_with_exit_panel(None);
  tree.edit(4, |el| {
    el.transitions = Some(Box::new(TransitionConfig {
      props: vec![(
        AnimProp::X,
        TransitionEntry {
          spec: TransitionSpec::Tween { duration_ms: 300.0, curve: Curve::Linear },
          delay_ms: 0.0,
          from: None,
          exit: Some(Endpoint {
            value: scalar(200.0),
            spec: TransitionSpec::Tween { duration_ms: 300.0, curve: Curve::Linear },
            delay_ms: 0.0,
          }),
        },
      )],
      ..Default::default()
    }));
    Damage::None
  });
  tree.set_transition_now(1000.0);
  tree.detach_node(2, 4).expect("detach");
  tree.destroy_node(4).expect("destroy");
  tree.detach_node(1, 2).expect("detach");
  tree.destroy_node(2).expect("destroy");
  assert!(tree.node(4).lifecycle.exiting, "the card stays its own root");
  tree.set_transition_now(1150.0);
  tree.advance_transitions();
  assert!(tree.try_node(3).is_some(), "the panel's card settled but the panel waits");
  assert!(tree.try_node(2).is_some(), "the panel waits for the slower nested cascade");
  assert!((rect_x(&tree, 4) - 100.0).abs() < 0.01, "nested card halfway, got {}", rect_x(&tree, 4));
  tree.set_transition_now(1300.0);
  tree.advance_transitions();
  assert!(tree.try_node(4).is_none() && tree.try_node(2).is_none(), "everything freed after the nested settle");
}

// A rect that declares both an enter from 100 and an exit to 200.
const ENTER_AND_EXIT: TransitionEntry = TransitionEntry {
  spec: LINEAR_100,
  delay_ms: 0.0,
  from: Some(Endpoint { value: transitions::AnimValue::Scalar(100.0), spec: LINEAR_100, delay_ms: 0.0 }),
  exit: Some(Endpoint { value: transitions::AnimValue::Scalar(200.0), spec: LINEAR_100, delay_ms: 0.0 }),
};

#[test]
fn enter_owed_to_a_leaving_node_is_spent() {
  // Attached to a panel on its way out: the node leaves with it and does not
  // enter first.
  let mut tree = tree_with_exit_panel(None);
  tree.detach_node(1, 2).expect("detach");
  tree.create_node(5, Rectangle::default().no_layout());
  tree.edit(5, |el| {
    el.transitions =
      Some(Box::new(TransitionConfig { props: vec![(AnimProp::X, ENTER_AND_EXIT)], ..Default::default() }));
    Damage::None
  });
  tree.insert_node(2, 5, None).expect("insert");
  tree.advance_transitions();
  assert_eq!(rect_x(&tree, 5), 0.0, "no snap to from");
  assert!(tree.node(5).lifecycle.entered, "and none later");
}

#[test]
fn a_node_removed_ahead_of_its_first_paint_neither_enters_nor_exits() {
  let mut tree = tree_with_exit_rect(ENTER_AND_EXIT);
  tree.node(2).lifecycle.painted.set(false);
  tree.detach_node(1, 2).expect("detach");
  assert!(tree.node(1).children.is_empty(), "never shown, so nothing to animate away");
  tree.start_enters();
  assert_eq!(rect_x(&tree, 2), 0.0, "and nothing entered");
  tree.destroy_node(2).expect("destroy");
  assert!(tree.try_node(2).is_none());
  assert!(!tree.advance_transitions(), "no motion is left");

  // Under a panel that was shown, it goes with the panel and holds nothing up.
  let mut tree = tree_with_exit_panel(None);
  for id in [3, 4] {
    tree.node(id).lifecycle.painted.set(false);
  }
  tree.detach_node(1, 2).expect("detach");
  assert!(tree.node(1).children.is_empty(), "no card was shown, so the panel waits for none");
}

// A node the renderer removes but keeps (its app-side owner holds it for a
// later insert) leaves with an exit only as far as the picture goes: no
// free of the subtree it was removed from takes it along.

#[test]
fn kept_member_removed_in_a_cascade_survives_the_root_free() {
  // The panel closes; then its free finds a card the renderer keeps: the
  // renderer detaches the card first (still under the running cascade, so
  // it rides along), then destroys the panel. The settle frees the panel
  // and unlinks the card, alive.
  let mut tree = tree_with_exit_panel(None);
  tree.set_transition_now(1000.0);
  tree.detach_node(1, 2).expect("detach");
  tree.detach_node(2, 3).expect("detach");
  tree.destroy_node(2).expect("destroy");
  assert!(tree.node(2).children.contains(&3), "the kept card rides the cascade");
  tree.set_transition_now(1100.0);
  tree.advance_transitions();
  assert!(tree.try_node(2).is_none() && tree.try_node(4).is_none(), "the panel frees with its other card");
  assert!(tree.try_node(3).is_some(), "the kept card survives");
  assert_eq!(tree.node(3).parent, None, "unlinked");
  tree.insert_node(1, 3, None).expect("a later insert");
  assert_eq!(tree.node(1).children, vec![3]);
}

#[test]
fn kept_exit_root_survives_a_parent_freed_without_an_exit() {
  // A card with its own exit is detached from a panel that has none and is
  // freed outright: the card starts an exit of its own, then the panel's
  // free lets it go instead of freeing it.
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, Rectangle::default().no_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig { props: vec![(AnimProp::X, EXIT_200)], ..Default::default() }));
    Damage::None
  });
  paint(&tree, 2);
  tree.detach_node(1, 2).expect("detach");
  assert!(tree.node(2).lifecycle.exiting);
  tree.destroy_node(1).expect("destroy");
  assert!(tree.try_node(1).is_none());
  assert!(tree.try_node(2).is_some(), "the kept card is not freed with its parent");
  assert!(!tree.node(2).lifecycle.exiting, "its exit is dropped unseen");
  assert_eq!(tree.node(2).parent, None);
  // Its own destroy, when it comes, frees it at once.
  tree.destroy_node(2).expect("destroy");
  assert!(tree.try_node(2).is_none());
}

#[test]
fn kept_member_is_unlinked_when_the_root_returns() {
  // The panel's exit turns out to be a move: a card the renderer removed
  // meanwhile and keeps does not come back with it.
  let mut tree = tree_with_exit_panel(None);
  tree.set_transition_now(1000.0);
  tree.detach_node(1, 2).expect("detach");
  tree.detach_node(2, 3).expect("detach");
  tree.insert_node(1, 2, None).expect("re-insert");
  assert_eq!(tree.node(2).children, vec![4], "the removed card stays out");
  assert_eq!(tree.node(3).parent, None);
  assert!(tree.try_node(3).is_some());
}

#[test]
fn kept_member_does_not_return_with_a_settled_root() {
  // The panel's exit settles while the renderer keeps it (no destroy), then
  // it is inserted again: the card removed during the cascade stays out.
  let mut tree = tree_with_exit_panel(None);
  tree.set_transition_now(1000.0);
  tree.detach_node(1, 2).expect("detach");
  tree.detach_node(2, 3).expect("detach");
  tree.set_transition_now(1100.0);
  tree.advance_transitions();
  assert!(tree.node(1).children.is_empty(), "the settled panel is unlinked");
  assert_eq!(tree.node(2).children, vec![4]);
  assert_eq!(tree.node(3).parent, None);
  tree.insert_node(1, 2, None).expect("a later insert");
  assert_eq!(tree.node(2).children, vec![4]);
}

// A rect under `parent` declaring the exit `entry` on x.
fn exit_rect(tree: &mut RenderTree, parent: u64, id: u64, entry: TransitionEntry) {
  tree.create_node(id, Rectangle::default().no_layout());
  tree.insert_node(parent, id, None).expect("insert");
  tree.edit(id, |el| {
    el.transitions = Some(Box::new(TransitionConfig { props: vec![(AnimProp::X, entry)], ..Default::default() }));
    Damage::None
  });
  paint(tree, id);
}

// EXIT_200 at three times the length: an outer exit still running when an
// inner one settles.
const EXIT_200_SLOW: TransitionEntry = TransitionEntry {
  spec: TransitionSpec::Tween { duration_ms: 300.0, curve: Curve::Linear },
  delay_ms: 0.0,
  from: None,
  exit: Some(Endpoint {
    value: transitions::AnimValue::Scalar(200.0),
    spec: TransitionSpec::Tween { duration_ms: 300.0, curve: Curve::Linear },
    delay_ms: 0.0,
  }),
};

#[test]
fn destroyed_member_is_freed_when_its_card_returns_inside_a_running_cascade() {
  // The panel exits; a card is removed during it, then the card's own child
  // is removed and destroyed; then the card is inserted again (a move). The
  // child's destroy came, so the card comes back without it, freed - not
  // doomed again under the panel's cascade it still sat in.
  let mut tree = tree_with_exit_panel(None);
  tree.create_node(5, Rectangle::default().no_layout());
  tree.insert_node(3, 5, None).expect("insert");
  tree.set_transition_now(1000.0);
  tree.detach_node(1, 2).expect("detach");
  tree.detach_node(2, 3).expect("detach");
  tree.detach_node(3, 5).expect("detach");
  tree.destroy_node(5).expect("destroy");
  assert!(tree.try_node(5).is_some(), "the destroy defers while the cascade runs");
  tree.insert_node(1, 3, None).expect("re-insert");
  assert!(tree.node(3).children.is_empty(), "the destroyed child does not come back");
  assert!(tree.try_node(5).is_none(), "and is freed");
}

#[test]
fn destroyed_member_is_freed_when_a_nested_cascade_settles_inside_a_running_one() {
  // A card (3, its own short exit) leaves the panel (2); its child (4) is
  // removed and destroyed during that exit; then the panel leaves too, on a
  // longer exit (6). The card's settle frees the child even though the
  // panel's cascade still runs around it.
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, View::default().with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  exit_rect(&mut tree, 2, 3, EXIT_200);
  tree.create_node(4, Rectangle::default().no_layout());
  tree.insert_node(3, 4, None).expect("insert");
  exit_rect(&mut tree, 2, 6, EXIT_200_SLOW);
  tree.advance_transitions();
  tree.set_transition_now(1000.0);
  tree.detach_node(2, 3).expect("detach");
  tree.detach_node(3, 4).expect("detach");
  tree.destroy_node(4).expect("destroy");
  tree.detach_node(1, 2).expect("detach");
  tree.set_transition_now(1150.0);
  tree.advance_transitions();
  assert!(tree.node(2).lifecycle.exiting, "the panel's exit still runs");
  assert!(tree.try_node(4).is_none(), "the destroyed child is freed at its cascade's settle");
  assert!(tree.node(3).children.is_empty());
  tree.insert_node(1, 3, None).expect("a later insert");
  assert!(tree.node(3).children.is_empty(), "nothing comes back with the card");
}

#[test]
fn nested_exit_root_finishes_after_its_parent_is_let_go() {
  // A child (3) leaves its rect (2) on an exit of its own and is destroyed;
  // then the rect leaves the root (1), which is freed outright: the free
  // lets the kept rect go, and the child's cascade still runs to its settle
  // and frees it, instead of being stranded mid-exit.
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  exit_rect(&mut tree, 1, 2, EXIT_200_SLOW);
  exit_rect(&mut tree, 2, 3, EXIT_200);
  tree.advance_transitions();
  tree.set_transition_now(1000.0);
  tree.detach_node(2, 3).expect("detach");
  tree.destroy_node(3).expect("destroy");
  tree.detach_node(1, 2).expect("detach");
  tree.destroy_node(1).expect("destroy");
  assert!(tree.try_node(1).is_none());
  assert!(!tree.node(2).lifecycle.exiting, "the kept rect is let go, its exit dropped");
  assert_eq!(tree.node(2).parent, None);
  tree.set_transition_now(1100.0);
  tree.advance_transitions();
  tree.set_transition_now(4000.0);
  tree.advance_transitions();
  assert!(tree.try_node(3).is_none(), "the nested exit settled and freed its root");
  assert!(tree.node(2).children.is_empty());
}

// Layout pop-out: an exit root leaves its parent's layout flow at exit
// start and stays a painted child; a re-insert (a move) puts it back.
#[test]
fn exit_root_leaves_the_layout_flow_until_reinserted() {
  let in_flow =
    |tree: &RenderTree, id: u64| tree.node(1).layout_data().layout_children.iter().any(|&n| u64::from(n) == id);
  let mut tree = tree_with_exit_panel(None);
  assert!(in_flow(&tree, 2));
  tree.set_transition_now(1000.0);
  tree.detach_node(1, 2).expect("detach");
  assert!(tree.node(1).children.contains(&2), "still painted");
  assert!(!in_flow(&tree, 2), "out of the layout flow at exit start");
  tree.insert_node(1, 2, None).expect("re-insert");
  assert!(in_flow(&tree, 2), "a move puts it back");
}

#[test]
fn insert_before_an_exiting_anchor_takes_the_next_flow_slot() {
  let mut tree = tree_with_exit_panel(None);
  tree.create_node(5, View::default().with_layout());
  tree.insert_node(1, 5, None).expect("insert");
  tree.set_transition_now(1000.0);
  tree.detach_node(1, 2).expect("detach");
  tree.create_node(6, View::default().with_layout());
  tree.insert_node(1, 6, Some(2)).expect("insert before the exiting node");
  assert_eq!(tree.node(1).children, vec![6, 2, 5]);
  let flow: Vec<u64> = tree.node(1).layout_data().layout_children.iter().map(|&n| u64::from(n)).collect();
  assert_eq!(flow, vec![6, 5], "the layout slot is before the next sibling in the flow");
}

#[test]
fn write_before_the_first_stamp_starts_at_the_first_advanced_frame() {
  // A target written at module evaluation or mount, before any frame
  // stamped the clock (okf/done/transition-clock-startup-anchor.md): the
  // track begins at the first frame that advances it, whatever app time
  // the stamp carries (after a reload it reads the previous app's whole
  // run), instead of integrating that gap in one step.
  let mut tree = tree_with_animated_rect(LINEAR_100);
  assert!(tree.transition_write(2, AnimProp::X, Some(scalar(80.0))), "write consumed as a transition");
  // The bootstrap paint advances before any stamp: nothing moves.
  tree.advance_transitions();
  assert_eq!(rect_x(&tree, 2), 0.0);

  tree.set_transition_now(60_000.0);
  assert!(tree.advance_transitions(), "track runs");
  assert_eq!(rect_x(&tree, 2), 0.0, "at its start, not fast-forwarded");
  tree.set_transition_now(60_050.0);
  tree.advance_transitions();
  assert!((rect_x(&tree, 2) - 40.0).abs() < 0.01, "halfway 50 ms in, got {}", rect_x(&tree, 2));
}

// The shadow lane (okf/done/shadow-transition.md): one value, offset, blur,
// spread and color together, with an unset shadow reading as NONE.
fn rect_shadow(tree: &RenderTree, id: u64) -> Option<ShadowState> {
  match &tree.node(id).kind {
    ElementKind::Rectangle(r) => r.shadow,
    _ => panic!("expected a rect"),
  }
}

fn shadow(s: ShadowState) -> transitions::AnimValue {
  transitions::AnimValue::Shadow(s)
}

const SHADOW: ShadowState = ShadowState {
  dx: 8.0,
  dy: 8.0,
  blur: 16.0,
  spread: 2.0,
  color: crate::renderer::Color::new_srgba(0.0, 0.0, 0.0, 0.5),
};

#[test]
fn shadow_animates_as_one_value_from_none() {
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.set_transition_now(1000.0);
  assert!(tree.transition_write(2, AnimProp::Shadow, Some(shadow(SHADOW))), "shadow write consumed");
  assert!(tree.advance_transitions(), "track runs");

  tree.set_transition_now(1050.0);
  assert!(tree.advance_transitions());
  let mid = rect_shadow(&tree, 2).expect("a shadow while animating");
  assert!((mid.dx - 4.0).abs() < 0.01 && (mid.dy - 4.0).abs() < 0.01, "offset halfway: {mid:?}");
  assert!((mid.blur - 8.0).abs() < 0.01 && (mid.spread - 1.0).abs() < 0.01, "blur and spread halfway: {mid:?}");
  assert!((mid.color.alpha - 0.25).abs() < 0.01, "alpha halfway: {mid:?}");

  tree.set_transition_now(1100.0);
  assert!(!tree.advance_transitions(), "settled");
  let end = rect_shadow(&tree, 2).expect("the settled shadow");
  assert!((end.dx - 8.0).abs() < 0.01 && (end.blur - 16.0).abs() < 0.01 && (end.spread - 2.0).abs() < 0.01, "{end:?}");
  assert!((end.color.alpha - 0.5).abs() < 0.01, "{end:?}");
}

#[test]
fn shadow_write_of_none_fades_out_and_clears() {
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.edit(2, |el| match &mut el.kind {
    ElementKind::Rectangle(r) => r.set_shadow(Some(SHADOW)),
    _ => unreachable!(),
  });
  tree.set_transition_now(1000.0);
  assert!(tree.transition_write(2, AnimProp::Shadow, Some(shadow(ShadowState::NONE))), "none is a target");
  assert!(tree.advance_transitions());

  tree.set_transition_now(1050.0);
  assert!(tree.advance_transitions());
  let mid = rect_shadow(&tree, 2).expect("still a shadow halfway out");
  assert!((mid.dx - 4.0).abs() < 0.01 && (mid.color.alpha - 0.25).abs() < 0.01, "{mid:?}");

  tree.set_transition_now(1100.0);
  assert!(!tree.advance_transitions(), "settled");
  assert!(rect_shadow(&tree, 2).is_none(), "a settle on none clears the shadow");
}

#[test]
fn shadow_on_a_view_is_not_animatable() {
  let mut tree = RenderTree::new();
  tree.create_node(1, View::default().with_layout());
  tree.edit(1, |el| {
    el.transitions = Some(Box::new(TransitionConfig { all: Some(LINEAR_100.into()), ..Default::default() }));
    Damage::None
  });
  paint(&tree, 1);
  tree.set_transition_now(1000.0);
  assert!(!tree.transition_write(1, AnimProp::Shadow, Some(shadow(SHADOW))), "a view casts no shadow");
}

// A view under a root view, painted once, with a transition declared for
// every property: the shape a `<view transition={{ all: ... }}>` write hits
// after the element's first frame.
fn tree_with_animated_view(view: View) -> RenderTree {
  let mut tree = RenderTree::new();
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, view.with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig { all: Some(LINEAR_100.into()), ..Default::default() }));
    Damage::None
  });
  paint(&tree, 2);
  tree
}

#[test]
fn scale_transition_keeps_a_mirror() {
  // scaleX = -1 held while `scale` tweens 1 -> 0.9: the mirror is a field of
  // its own, so no frame of the uniform track overwrites it.
  let mut mirrored = View::default();
  mirrored.set_scale_x(Some(-1.0));
  let mut tree = tree_with_animated_view(mirrored);
  tree.set_transition_now(1000.0);
  assert!(tree.transition_write(2, AnimProp::Scale, Some(scalar(0.9))));
  for t in [1000.0, 1050.0, 1100.0] {
    tree.set_transition_now(t);
    tree.advance_transitions();
    let ElementKind::View(v) = &tree.node(2).kind else { panic!("a view") };
    assert_eq!(v.scale_x, Some(-1.0), "mirror lost at {t}");
    assert_eq!(v.scale_y, None);
  }
  let ElementKind::View(v) = &tree.node(2).kind else { panic!("a view") };
  assert!((v.scale.unwrap_or(1.0) - 0.9).abs() < 1e-6, "{:?}", v.scale);
}

#[test]
fn scale_transition_factor_multiplies_the_uniform_and_axis_factors() {
  // A mirrored view zooming 1 -> 2 on `scale`: the effective longer axis
  // goes from max(|1 * -1|, |1 * 1|) = 1 to max(|2 * -1|, |2 * 1|) = 2.
  let mut mirrored = View::default();
  mirrored.set_scale(Some(1.0));
  mirrored.set_scale_x(Some(-1.0));
  let mut tree = tree_with_animated_view(mirrored);
  tree.set_transition_now(1000.0);
  assert!(tree.transition_write(2, AnimProp::Scale, Some(scalar(2.0))));
  tree.advance_transitions();
  assert!((tree.scale_transition_factor(2) - 2.0).abs() < 1e-6, "{}", tree.scale_transition_factor(2));

  // A view at scale 2 squashing scaleX 1 -> 0.5: the longer axis stays y,
  // at 2 now and at 2 at the end, so the factor is 1.
  let mut zoomed = View::default();
  zoomed.set_scale(Some(2.0));
  let mut tree = tree_with_animated_view(zoomed);
  tree.set_transition_now(1000.0);
  assert!(tree.transition_write(2, AnimProp::ScaleX, Some(scalar(0.5))));
  tree.advance_transitions();
  assert!((tree.scale_transition_factor(2) - 1.0).abs() < 1e-6, "{}", tree.scale_transition_factor(2));

  // A view held at scale 0.5 zooming to 2 on `scale`: the current uniform
  // factor is part of the product, so the factor is 2 / 0.5 = 4 (a formula
  // that ignored `scale` would report 2).
  let mut small = View::default();
  small.set_scale(Some(0.5));
  let mut tree = tree_with_animated_view(small);
  tree.set_transition_now(1000.0);
  assert!(tree.transition_write(2, AnimProp::Scale, Some(scalar(2.0))));
  tree.advance_transitions();
  assert!((tree.scale_transition_factor(2) - 4.0).abs() < 1e-6, "{}", tree.scale_transition_factor(2));
}

// Time scale (okf/done/view-time-scale.md): an element's `time_scale` is the
// rate its subtree's native motion runs at, the nearest declaring ancestor
// winning, as in the spatial arena (tests/spatial_transitions.rs). A rate
// change banks the motion up to the current stamp at the old rate, so a
// resume never applies the frozen span at once, whether frames ran through
// the freeze or not.

// A panel view (2) under a root view (1), holding a detached rect (3) with
// `all: LINEAR_100`, painted.
fn tree_with_panel_rect() -> RenderTree {
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.create_node(2, View::default().with_layout());
  tree.insert_node(1, 2, None).expect("insert");
  tree.create_node(3, Rectangle::default().no_layout());
  tree.insert_node(2, 3, None).expect("insert");
  tree.edit(3, |el| {
    el.transitions = Some(Box::new(TransitionConfig { all: Some(LINEAR_100.into()), ..Default::default() }));
    Damage::None
  });
  paint(&tree, 3);
  tree
}

fn step(tree: &mut RenderTree, now: f64) -> bool {
  tree.set_transition_now(now);
  tree.advance_transitions()
}

#[test]
fn a_frozen_subtree_holds_and_resumes_from_where_it_was() {
  let mut tree = tree_with_panel_rect();
  tree.transition_write(3, AnimProp::X, Some(scalar(100.0)));
  assert!(step(&mut tree, 50.0));
  // Frozen in the next frame's script work: the step up to its stamp ran at
  // the old rate, as the spatial arena's advance before the script does.
  tree.set_transition_now(66.0);
  assert!(tree.set_time_scale(2, Some(0.0)).expect("scale"), "the rate changed");
  assert_eq!(tree.time_rate(3), Some(0.0), "inherited from the declaring ancestor");
  assert!(!tree.advance_transitions(), "a frozen subtree asks for no frames");
  assert!((rect_x(&tree, 3) - 66.0).abs() < 0.01, "got {}", rect_x(&tree, 3));
  assert_eq!(tree.running_transition(), None, "a frozen track does not run");
  assert!(!step(&mut tree, 500.0));
  assert!((rect_x(&tree, 3) - 66.0).abs() < 0.01, "held, got {}", rect_x(&tree, 3));
  // No frame between 500 and the resume at 2000: the resume still starts
  // from 66, not from where app time is.
  tree.set_transition_now(2000.0);
  assert!(tree.set_time_scale(2, None).expect("scale"));
  assert!(tree.advance_transitions(), "live again");
  assert!((rect_x(&tree, 3) - 66.0).abs() < 0.01, "got {}", rect_x(&tree, 3));
  assert!(tree.running_transition().is_some());
  assert!(step(&mut tree, 2016.0));
  assert!((rect_x(&tree, 3) - 82.0).abs() < 0.01, "16 ms further, got {}", rect_x(&tree, 3));
  assert!(!step(&mut tree, 2034.0));
  assert_eq!(rect_x(&tree, 3), 100.0);
  assert_eq!(tree.take_settled_transitions(), vec![(3, AnimProp::X)]);
}

#[test]
fn a_declaring_child_keeps_running_inside_a_frozen_parent() {
  let mut tree = tree_with_panel_rect();
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  tree.set_time_scale(3, Some(1.0)).expect("scale");
  assert_eq!(tree.time_rate(3), Some(1.0), "its own declaration wins, never a product");
  tree.transition_write(3, AnimProp::X, Some(scalar(100.0)));
  assert!(step(&mut tree, 50.0), "the declaring child is demand");
  assert!((rect_x(&tree, 3) - 50.0).abs() < 0.01);
  // Clearing the child's declaration folds it back under the panel's.
  tree.set_time_scale(3, None).expect("scale");
  assert_eq!(tree.time_rate(3), Some(0.0));
  assert!(!step(&mut tree, 200.0));
  assert!((rect_x(&tree, 3) - 50.0).abs() < 0.01);
}

#[test]
fn a_rate_scales_every_step_and_is_refused_when_not_a_rate() {
  let mut tree = tree_with_panel_rect();
  tree.set_time_scale(2, Some(0.5)).expect("scale");
  tree.transition_write(3, AnimProp::X, Some(scalar(100.0)));
  assert!(step(&mut tree, 100.0));
  assert!((rect_x(&tree, 3) - 50.0).abs() < 0.01, "half speed: halfway after the full duration");
  assert!(!step(&mut tree, 200.0));
  assert_eq!(rect_x(&tree, 3), 100.0);
  for bad in [-1.0, f64::NAN, f64::INFINITY] {
    let err = tree.set_time_scale(2, Some(bad)).expect_err("refused");
    assert!(err.contains("timeScale must be a finite number >= 0, or null"), "{err}");
  }
  assert_eq!(tree.node(2).time_scale(), Some(0.5), "a refused write stores nothing");
  assert_eq!(tree.time_rate(3), Some(0.5));
  assert!(!tree.set_time_scale(2, Some(0.5)).expect("scale"), "an unchanged rate reports no change");
  assert!(tree.set_time_scale(99, Some(1.0)).is_err(), "an unknown node");
  assert_eq!(tree.time_rate(99), None);
}

#[test]
fn a_rate_follows_the_node_through_moves_and_detaches() {
  let mut tree = tree_with_panel_rect();
  tree.transition_write(3, AnimProp::X, Some(scalar(100.0)));
  assert!(step(&mut tree, 50.0));
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  // A reorder inside the frozen panel keeps the rate.
  tree.create_node(4, Rectangle::default().no_layout());
  tree.insert_node(2, 4, None).expect("insert");
  tree.insert_node(2, 4, Some(3)).expect("reorder");
  assert_eq!(tree.time_rate(4), Some(0.0));
  assert!(!step(&mut tree, 1000.0));
  // Moved out at 1000 (Solid's detach, then the insert): the next step is
  // one frame's, never the span the track sat frozen through.
  tree.detach_node(2, 3).expect("detach");
  assert_eq!(tree.time_rate(3), Some(1.0), "a detached node runs at its own rate or 1");
  tree.insert_node(1, 3, None).expect("insert");
  assert!(step(&mut tree, 1016.0));
  assert!((rect_x(&tree, 3) - 66.0).abs() < 0.01, "one 16 ms step, got {}", rect_x(&tree, 3));
  // Moved back under the frozen panel without a detach: holds again.
  tree.insert_node(2, 3, None).expect("move");
  assert_eq!(tree.time_rate(3), Some(0.0));
  assert!(!step(&mut tree, 1200.0));
  assert!((rect_x(&tree, 3) - 66.0).abs() < 0.01);
}

#[test]
fn a_delay_and_a_stagger_slot_wait_and_catch_up_on_resume() {
  // A delayed write: 30 ms into its 50 ms hold when the panel freezes.
  let mut tree = tree_with_panel_rect();
  tree.edit(3, |el| {
    el.transitions = Some(Box::new(TransitionConfig {
      all: Some(TransitionEntry { delay_ms: 50.0, ..LINEAR_100.into() }),
      ..Default::default()
    }));
    Damage::None
  });
  tree.transition_write(3, AnimProp::X, Some(scalar(100.0)));
  assert!(step(&mut tree, 30.0), "a hold on a moving element is demand");
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  assert!(!step(&mut tree, 1000.0), "a frozen hold is not");
  assert_eq!(rect_x(&tree, 3), 0.0);
  // Resumed at 2000 with 20 ms left: a frame at 2030 finds the tween 10 ms
  // in, the lead carried over.
  tree.set_transition_now(2000.0);
  tree.set_time_scale(2, None).expect("scale");
  assert!(step(&mut tree, 2030.0));
  assert!((rect_x(&tree, 3) - 10.0).abs() < 0.01, "got {}", rect_x(&tree, 3));

  // A stagger cascade frozen 25 ms in: the first item 25% of the way from
  // 100 to 40, the second 25 ms short of its slot.
  let mut tree = tree_with_stagger_group(2);
  assert!(step(&mut tree, 25.0));
  tree.set_time_scale(1, Some(0.0)).expect("scale");
  assert!(!step(&mut tree, 1000.0));
  assert!((rect_x(&tree, 10) - 85.0).abs() < 0.01, "got {}", rect_x(&tree, 10));
  assert_eq!(rect_x(&tree, 11), 100.0, "the slot waits");
  tree.set_transition_now(2000.0);
  tree.set_time_scale(1, None).expect("scale");
  assert!(step(&mut tree, 2035.0));
  assert!((rect_x(&tree, 10) - 64.0).abs() < 0.01, "60 ms in, got {}", rect_x(&tree, 10));
  assert!((rect_x(&tree, 11) - 94.0).abs() < 0.01, "10 ms past its slot, got {}", rect_x(&tree, 11));
}

#[test]
fn an_element_mounted_frozen_sits_at_its_from() {
  let mut tree = RenderTree::new();
  tree.set_transition_now(0.0);
  tree.create_node(1, View::default().with_layout());
  tree.set_time_scale(1, Some(0.0)).expect("scale");
  tree.create_node(2, Rectangle::default().no_layout());
  tree.edit(2, |el| {
    el.transitions =
      Some(Box::new(TransitionConfig { props: vec![(AnimProp::X, entry_from_100())], ..Default::default() }));
    match &mut el.kind {
      ElementKind::Rectangle(r) => r.set_x(Some(40.0)),
      _ => unreachable!(),
    }
  });
  tree.insert_node(1, 2, None).expect("insert");
  assert_eq!(tree.time_rate(2), Some(0.0));
  assert!(!step(&mut tree, 16.0), "the enter waits without asking for frames");
  assert_eq!(rect_x(&tree, 2), 100.0, "parked at its from");
  assert!(!step(&mut tree, 500.0));
  assert_eq!(rect_x(&tree, 2), 100.0);
  tree.set_time_scale(1, None).expect("scale");
  assert!(step(&mut tree, 550.0));
  assert!((rect_x(&tree, 2) - 70.0).abs() < 0.01, "got {}", rect_x(&tree, 2));
}

#[test]
fn an_exit_ghost_under_a_frozen_parent_waits_then_goes() {
  let mut tree = tree_with_exit_panel(None);
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  tree.set_transition_now(1000.0);
  tree.detach_node(2, 3).expect("detach");
  tree.destroy_node(3).expect("destroy");
  assert_eq!(tree.time_rate(3), Some(0.0), "a ghost leaves at its live parent's rate");
  assert!(!step(&mut tree, 1050.0), "a frozen ghost asks for no frames");
  assert!(!step(&mut tree, 3000.0));
  assert!(tree.try_node(3).is_some(), "still painted");
  assert_eq!(rect_x(&tree, 3), 0.0);
  tree.set_time_scale(2, None).expect("scale");
  assert!(step(&mut tree, 3050.0));
  assert!((rect_x(&tree, 3) - 100.0).abs() < 0.01, "got {}", rect_x(&tree, 3));
  assert!(!step(&mut tree, 3100.0));
  assert!(tree.try_node(3).is_none(), "freed after the resume");
  assert!(tree.take_settled_transitions().is_empty(), "an exit never fires onTransitionEnd");
}

#[test]
fn a_removed_frozen_declaration_leaves_at_its_parents_rate() {
  // The frozen element itself removed (a `<Show>` around it): its own
  // declaration and every one inside stop counting, so it never strands.
  let mut tree = tree_with_exit_panel(None);
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  tree.set_time_scale(4, Some(0.0)).expect("scale");
  assert_eq!(tree.time_rate(3), Some(0.0));
  tree.set_transition_now(1000.0);
  tree.detach_node(1, 2).expect("detach");
  for id in [2, 3, 4] {
    assert_eq!(tree.time_rate(id), Some(1.0), "node {id} leaves at the root's rate");
  }
  assert!(step(&mut tree, 1050.0), "the cascade is demand");
  assert!((rect_x(&tree, 4) - 100.0).abs() < 0.01, "got {}", rect_x(&tree, 4));
  // A re-insert abandons the exit: the panel's own freeze is back.
  tree.insert_node(1, 2, None).expect("insert");
  assert_eq!(tree.time_rate(2), Some(0.0));
  assert_eq!(tree.time_rate(3), Some(0.0));
  assert_eq!(tree.time_rate(4), Some(0.0));
  // Removed again and freed at the settle; the kept-for-insert path ends
  // with a detached panel whose declaration counts again.
  tree.detach_node(1, 2).expect("detach");
  assert!(!step(&mut tree, 1300.0));
  assert_eq!(tree.node(2).parent, None, "unlinked at the settle");
  assert_eq!(tree.time_rate(2), Some(0.0), "its own declaration counts again");
  assert_eq!(tree.time_rate(4), Some(0.0));
}

#[test]
fn a_frozen_element_is_at_rest_for_pixel_snapping() {
  let mut tree = tree_with_panel_rect();
  tree.transition_write(3, AnimProp::X, Some(scalar(100.0)));
  assert!(step(&mut tree, 16.0));
  assert!(tree.unrounded(3), "a running track drops the rounding");
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  assert!(!tree.unrounded(3), "a frozen track is at rest");
  tree.set_time_scale(2, None).expect("scale");
  assert!(tree.unrounded(3), "moving again");

  let mut tree = tree_with_animated_view(View::default());
  tree.set_transition_now(1000.0);
  assert!(tree.transition_write(2, AnimProp::Scale, Some(scalar(2.0))));
  tree.advance_transitions();
  assert!((tree.scale_transition_factor(2) - 2.0).abs() < 1e-6);
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  assert_eq!(tree.scale_transition_factor(2), 1.0, "a frozen zoom rasters for the scale it holds");
}

#[test]
fn a_move_after_a_frameless_freeze_takes_one_step() {
  // No frame runs while the panel is frozen (it asks for none): the track
  // was last advanced at 50, and the move at 2000 must not hand it the
  // whole span.
  let mut tree = tree_with_panel_rect();
  tree.transition_write(3, AnimProp::X, Some(scalar(100.0)));
  assert!(step(&mut tree, 50.0));
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  tree.set_transition_now(2000.0);
  tree.detach_node(2, 3).expect("detach");
  tree.insert_node(1, 3, None).expect("insert");
  assert!(tree.advance_transitions());
  assert!((rect_x(&tree, 3) - 50.0).abs() < 0.01, "nothing banked while frozen, got {}", rect_x(&tree, 3));
  assert!(step(&mut tree, 2016.0));
  assert!((rect_x(&tree, 3) - 66.0).abs() < 0.01, "one 16 ms step, got {}", rect_x(&tree, 3));
}

#[test]
fn freezing_or_resuming_motion_repaints_the_element() {
  // The paint walk reads a frozen track as at rest (rounding, stroke floor,
  // raster density): the freeze must reach the screen without waiting for
  // an unrelated change.
  let mut tree = tree_with_panel_rect();
  tree.transition_write(3, AnimProp::X, Some(scalar(100.0)));
  assert!(step(&mut tree, 16.0));
  let revision = tree.revision();
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  assert_ne!(tree.revision(), revision, "a freeze over motion repaints");
  let revision = tree.revision();
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  assert_eq!(tree.revision(), revision, "an unchanged rate changes nothing");
  tree.set_time_scale(2, None).expect("scale");
  assert_ne!(tree.revision(), revision, "a resume repaints");
  // Slow motion is still motion: 1 -> 0.5 needs no repaint.
  let revision = tree.revision();
  tree.set_time_scale(2, Some(0.5)).expect("scale");
  assert_eq!(tree.revision(), revision);
  // An element with no motion running has nothing to repaint.
  let mut idle = tree_with_panel_rect();
  let revision = idle.revision();
  idle.set_time_scale(2, Some(0.0)).expect("scale");
  assert_eq!(idle.revision(), revision);
}

#[test]
fn a_hold_due_in_the_freeze_frame_writes_its_lead() {
  // A 50 ms delay with 10 ms left when the frame at 56 freezes the panel
  // in its script work: the step up to 56 runs at the old rate, so the
  // hold came due 6 ms before the stamp and that frame shows the tween
  // 6 ms in, frozen there.
  let mut tree = tree_with_panel_rect();
  tree.edit(3, |el| {
    el.transitions = Some(Box::new(TransitionConfig {
      all: Some(TransitionEntry { delay_ms: 50.0, ..LINEAR_100.into() }),
      ..Default::default()
    }));
    Damage::None
  });
  tree.transition_write(3, AnimProp::X, Some(scalar(100.0)));
  assert!(step(&mut tree, 40.0));
  tree.set_transition_now(56.0);
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  assert!(!tree.advance_transitions(), "frozen, it asks for nothing");
  assert!((rect_x(&tree, 3) - 6.0).abs() < 0.01, "the lead is written, got {}", rect_x(&tree, 3));
  assert!(!step(&mut tree, 500.0));
  assert!((rect_x(&tree, 3) - 6.0).abs() < 0.01);
  tree.set_transition_now(1000.0);
  tree.set_time_scale(2, None).expect("scale");
  assert!(step(&mut tree, 1016.0));
  assert!((rect_x(&tree, 3) - 22.0).abs() < 0.01, "got {}", rect_x(&tree, 3));
}

#[test]
fn a_ghost_under_a_frozen_panel_leaves_when_the_panel_is_removed() {
  // Card 3 removed under the frozen panel waits; removing the panel itself
  // takes the panel's freeze away from everything leaving with it, the
  // nested ghost included.
  let mut tree = tree_with_exit_panel(None);
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  tree.set_transition_now(1000.0);
  tree.detach_node(2, 3).expect("detach");
  tree.destroy_node(3).expect("destroy");
  assert!(!step(&mut tree, 1050.0));
  assert_eq!(rect_x(&tree, 3), 0.0);
  tree.detach_node(1, 2).expect("detach");
  tree.destroy_node(2).expect("destroy");
  assert_eq!(tree.time_rate(3), Some(1.0), "the nested ghost runs at the root's rate");
  assert!(step(&mut tree, 1100.0));
  assert!((rect_x(&tree, 3) - 100.0).abs() < 0.01, "got {}", rect_x(&tree, 3));
  assert!(!step(&mut tree, 1200.0));
  assert!(tree.try_node(2).is_none() && tree.try_node(3).is_none(), "the whole cascade freed");
}

#[test]
fn a_frozen_ghost_let_go_with_its_parent_is_not_left_frozen() {
  // A ghost kept for a re-insert (detached, not destroyed) under a frozen
  // panel the renderer then destroys outright: it is let go, unlinked with
  // its exit dropped, and its rate is its own again.
  let mut tree = tree_with_exit_panel(None);
  tree.set_time_scale(2, Some(0.0)).expect("scale");
  tree.detach_node(2, 3).expect("detach");
  assert_eq!(tree.time_rate(3), Some(0.0));
  tree.destroy_node(2).expect("destroy");
  assert_eq!(tree.node(3).parent, None, "let go");
  assert_eq!(tree.time_rate(3), Some(1.0));
  assert!(!step(&mut tree, 100.0), "nothing left running");
  assert_eq!(rect_x(&tree, 3), 0.0, "its exit was dropped");
}

// ---- The scroll offset ----

#[test]
fn scroll_offset_is_the_painted_value_not_the_destination() {
  let mut tree = tree_with_animated_view(View::default());
  assert_eq!(tree.scroll_offset(2), Some(Vector::zero()), "an unset offset is zero");
  tree.set_transition_now(0.0);
  assert!(tree.transition_write(2, AnimProp::ScrollY, Some(scalar(100.0))));
  assert!(step(&mut tree, 25.0));
  assert_eq!(tree.scroll_offset(2), Some(Vector::new(0.0, 25.0)));
  assert!(!step(&mut tree, 100.0));
  assert_eq!(tree.scroll_offset(2), Some(Vector::new(0.0, 100.0)));
}

#[test]
fn scroll_offset_answers_for_a_view_only() {
  let tree = tree_with_animated_rect(LINEAR_100);
  assert_eq!(tree.scroll_offset(1), Some(Vector::zero()));
  assert_eq!(tree.scroll_offset(2), None, "a rect does not scroll");
  assert_eq!(tree.scroll_offset(99), None, "gone");
}

// ---- The scroll shift ----

// A curve that passes its end and comes back, so a shift meets an eased
// progress above 1 too.
const OVERSHOOT_300: TransitionSpec =
  TransitionSpec::Tween { duration_ms: 300.0, curve: Curve::Bezier(0.3, 1.6, 0.6, 1.0) };
const SCROLL_FRAME_MS: f64 = 16.0;
// What two runs of one motion may differ by after a shift: the float sums.
const SHIFT_SLACK: f32 = 0.01;

// A painted view whose scrollY animates on `entry`.
fn scroller(entry: TransitionEntry) -> RenderTree {
  let mut tree = tree_with_animated_view(View::default());
  set_scroll_entry(&mut tree, Some(entry));
  tree.set_transition_now(0.0);
  tree
}

fn set_scroll_entry(tree: &mut RenderTree, entry: Option<TransitionEntry>) {
  tree.edit(2, |el| {
    el.transitions = entry.map(|all| Box::new(TransitionConfig { all: Some(all), ..Default::default() }));
    Damage::None
  });
}

fn write_scroll(tree: &mut RenderTree, y: f32) -> bool {
  tree.transition_write(2, AnimProp::ScrollY, Some(scalar(y)))
}

fn scroll_y(tree: &RenderTree) -> f32 {
  tree.scroll_offset(2).expect("a view").y
}

fn shift_y(tree: &mut RenderTree, dy: f32) -> f32 {
  tree.shift_scroll(2, Vector::new(0.0, dy)).expect("a view").y
}

// Two runs of one motion from 0 to 1000, the second shifted by `d` after
// `at` frames: each frame's value of the second is the first's plus `d`,
// and both settle in the same frame.
fn assert_shifted_run(spec: TransitionSpec, at: usize, d: f32, repeat_the_write: bool) {
  let mut plain = scroller(spec.into());
  let mut shifted = scroller(spec.into());
  assert!(write_scroll(&mut plain, 1000.0));
  assert!(write_scroll(&mut shifted, 1000.0));
  for frame in 0..200 {
    if frame == at {
      let before = scroll_y(&shifted);
      let to = shift_y(&mut shifted, d);
      assert_eq!(to, 1000.0 + d, "the destination moves along");
      assert!((scroll_y(&shifted) - (before + d)).abs() < SHIFT_SLACK, "the painted offset moves at once");
      if repeat_the_write {
        assert!(write_scroll(&mut shifted, to), "consumed");
      }
    }
    let now = frame as f64 * SCROLL_FRAME_MS;
    let (plain_runs, shifted_runs) = (step(&mut plain, now), step(&mut shifted, now));
    let off = if frame >= at { d } else { 0.0 };
    let (want, got) = (scroll_y(&plain) + off, scroll_y(&shifted));
    assert!((got - want).abs() < SHIFT_SLACK, "{spec:?} shifted at {at}, frame {frame}: {got}, not {want}");
    assert_eq!(plain_runs, shifted_runs, "{spec:?} shifted at {at}: both settle at frame {frame}");
    if !plain_runs && frame > at {
      return;
    }
  }
  panic!("{spec:?} settles");
}

#[test]
fn a_shifted_motion_is_the_unshifted_one_moved() {
  let spring = TransitionSpec::spring(250.0, 0.0);
  let bouncy = TransitionSpec::spring(300.0, 0.4);
  for spec in [LINEAR_100, OVERSHOOT_300, spring, bouncy] {
    for at in [0, 1, 3, 5] {
      for d in [40.0, -300.0] {
        assert_shifted_run(spec, at, d, false);
        // The destination written back leaves the motion as it is.
        assert_shifted_run(spec, at, d, true);
      }
    }
  }
}

#[test]
fn a_shift_moves_a_held_write_and_the_offset_under_it() {
  let entry = TransitionEntry { delay_ms: 50.0, ..LINEAR_100.into() };
  let mut tree = scroller(entry);
  assert!(write_scroll(&mut tree, 500.0));
  assert_eq!(shift_y(&mut tree, 30.0), 530.0, "the held destination");
  assert_eq!(scroll_y(&tree), 30.0, "the offset at rest");
  // The hold is not longer for it: it applies at 50, and runs its 100.
  assert!(step(&mut tree, 50.0));
  assert!(step(&mut tree, 100.0));
  assert!((scroll_y(&tree) - 280.0).abs() < SHIFT_SLACK, "halfway from 30 to 530, got {}", scroll_y(&tree));
  assert!(!step(&mut tree, 150.0));
  assert_eq!(scroll_y(&tree), 530.0);
}

#[test]
fn a_shift_moves_a_running_track_and_the_write_held_behind_it() {
  let mut tree = scroller(LINEAR_100.into());
  assert!(write_scroll(&mut tree, 100.0));
  assert!(step(&mut tree, 50.0));
  set_scroll_entry(&mut tree, Some(TransitionEntry { delay_ms: 25.0, ..LINEAR_100.into() }));
  assert!(write_scroll(&mut tree, 200.0));
  assert_eq!(shift_y(&mut tree, 10.0), 210.0, "the latest destination is the held one");
  assert!((scroll_y(&tree) - 60.0).abs() < SHIFT_SLACK);
  assert!(step(&mut tree, 60.0));
  assert!((scroll_y(&tree) - 70.0).abs() < SHIFT_SLACK, "the track runs on toward 110, got {}", scroll_y(&tree));
  // The hold ends at 75 and its write runs its 100 from there.
  assert!(step(&mut tree, 174.0));
  assert!(!step(&mut tree, 175.0));
  assert_eq!(scroll_y(&tree), 210.0);
}

#[test]
fn a_shift_stops_a_destination_at_the_start_of_the_content() {
  let spring = TransitionSpec::spring(250.0, 0.0);
  for spec in [LINEAR_100, OVERSHOOT_300, spring] {
    let mut tree = scroller(spec.into());
    set_scroll_entry(&mut tree, None);
    assert!(!write_scroll(&mut tree, 400.0), "no declaration, no motion");
    tree.edit(2, |el| el.set_anim_value(AnimProp::ScrollY, scalar(400.0)));
    set_scroll_entry(&mut tree, Some(spec.into()));
    assert!(write_scroll(&mut tree, 100.0));
    assert!(step(&mut tree, 3.0 * SCROLL_FRAME_MS));
    let before = scroll_y(&tree);
    assert_eq!(shift_y(&mut tree, -150.0), 0.0, "{spec:?}: not -50");
    assert!((scroll_y(&tree) - (before - 150.0)).abs() < SHIFT_SLACK, "{spec:?}: the painted offset moves in full");
    let shifted = scroll_y(&tree);
    // No jump: with no time passed, the motion is where the shift put it.
    tree.set_transition_now(3.0 * SCROLL_FRAME_MS + 0.001);
    assert!(tree.advance_transitions());
    assert!((scroll_y(&tree) - shifted).abs() < 0.1, "{spec:?}: {} after {shifted}", scroll_y(&tree));
    let mut now = 3.0 * SCROLL_FRAME_MS;
    while step(&mut tree, now) {
      now += SCROLL_FRAME_MS;
      assert!(now < 5000.0, "settles");
    }
    assert_eq!(scroll_y(&tree), 0.0);
  }
}

#[test]
fn a_shift_at_the_end_of_a_curve_starts_again_from_the_present_value() {
  // Progress 1 with time left: there is no start from which the curve
  // reaches another destination, so the tween begins again where it is.
  let mut tree =
    scroller(TransitionSpec::Tween { duration_ms: 100.0, curve: Curve::Bezier(0.0, 1.0, 0.0, 1.0) }.into());
  assert!(write_scroll(&mut tree, 100.0));
  assert!(step(&mut tree, 99.9));
  let before = scroll_y(&tree);
  assert_eq!(shift_y(&mut tree, -150.0), 0.0);
  assert!((scroll_y(&tree) - (before - 150.0)).abs() < SHIFT_SLACK);
  assert!(step(&mut tree, 100.0));
  let value = scroll_y(&tree);
  assert!(value.is_finite() && (-51.0..=0.0).contains(&value), "from -50 to 0, got {value}");
  assert!(!step(&mut tree, 199.9 + SCROLL_FRAME_MS));
  assert_eq!(scroll_y(&tree), 0.0);
}

// The rate of the scroller's view, as its `timeScale` prop sets it.
fn set_scroll_rate(tree: &mut RenderTree, rate: f64) {
  tree.set_time_scale(2, Some(rate)).expect("a view");
}

#[test]
fn a_shift_under_a_time_scale_moves_the_motion_and_not_its_rate() {
  for spec in [LINEAR_100, TransitionSpec::spring(250.0, 0.0)] {
    let mut plain = scroller(spec.into());
    let mut shifted = scroller(spec.into());
    for tree in [&mut plain, &mut shifted] {
      set_scroll_rate(tree, 0.5);
      assert!(write_scroll(tree, 1000.0));
      assert!(step(tree, 2.0 * SCROLL_FRAME_MS));
    }
    assert_eq!(shift_y(&mut shifted, 40.0), 1040.0);
    for frame in 3..400 {
      let now = frame as f64 * SCROLL_FRAME_MS;
      let runs = step(&mut plain, now);
      assert_eq!(step(&mut shifted, now), runs, "{spec:?}: both settle at frame {frame}");
      assert!((scroll_y(&shifted) - scroll_y(&plain) - 40.0).abs() < SHIFT_SLACK, "{spec:?}, frame {frame}");
      if !runs {
        break;
      }
    }
    assert_eq!(scroll_y(&shifted), 1040.0);
  }
}

#[test]
fn a_shift_of_a_frozen_motion_shows_at_once_and_waits_with_it() {
  let mut tree = scroller(LINEAR_100.into());
  assert!(write_scroll(&mut tree, 1000.0));
  assert!(step(&mut tree, 50.0));
  set_scroll_rate(&mut tree, 0.0);
  assert_eq!(shift_y(&mut tree, 40.0), 1040.0);
  assert!((scroll_y(&tree) - 540.0).abs() < SHIFT_SLACK, "the content moved, so what is painted does");
  assert!(!step(&mut tree, 500.0), "frozen, it asks for no frame");
  assert!((scroll_y(&tree) - 540.0).abs() < SHIFT_SLACK, "and stands");
  set_scroll_rate(&mut tree, 1.0);
  assert!(step(&mut tree, 525.0));
  assert!((scroll_y(&tree) - 790.0).abs() < SHIFT_SLACK, "then goes on, got {}", scroll_y(&tree));
  assert!(!step(&mut tree, 550.0));
  assert_eq!(scroll_y(&tree), 1040.0);
}

#[test]
fn a_shift_while_the_clock_stands_is_seen_and_the_motion_goes_on_from_it() {
  let mut tree = scroller(LINEAR_100.into());
  assert!(write_scroll(&mut tree, 1000.0));
  assert!(step(&mut tree, 50.0));
  // The paused path: frames at one stamp.
  for paused in 1..=3 {
    assert_eq!(shift_y(&mut tree, 10.0), 1000.0 + 10.0 * paused as f32);
    step(&mut tree, 50.0);
    assert!((scroll_y(&tree) - (500.0 + 10.0 * paused as f32)).abs() < SHIFT_SLACK, "paused frame {paused}");
  }
  assert!(step(&mut tree, 75.0));
  assert!((scroll_y(&tree) - 780.0).abs() < SHIFT_SLACK, "got {}", scroll_y(&tree));
  assert!(!step(&mut tree, 100.0));
  assert_eq!(scroll_y(&tree), 1030.0);
}

#[test]
fn a_shift_at_rest_moves_the_offset_and_starts_nothing() {
  let mut tree = scroller(LINEAR_100.into());
  assert_eq!(shift_y(&mut tree, 25.0), 25.0);
  assert_eq!(scroll_y(&tree), 25.0);
  assert!(!step(&mut tree, 16.0), "nothing runs");
  assert_eq!(shift_y(&mut tree, -40.0), 0.0, "at rest the offset is the destination");
  assert_eq!(scroll_y(&tree), 0.0);
  let revision = tree.revision();
  assert_eq!(shift_y(&mut tree, 0.0), 0.0);
  assert_eq!(shift_y(&mut tree, -5.0), 0.0);
  assert_eq!(tree.revision(), revision, "nothing moved, nothing to paint");
}

#[test]
fn a_shift_moves_each_axis_by_its_own_delta() {
  let mut tree = scroller(LINEAR_100.into());
  assert!(tree.transition_write(2, AnimProp::ScrollX, Some(scalar(100.0))));
  assert!(step(&mut tree, 50.0));
  assert_eq!(tree.shift_scroll(2, Vector::new(0.0, 7.0)), Some(Vector::new(100.0, 7.0)));
  assert_eq!(tree.scroll_offset(2), Some(Vector::new(50.0, 7.0)));
}

#[test]
fn a_shift_answers_for_a_view_only() {
  let mut tree = tree_with_animated_rect(LINEAR_100);
  assert_eq!(tree.shift_scroll(2, Vector::new(1.0, 1.0)), None);
  assert_eq!(tree.shift_scroll(99, Vector::new(1.0, 1.0)), None);
}

// ---- A write of the running destination ----

#[test]
fn an_equal_write_leaves_a_tween_as_it_is() {
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(100.0)));
  step(&mut tree, 50.0);
  assert!(tree.transition_write(2, AnimProp::X, Some(scalar(100.0))), "consumed: nothing snaps");
  step(&mut tree, 75.0);
  assert!((rect_x(&tree, 2) - 75.0).abs() < 0.01, "not started again, got {}", rect_x(&tree, 2));
  assert!(!step(&mut tree, 100.0));
  assert_eq!(tree.take_settled_transitions(), vec![(2, AnimProp::X)], "one end");
}

#[test]
fn an_equal_write_keeps_a_hold() {
  let entry = TransitionEntry { delay_ms: 50.0, ..LINEAR_100.into() };
  let mut tree = tree_with_entry(entry);
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(100.0)));
  step(&mut tree, 40.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(100.0)));
  step(&mut tree, 100.0);
  assert!((rect_x(&tree, 2) - 50.0).abs() < 0.01, "held to 50, not to 90, got {}", rect_x(&tree, 2));
}

#[test]
fn a_write_back_to_the_running_destination_drops_the_hold_behind_it() {
  let entry = TransitionEntry { delay_ms: 20.0, ..LINEAR_100.into() };
  let mut tree = tree_with_animated_rect(LINEAR_100);
  tree.set_transition_now(0.0);
  tree.transition_write(2, AnimProp::X, Some(scalar(100.0)));
  step(&mut tree, 50.0);
  tree.edit(2, |el| {
    el.transitions = Some(Box::new(TransitionConfig { all: Some(entry), ..Default::default() }));
    Damage::None
  });
  tree.transition_write(2, AnimProp::X, Some(scalar(0.0)));
  tree.transition_write(2, AnimProp::X, Some(scalar(100.0)));
  assert!(step(&mut tree, 75.0));
  assert!((rect_x(&tree, 2) - 75.0).abs() < 0.01, "the track runs on, got {}", rect_x(&tree, 2));
  assert!(!step(&mut tree, 100.0), "and nothing is held behind it");
  assert_eq!(rect_x(&tree, 2), 100.0);
}

#[test]
fn an_equal_write_without_a_declaration_snaps() {
  let mut tree = scroller(LINEAR_100.into());
  assert!(write_scroll(&mut tree, 100.0));
  assert!(step(&mut tree, 50.0));
  set_scroll_entry(&mut tree, None);
  assert!(!write_scroll(&mut tree, 100.0), "the normal write takes over");
  assert!(!step(&mut tree, 60.0), "the track is gone");
}

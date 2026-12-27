use crate::color::{color_to_oklab, oklab_to_color};
use crate::motion::{scaled_step, spring_step, TrackStart};
use crate::renderer::{Color, Point, Rect, Size};
use crate::rendertree::tree::NodeMap;
use crate::rendertree::{Damage, Element, ElementKind, OriginCoord, ShadowState};
use std::cell::Cell;

pub use crate::motion::{Curve, TransitionSpec};

// Native transitions (okf/done/native-transitions.md): a `transition`
// declaration on an element makes numeric property writes animate on the
// Rust side. JS writes only targets; the tree owns time. This module holds
// the element-side pieces: the per-element config, the per-property track
// state, and the property mapping. The curve/spring math and the spec
// vocabulary live in `crate::motion` (shared with the spatial arena's node
// transitions); the tree-level plumbing (starting, advancing and settling
// tracks against nodes) lives in tree.rs, where the node map and damage
// application are.

/// A property a transition can animate: the numeric-scalar set. The JSX name
/// to variant mapping lives in the plugin layer (flux); the tree side works
/// in these ids only. Which kinds carry which variant is answered by
/// `Element::anim_value` below - a variant a kind does not have simply reads
/// as None there, and the write falls back to the normal (snapping) path.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AnimProp {
  // Detached-only geometry (rect/oval/text/texture; path has x/y only), and
  // on a view the transform translation.
  X,
  Y,
  W,
  H,
  // Line endpoints (detached-only).
  X1,
  Y1,
  X2,
  Y2,
  // View-only.
  ScrollX,
  ScrollY,
  Opacity,
  // Transform origin, pixel form only (a fraction origin snaps).
  OriginX,
  OriginY,
  Perspective,
  // Clip corner radius, single-number form only (like Radius).
  ClipRadius,
  // Texture source crop (both forms; the crop is paint state, not geometry).
  SrcX,
  SrcY,
  SrcW,
  SrcH,
  // Line dash pattern.
  OnLength,
  OffLength,
  DashOffset,
  Rotate,
  RotateX,
  RotateY,
  Scale,
  ScaleX,
  ScaleY,
  // Shared paint state (kinds with a PaintState).
  StrokeWidth,
  // Solid paint color, interpolated in oklab. A gradient never animates.
  Color,
  // Rect corner radius, single-number form only.
  Radius,
  // The drop shadow as one value (rect, oval, path), like CSS box-shadow:
  // offset, blur, spread and color move together, the color in oklab. An
  // unset shadow reads as ShadowState::NONE, so a shadow fades in from
  // nothing and a write of none fades it out (a settle on NONE clears it).
  Shadow,
  // The layout slide (okf/done/transition-layout-animations.md): the
  // node's painted box in its parent's frame, animated toward the solved
  // one after a reflow. Not a writable property - the JSX name table never
  // maps to it and the lifecycle passes never seed it; the tree starts its
  // tracks itself (tree/transitions.rs start_layout_slides).
  Layout,
}

/// The kind of value an animatable property carries (and a value is):
/// which decoder a write goes through, and what a track's lanes encode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AnimKind {
  Scalar,
  Color,
  Box,
  Shadow,
}

impl AnimProp {
  /// The value kind this property carries, stated once for every id so a
  /// new variant is matched here or nowhere.
  pub fn kind(self) -> AnimKind {
    use AnimProp::*;
    match self {
      Color => AnimKind::Color,
      Layout => AnimKind::Box,
      Shadow => AnimKind::Shadow,
      X | Y | W | H | X1 | Y1 | X2 | Y2 | ScrollX | ScrollY | Opacity | OriginX | OriginY | Perspective
      | ClipRadius | SrcX | SrcY | SrcW | SrcH | OnLength | OffLength | DashOffset | Rotate | RotateX | RotateY
      | Scale | ScaleX | ScaleY | StrokeWidth | Radius => AnimKind::Scalar,
    }
  }
}

/// A value an animatable property carries: the scalar set, solid colors,
/// a box (the layout slide's painted box) and a shadow. Colors interpolate
/// in oklab (with alpha as its own linear lane), so a red-to-blue transition
/// passes through neither gray nor purple mud; a shadow's color does the
/// same beside its geometry lanes.
#[derive(Clone, Copy, Debug)]
pub enum AnimValue {
  Scalar(f32),
  Color(Color),
  Box(Rect),
  Shadow(ShadowState),
}

impl AnimValue {
  pub fn kind(self) -> AnimKind {
    match self {
      AnimValue::Scalar(_) => AnimKind::Scalar,
      AnimValue::Color(_) => AnimKind::Color,
      AnimValue::Box(_) => AnimKind::Box,
      AnimValue::Shadow(_) => AnimKind::Shadow,
    }
  }
}

/// A lifecycle endpoint (`from` at mount, `exit` at removal): the value the
/// property animates from or to, with the motion that direction plays -
/// resolved by the decoder, so an endpoint without its own `curve`,
/// `duration`, `bounce` or `delay` carries its entry's, and the runtime
/// never falls back. Each direction owning its motion is what lets an
/// ease-out enter pair with an ease-in exit instead of playing its curve
/// backwards.
#[derive(Clone, Copy, Debug)]
pub struct Endpoint {
  pub value: AnimValue,
  pub spec: TransitionSpec,
  pub delay_ms: f32,
}

/// One declared transition: the motion spec plus the conveniences that ride
/// with it. `delay_ms` holds each write for that long (animation-clock time)
/// before it applies; `from` seeds a mount-time enter animation - at the
/// node's first attach the property snaps to `from` and animates to the
/// value it mounted with; `exit` seeds the removal animation - a removed
/// node stays in the tree, animates the property to `exit`, and is freed
/// when its exit tracks settle (see tree.rs `detach_node`). `from` and
/// `exit` are meaningful on per-property entries only (the decoder rejects
/// them under `all`).
#[derive(Clone, Copy, Debug)]
pub struct TransitionEntry {
  pub spec: TransitionSpec,
  pub delay_ms: f32,
  pub from: Option<Endpoint>,
  pub exit: Option<Endpoint>,
}

impl From<TransitionSpec> for TransitionEntry {
  fn from(spec: TransitionSpec) -> Self {
    TransitionEntry { spec, delay_ms: 0.0, from: None, exit: None }
  }
}

/// The transition declaration an element carries: per-property entries plus
/// an `all` catch-all. Applies to writes from the moment it is set; it does
/// not retroactively affect running tracks.
///
/// `stagger_ms` makes the element a stagger group: every descendant enter
/// (`from`) or exit that begins in the same frame under this element gets
/// `index * stagger_ms` of extra delay, indexed in occurrence order (enters
/// and exits count separately). The nearest declaring ancestor wins; nested
/// groups never compound. It orchestrates descendants only - the element's
/// own lifecycle is staggered by ITS ancestors, and ordinary property
/// writes never stagger.
#[derive(Clone, Debug, Default)]
pub struct TransitionConfig {
  pub props: Vec<(AnimProp, TransitionEntry)>,
  pub all: Option<TransitionEntry>,
  pub stagger_ms: Option<f32>,
  // The layout slide's motion (`layout` in the declaration): a reflow moves
  // the node from the box it was painted at to its new solved box on it.
  // Not a property entry - `entry_for` never answers with it, and its
  // `from`/`exit` are always None.
  pub layout: Option<TransitionEntry>,
}

impl TransitionConfig {
  pub fn entry_for(&self, prop: AnimProp) -> Option<TransitionEntry> {
    self.props.iter().find(|(p, _)| *p == prop).map(|(_, e)| *e).or(self.all)
  }
}

/// Layout slide state, carried by the nodes declaring a `layout` transition
/// (okf/done/transition-layout-animations.md, okf/done/transition-layout-size.md);
/// the tree keeps it in step with the declaration on every edit
/// (tree/transitions.rs reconcile_slide).
#[derive(Clone, Copy, Debug, Default)]
pub struct Slide {
  /// The parent the node was last laid out under. A reflow under another
  /// parent has no previous box in this frame to slide from, so the node
  /// snaps there and anchors; None until its first layout under the
  /// current parent.
  pub under: Option<u64>,
  /// The painted box while a slide runs, in the parent's frame: the slide
  /// lane's value, written by its track. None when the node sits on its
  /// solved box. Its origin is where the node is placed, its size the box
  /// the node's own paint, clip, backdrop and hit test cover and the box
  /// its children are laid out against (layout/context.rs
  /// animated_layouts).
  pub at: Option<Rect>,
}

/// The runtime lifecycle state the transition machinery keeps per node, as
/// opposed to `Element::transitions`, the declaration: whether the node has
/// been shown, whether its enter has been spent, whether it is on its way
/// out, and the layout slide it is in. Default is a fresh node; the next
/// lifecycle fact belongs here.
#[derive(Debug, Default)]
pub struct Lifecycle {
  /// The paint walk has entered the node at least once (composite.rs
  /// record_node): it has been shown. Property writes before that snap, so
  /// an element's first painted state is what it holds then and never the
  /// tail of an animation from the kind's defaults (tree/transitions.rs
  /// transition_write). A Cell because the walk traverses a shared tree.
  pub painted: Cell<bool>,
  /// The enter pass has run for this node (tree/transitions.rs
  /// apply_enter_transitions, at the first advance after its first attach).
  /// Guards the mount-time `from` enter animation: it fires on the first
  /// attach only, never again on a move or reorder.
  pub entered: bool,
  /// An exit root: detached by the renderer but kept in the tree, with its
  /// whole subtree, until every `exit` track under it settles - out of the
  /// parent's layout flow, painted at its last computed box. Only the
  /// node the renderer removed carries the mark; a descendant's membership
  /// is the tree itself (tree/transitions.rs exit_root_of). Exiting subtrees
  /// are hit-test invisible; a re-insert clears the flag and abandons the
  /// exit (a move, not a removal). See tree.rs detach_node.
  pub exiting: bool,
  /// destroy_node was called while the node was under an exit root: free it
  /// when the cascade resolves (the root's settle, or the abandon of a root
  /// that turned out to be a move) instead of deferring to a destroy that
  /// already happened.
  pub doomed: bool,
  /// The renderer detached this node while it sat under an exit root in
  /// flight, so it stays linked and leaves with that cascade. It is no
  /// longer its parent's: when the cascade resolves it is freed if it was
  /// destroyed meanwhile, else unlinked and kept for its own destroy or a
  /// re-insert (a node the renderer's owner still holds), never freed
  /// with the subtree it was removed from (tree/transitions.rs
  /// release_removed).
  pub removed: bool,
  /// Layout slide state (`Slide`), on the nodes declaring a `layout`
  /// transition only; the tree keeps it in step with the declaration
  /// (tree/transitions.rs reconcile_slide).
  pub slide: Option<Slide>,
}

/// A write held by `delay`: it applies (starts or retargets a track) when
/// its hold has counted down, exactly as if JS had written it then, and
/// the track starts that much past its beginning (a frame landing late
/// past the slot finds the motion already that far along). Until then the
/// element keeps whatever motion or rest it had - a running track toward
/// an older target keeps going and may settle (and fire its end event)
/// naturally. A newer write of another value replaces the hold; a snap write
/// drops it. `remaining_ms` is what is left of the hold, `since_ms` the
/// stamp it was last counted down to; the count runs at the rate of the
/// element it writes (`Element::rate`, the spatial arena's shape), so a
/// frozen element's hold waits.
#[derive(Clone, Copy, Debug)]
pub struct PendingWrite {
  pub node: u64,
  pub prop: AnimProp,
  pub to: AnimValue,
  pub spec: TransitionSpec,
  pub remaining_ms: f64,
  pub since_ms: f64,
}

// Track values are lane vectors: scalars use one lane, colors four (oklab
// L/a/b plus alpha), boxes four (x, y, width, height), shadows eight (dx,
// dy, blur, spread, then the color's four). Unused lanes hold zero. Tween
// and spring math run per lane; a color spring is four independent
// oscillators sharing one spec.
pub type Lanes = [f32; 8];

fn to_lanes(v: AnimValue) -> (Lanes, AnimKind) {
  let lanes = match v {
    AnimValue::Scalar(s) => [s, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    AnimValue::Color(c) => {
      let [l, a, b, alpha] = color_to_oklab(c);
      [l, a, b, alpha, 0.0, 0.0, 0.0, 0.0]
    }
    AnimValue::Box(r) => [r.origin.x, r.origin.y, r.size.width, r.size.height, 0.0, 0.0, 0.0, 0.0],
    AnimValue::Shadow(s) => {
      let [l, a, b, alpha] = color_to_oklab(s.color);
      [s.dx, s.dy, s.blur, s.spread, l, a, b, alpha]
    }
  };
  (lanes, v.kind())
}

fn from_lanes(lanes: Lanes, kind: AnimKind) -> AnimValue {
  match kind {
    AnimKind::Scalar => AnimValue::Scalar(lanes[0]),
    AnimKind::Color => AnimValue::Color(oklab_to_color([lanes[0], lanes[1], lanes[2], lanes[3]])),
    AnimKind::Box => AnimValue::Box(Rect::new(Point::new(lanes[0], lanes[1]), Size::new(lanes[2], lanes[3]))),
    // A bouncy spring may dip the blur under zero on its way; a negative
    // radius has no meaning, so it reads as a hard edge until it recovers.
    AnimKind::Shadow => AnimValue::Shadow(ShadowState {
      dx: lanes[0],
      dy: lanes[1],
      blur: lanes[2].max(0.0),
      spread: lanes[3],
      color: oklab_to_color([lanes[4], lanes[5], lanes[6], lanes[7]]),
    }),
  }
}

/// How close a tween's curve may be to its end value for a shift that stops
/// at the floor to solve a new start (`Track::shift`): past it the start is
/// a division by almost nothing, and the tween starts again from its
/// present value instead.
const CURVE_END_EPS: f32 = 1e-3;

/// Interpolation state of one running track. Time lives on the track: a
/// tween carries how far it has run, a spring integrates each step, so
/// the stamp only says what app time it is and no start time is ever
/// shifted: each step is the app time since, at the animated element's
/// rate (`Element::rate`, the spatial arena's model).
#[derive(Clone, Copy, Debug)]
pub enum TrackState {
  Tween {
    from: Lanes,
    /// How far into the tween the track is.
    elapsed_ms: f64,
  },
  /// The distance left to the destination and the velocity (per second),
  /// integrated each frame. A distance and not a position: a position is held
  /// in the 32-bit steps of its own size, which at a scroll offset of 16,384
  /// px are wider than the settle threshold, so the last step to the
  /// destination would round away in every frame and never settle.
  Spring { away: Lanes, vel: Lanes },
}

/// One running animation: a (node, prop) pair moving toward `to`.
#[derive(Debug)]
pub struct Track {
  pub node: u64,
  pub prop: AnimProp,
  pub spec: TransitionSpec,
  pub state: TrackState,
  // The stamp the track is advanced to: the step it takes at an advance
  // is the app time since, at its element's rate.
  since_ms: f64,
  // Motion time already owed to the track: the time up to the stamp at
  // the old rate when its element's rate changed (`Transitions::rebase`),
  // or the lead of a held write that came due late. The next advance steps
  // it first, at any rate.
  owed_ms: f64,
  to: Lanes,
  // What the lanes encode, for the write-back.
  kind: AnimKind,
  // Settle threshold, scaled to the animated distance so pixels and
  // unit-scale values (opacity, oklab) both settle promptly.
  eps: f32,
}

fn eps_for(from: Lanes, to: Lanes) -> f32 {
  let mut d = 0.0f32;
  for i in 0..from.len() {
    d = d.max((to[i] - from[i]).abs());
  }
  (d.max(1.0) * 1e-3).max(1e-3)
}

impl Track {
  pub fn target(&self) -> AnimValue {
    from_lanes(self.to, self.kind)
  }

  /// Advance to `now_ms` at `rate`: the track's step is the app time since
  /// it was last advanced, scaled, after any time a rate change banked.
  /// Returns the value to write and whether the track settled; a settled
  /// track reports the target exactly. None for a frozen track with
  /// nothing banked: it moved its stamp and nothing else, so nothing is
  /// written (a write would damage the element every frame something else
  /// draws).
  pub fn advance(&mut self, now_ms: f64, rate: f64) -> Option<(AnimValue, bool)> {
    let dt_ms = std::mem::take(&mut self.owed_ms) + scaled_step(&mut self.since_ms, now_ms, rate);
    if rate == 0.0 && dt_ms == 0.0 {
      return None;
    }
    Some(self.step(dt_ms))
  }

  /// Step the motion by `dt_ms` (see `advance`).
  pub fn step(&mut self, dt_ms: f64) -> (AnimValue, bool) {
    let kind = self.kind;
    let (lanes, settled) = self.step_lanes(dt_ms);
    (from_lanes(lanes, kind), settled)
  }

  /// Move the whole motion by `delta` (a scalar track): its present value
  /// and its destination, with the elapsed time and the velocity kept, so
  /// every later value is the unshifted run's plus `delta`. The destination
  /// stops at `floor`; the present value moves by `delta` all the same, and
  /// the rest of the motion ends at the floor.
  fn shift(&mut self, delta: f32, floor: f32) {
    let moved = self.to[0] + delta;
    let to = moved.max(floor);
    match (&mut self.state, self.spec) {
      // Nothing but what the floor cuts from the destination.
      (TrackState::Spring { away, .. }, _) => away[0] += moved - to,
      (TrackState::Tween { from, elapsed_ms }, TransitionSpec::Tween { duration_ms, curve }) => {
        if to == moved {
          from[0] += delta;
        } else {
          // Another destination under the same curve: the start is the one
          // from which the curve, as far as it has run, gives the present
          // value.
          let e = curve.eval((*elapsed_ms / duration_ms as f64).clamp(0.0, 1.0) as f32);
          let present = from[0] + (self.to[0] - from[0]) * e + delta;
          let left = 1.0 - e;
          if left.abs() > CURVE_END_EPS {
            from[0] = (present - to * e) / left;
          } else {
            from[0] = present;
            *elapsed_ms = 0.0;
          }
        }
      }
      // Paired at creation and on retarget, as in `step_lanes`.
      (TrackState::Tween { from, .. }, TransitionSpec::Spring { .. }) => from[0] += delta,
    }
    self.to[0] = to;
  }

  fn step_lanes(&mut self, dt_ms: f64) -> (Lanes, bool) {
    match (&mut self.state, self.spec) {
      (TrackState::Tween { from, elapsed_ms }, TransitionSpec::Tween { duration_ms, curve }) => {
        *elapsed_ms += dt_ms;
        let p = (*elapsed_ms / duration_ms as f64).clamp(0.0, 1.0) as f32;
        if p >= 1.0 {
          return (self.to, true);
        }
        let e = curve.eval(p);
        let mut out = *from;
        for i in 0..out.len() {
          out[i] += (self.to[i] - out[i]) * e;
        }
        (out, false)
      }
      (TrackState::Spring { away, vel }, TransitionSpec::Spring { omega, zeta }) => {
        let dt = (dt_ms / 1000.0) as f32;
        let mut settled = true;
        let mut out = self.to;
        for i in 0..away.len() {
          let (x, v) = spring_step(away[i], vel[i], omega, zeta, dt);
          away[i] = x;
          vel[i] = v;
          out[i] += x;
          if x.abs() >= self.eps || v.abs() >= self.eps * omega {
            settled = false;
          }
        }
        if settled {
          return (self.to, true);
        }
        (out, false)
      }
      // Spec kind and state kind are paired at creation and on retarget;
      // a mismatch cannot arise, but settle instantly rather than panic.
      _ => (self.to, true),
    }
  }
}

/// Tree-level transition state: the running tracks and the animation clock,
/// stamped once per frame from the app timeline (the paced clock) before the
/// JS frame work runs, so writes and the advance agree on time.
#[derive(Default)]
pub struct Transitions {
  /// The animation clock the tracks run on: the latest stamp, zero before
  /// the first one (see `set_now`).
  pub now_ms: f64,
  // Whether a stamp has arrived: the first one starts the clock.
  started: bool,
  tracks: Vec<Track>,
  // Delayed writes waiting for their activation time (tree.rs drains the
  // due ones at the top of each advance).
  pending: Vec<PendingWrite>,
  // (node, prop) pairs whose track settled, awaiting the embedder's drain
  // (the onTransitionEnd dispatch). Cancelled tracks never land here.
  pub settled: Vec<(u64, AnimProp)>,
  // Nodes attached this tick whose enter pass has not run: insert_node
  // queues, the next advance drains (tree.rs apply_enter_transitions).
  // The tick's effects have all run by then, so a transition config or a
  // mounted value that lands after the insert is in place - JSX attaches a
  // template's children before their props effect, and a dynamic
  // `transition` prop lands from an effect after the root's insert.
  pub entering: Vec<u64>,
  // Exit roots whose gate needs a look at the next advance without a
  // settle to prompt it: a member re-inserted elsewhere mid-cascade may
  // have carried the root's last running exit away (tree.rs abandon_exit).
  pub exit_checks: Vec<u64>,
  // Per-frame stagger counters, keyed by (group ancestor, is_exit): how many
  // descendant enters/exits the group has seen this frame. Cleared at every
  // clock stamp (tree.rs set_transition_now), so a batch mounted in one tick
  // cascades and later frames start their own count at zero.
  stagger_counts: std::collections::HashMap<(u64, bool), u32>,
}

impl Transitions {
  pub fn is_empty(&self) -> bool {
    self.tracks.is_empty() && self.pending.is_empty()
  }

  /// A node a transition is running on (or waiting out its delay), for
  /// whoever reports why the tree still wants frames. A frozen one is not
  /// running (`rate_of`: the element's rate, None for a gone node).
  pub fn running_node(&self, rate_of: &dyn Fn(u64) -> Option<f64>) -> Option<u64> {
    let moving = |node: u64| rate_of(node).is_some_and(|rate| rate > 0.0);
    let track = self.tracks.iter().map(|track| track.node).find(|&node| moving(node));
    track.or_else(|| self.pending.iter().map(|write| write.node).find(|&node| moving(node)))
  }

  /// Whether a track or held write runs on a node that is not frozen: the
  /// frame demand. A frozen subtree waits without asking for frames; the
  /// write that resumes it requests the frame.
  pub fn demand(&self, rate_of: &dyn Fn(u64) -> Option<f64>) -> bool {
    self.running_node(rate_of).is_some()
  }

  /// The rate of the nodes in `changed` (node to its old rate) moved at the
  /// current stamp: their tracks bank the time up to it at the old rate,
  /// and their holds count down to it, so a rate written in a frame's
  /// script work governs from that frame's stamp on (the spatial arena,
  /// which advances before the script work, does the same), and a resume
  /// never applies the frozen span at once.
  pub fn rebase(&mut self, changed: &NodeMap<f64>) {
    let now = self.now_ms;
    for t in &mut self.tracks {
      if let Some(&old) = changed.get(&t.node) {
        t.owed_ms += scaled_step(&mut t.since_ms, now, old);
      }
    }
    for w in &mut self.pending {
      if let Some(&old) = changed.get(&w.node) {
        w.remaining_ms -= scaled_step(&mut w.since_ms, now, old);
      }
    }
  }

  /// The next stagger index for a lifecycle event under `group` this frame
  /// (post-incremented). Enters and exits count separately, so a swap that
  /// removes and mounts in one tick runs two clean cascades.
  pub fn stagger_index(&mut self, group: u64, exit: bool) -> u32 {
    let count = self.stagger_counts.entry((group, exit)).or_insert(0);
    let index = *count;
    *count += 1;
    index
  }

  /// Stamp the clock with this frame's app time. The first stamp starts
  /// the clock: every track and held write started before it, all timed
  /// at zero, moves as one to the stamp, so a target written before the
  /// first frame - module evaluation, a mount, the bootstrap flush - begins
  /// its full duration at the first frame that runs instead of integrating
  /// the startup latency (or, after a reload, the previous app's whole
  /// runtime) in one step (okf/done/transition-clock-startup-anchor.md).
  /// Stagger indices are per frame: each stamp opens a fresh count.
  /// Returns whether this stamp started the clock.
  pub fn set_now(&mut self, now_ms: f64) -> bool {
    let first = !self.started;
    if first {
      self.started = true;
      for t in &mut self.tracks {
        t.since_ms = now_ms;
      }
      for w in &mut self.pending {
        w.since_ms = now_ms;
      }
    }
    self.now_ms = now_ms;
    self.stagger_counts.clear();
    first
  }

  /// Hold a delayed write until its hold has counted down. One hold per
  /// (node, prop): a newer write replaces it, delay restarted. The write
  /// applies at the first advance that finds it due, and its track starts
  /// as far in as that advance overshot the slot: a frame that lands late
  /// finds the motion already that far along, so a hitch never shifts a
  /// cascade's spacing.
  pub fn schedule(&mut self, write: PendingWrite) {
    self.unschedule(write.node, write.prop);
    self.pending.push(write);
  }

  pub fn unschedule(&mut self, node: u64, prop: AnimProp) {
    self.pending.retain(|w| !(w.node == node && w.prop == prop));
  }

  /// Count the held writes down to `now_ms`, each at its element's rate
  /// (`rate_of`; a hold on a gone node is dropped), and drain the ones that
  /// came due, each with its lead: how far past its slot this advance
  /// landed, on the element's time.
  pub fn take_due(&mut self, now_ms: f64, rate_of: &dyn Fn(u64) -> Option<f64>) -> Vec<(PendingWrite, f64)> {
    let mut due = Vec::new();
    self.pending.retain_mut(|w| {
      let Some(rate) = rate_of(w.node) else { return false };
      w.remaining_ms -= scaled_step(&mut w.since_ms, now_ms, rate);
      if w.remaining_ms <= 0.0 {
        due.push((*w, -w.remaining_ms));
        false
      } else {
        true
      }
    });
    due
  }

  /// Start or retarget the track for (node, prop) from `start` (see
  /// `TrackStart`: the current stamp and no lead for a write landing now,
  /// the overshoot as lead for a held write coming due). `current` is the
  /// property's present value (the from-value for a fresh or restarted
  /// tween); a running spring keeps its position and velocity and only
  /// moves its equilibrium. `current` and `to` must be the same AnimValue
  /// kind (the caller guarantees it by reading `current` for the same
  /// property). Returns whether a track now runs for the pair - false means
  /// the value already sits on the target and there was nothing to animate.
  pub fn retarget(
    &mut self,
    node: u64,
    prop: AnimProp,
    current: AnimValue,
    to: AnimValue,
    spec: TransitionSpec,
    start: TrackStart,
  ) -> bool {
    let (cur, kind) = to_lanes(current);
    let (to, _) = to_lanes(to);
    let mut away = cur;
    for i in 0..away.len() {
      away[i] -= to[i];
    }
    let fresh = |t: &mut Track| {
      t.state = match spec {
        TransitionSpec::Tween { .. } => TrackState::Tween { from: cur, elapsed_ms: 0.0 },
        TransitionSpec::Spring { .. } => TrackState::Spring { away, vel: Lanes::default() },
      };
      t.since_ms = start.since_ms;
      // The lead is motion time already owed: the next advance steps it
      // and writes the value, at any rate.
      t.owed_ms = start.lead_ms.max(0.0);
    };
    if let Some(t) = self.tracks.iter_mut().find(|t| t.node == node && t.prop == prop) {
      if let TrackState::Spring { away, .. } = &mut t.state {
        for i in 0..away.len() {
          away[i] += t.to[i] - to[i];
        }
      }
      t.to = to;
      t.eps = eps_for(cur, to);
      let keep_spring_state = matches!((&t.state, spec), (TrackState::Spring { .. }, TransitionSpec::Spring { .. }));
      t.spec = spec;
      if !keep_spring_state {
        fresh(t);
      }
      return true;
    }
    if to == cur {
      return false;
    }
    let mut t = Track {
      node,
      prop,
      spec,
      state: TrackState::Spring { away, vel: Lanes::default() },
      since_ms: start.since_ms,
      owed_ms: 0.0,
      to,
      kind,
      eps: eps_for(cur, to),
    };
    fresh(&mut t);
    self.tracks.push(t);
    true
  }

  /// Where the pair's value ends up as things stand, in lanes: the held
  /// write's value, which applies last, else the running track's.
  fn end(&self, node: u64, prop: AnimProp) -> Option<Lanes> {
    let held = self.pending.iter().find(|w| w.node == node && w.prop == prop).map(|w| to_lanes(w.to).0);
    held.or_else(|| self.tracks.iter().find(|t| t.node == node && t.prop == prop).map(|t| t.to))
  }

  /// Whether a value being written is the one the pair is already on its
  /// way to. Such a write changes nothing: the track keeps its start, its
  /// elapsed time and its motion, a held write keeps its hold (CSS starts no
  /// transition for a value that did not change; the spatial arena's lanes
  /// follow the same rule). A write back to the running track's destination
  /// drops the other value held behind it.
  pub fn already_headed(&mut self, node: u64, prop: AnimProp, to: AnimValue) -> bool {
    let (to, _) = to_lanes(to);
    if self.end(node, prop) == Some(to) {
      return true;
    }
    let running = self.tracks.iter().any(|t| t.node == node && t.prop == prop && t.to == to);
    if running {
      self.unschedule(node, prop);
    }
    running
  }

  /// `end` of a scalar property: the destination of its motion, None with
  /// nothing running or held.
  pub fn destination(&self, node: u64, prop: AnimProp) -> Option<f32> {
    self.end(node, prop).map(|to| to[0])
  }

  /// Move the scalar motion of (node, prop) by `delta`: the running track
  /// (its present value, its start and its destination; the elapsed time
  /// and the velocity stay) and a held write's value. A destination stops
  /// at `floor`. Returns where the pair now ends up, None with nothing
  /// running or held. The element's own value is the caller's to move
  /// (`RenderTree::shift_scroll`).
  pub fn shift(&mut self, node: u64, prop: AnimProp, delta: f32, floor: f32) -> Option<f32> {
    if let Some(t) = self.tracks.iter_mut().find(|t| t.node == node && t.prop == prop) {
      t.shift(delta, floor);
    }
    if let Some(w) = self.pending.iter_mut().find(|w| w.node == node && w.prop == prop) {
      if let AnimValue::Scalar(to) = &mut w.to {
        *to = (*to + delta).max(floor);
      }
    }
    self.destination(node, prop)
  }

  /// Drop the track and any pending write for (node, prop): a non-animated
  /// write to the property took over (null reset, non-numeric value).
  pub fn cancel(&mut self, node: u64, prop: AnimProp) {
    self.tracks.retain(|t| !(t.node == node && t.prop == prop));
    self.unschedule(node, prop);
  }

  /// Drop every track and pending write of a node (it is being freed, or an
  /// exit was abandoned by a re-insert).
  pub fn cancel_props(&mut self, node: u64, props: &[AnimProp]) {
    self.tracks.retain(|t| !(t.node == node && props.contains(&t.prop)));
    self.pending.retain(|w| !(w.node == node && props.contains(&w.prop)));
  }

  pub fn cancel_node(&mut self, node: u64) {
    self.tracks.retain(|t| t.node != node);
    self.pending.retain(|w| w.node != node);
  }

  /// Where the running track for (`node`, `prop`) is headed, a held write
  /// included (it is where the value goes next); None with nothing running.
  pub fn target(&self, node: u64, prop: AnimProp) -> Option<AnimValue> {
    self
      .tracks
      .iter()
      .find(|t| t.node == node && t.prop == prop)
      .map(|t| t.target())
      .or_else(|| self.pending.iter().find(|w| w.node == node && w.prop == prop).map(|w| w.to))
  }

  /// Whether any track or pending write runs for the node on one of `props`
  /// (the exiting-node liveness check).
  pub fn any_running(&self, node: u64, props: &[AnimProp]) -> bool {
    self.tracks.iter().any(|t| t.node == node && props.contains(&t.prop))
      || self.pending.iter().any(|w| w.node == node && props.contains(&w.prop))
  }

  /// Whether a track runs for the node on one of `props`: tracks only. A
  /// held write (a delay, a stagger) is not motion, the value sits still
  /// until its track starts (what decides whether the paint walk rounds:
  /// `RenderTree::unrounded`).
  pub fn any_track(&self, node: u64, props: &[AnimProp]) -> bool {
    self.tracks.iter().any(|t| t.node == node && props.contains(&t.prop))
  }

  /// Take the track list for an advance pass (tree.rs), leaving the clock in
  /// place. Returns the tracks and the longest stretch any of them has yet
  /// to cover up to the clock, banked time included - zero when every
  /// track is already at it (all started this very frame), so the pass can
  /// skip the walk.
  pub fn begin_advance(&mut self) -> (Vec<Track>, f64) {
    let now = self.now_ms;
    let dt = self.tracks.iter().map(|t| now - t.since_ms + t.owed_ms).fold(0.0, f64::max);
    (std::mem::take(&mut self.tracks), dt)
  }

  pub fn end_advance(&mut self, mut tracks: Vec<Track>) {
    // Writes from inside the advance (none today) would have pushed new
    // tracks; keep both.
    tracks.append(&mut self.tracks);
    self.tracks = tracks;
  }
}

impl Element {
  /// Current value of an animatable property on this element, `None` when
  /// the kind does not carry it (or carries it only in detached form and
  /// this element has a layout box, mirroring the detached-only rule of the
  /// property path). A `None` makes the write fall back to the normal
  /// (snapping) property path, which raises the proper error.
  pub fn anim_value(&self, prop: AnimProp) -> Option<AnimValue> {
    use AnimProp::*;
    let detached = !self.has_layout();
    if prop == Color {
      // A gradient (or a gradient taking over mid-track) never animates.
      let paint = self.kind.paint()?;
      if paint.gradient.is_some() {
        return None;
      }
      return Some(AnimValue::Color(paint.color));
    }
    if prop == Shadow {
      // Every shadow-casting kind; an unset shadow is the zero one.
      let shadow = match &self.kind {
        ElementKind::Rectangle(r) => r.shadow,
        ElementKind::Oval(o) => o.shadow,
        ElementKind::Path(p) => p.shadow,
        _ => return None,
      };
      return Some(AnimValue::Shadow(shadow.unwrap_or(ShadowState::NONE)));
    }
    if prop == Layout {
      // The slide lane reads the box the node is painted at; only a
      // laid-out node has a box to slide.
      return self.painted_box().map(AnimValue::Box);
    }
    let scalar = match (&self.kind, prop) {
      (ElementKind::View(v), X) => Some(v.translate.map(|t| t.x).unwrap_or(0.0)),
      (ElementKind::View(v), Y) => Some(v.translate.map(|t| t.y).unwrap_or(0.0)),
      (ElementKind::View(v), ScrollX) => Some(v.scroll.map(|s| s.x).unwrap_or(0.0)),
      (ElementKind::View(v), ScrollY) => Some(v.scroll.map(|s| s.y).unwrap_or(0.0)),
      (ElementKind::View(v), Opacity) => Some(v.opacity.unwrap_or(1.0)),
      // An unset origin is the box center, a fraction: neither has a pixel
      // value to animate from.
      (ElementKind::View(v), OriginX) => match v.origin_x {
        Some(OriginCoord::Px(px)) => Some(px),
        _ => None,
      },
      (ElementKind::View(v), OriginY) => match v.origin_y {
        Some(OriginCoord::Px(px)) => Some(px),
        _ => None,
      },
      (ElementKind::View(v), Perspective) => v.perspective,
      (ElementKind::View(v), ClipRadius) => match v.clip_radius {
        None => Some(0.0),
        Some([a, b, c, d]) if a == b && b == c && c == d => Some(a),
        Some(_) => None,
      },
      (ElementKind::Texture(t), Opacity) => Some(t.opacity.unwrap_or(1.0)),
      (ElementKind::Texture(t), SrcX) => Some(t.src_x.unwrap_or(0.0)),
      (ElementKind::Texture(t), SrcY) => Some(t.src_y.unwrap_or(0.0)),
      // Crop size defaults to the texture's own, unknowable here: animate
      // only from an explicit value.
      (ElementKind::Texture(t), SrcW) => t.src_w,
      (ElementKind::Texture(t), SrcH) => t.src_h,
      (ElementKind::Line(l), OnLength) => Some(l.on_length.unwrap_or(0.0)),
      (ElementKind::Line(l), OffLength) => Some(l.off_length.unwrap_or(0.0)),
      (ElementKind::Line(l), DashOffset) => Some(l.dash_offset.unwrap_or(0.0)),
      (ElementKind::Path(p), OnLength) => Some(p.on_length.unwrap_or(0.0)),
      (ElementKind::Path(p), OffLength) => Some(p.off_length.unwrap_or(0.0)),
      (ElementKind::Path(p), DashOffset) => Some(p.dash_offset.unwrap_or(0.0)),
      (ElementKind::Rectangle(r), OnLength) => Some(r.on_length.unwrap_or(0.0)),
      (ElementKind::Rectangle(r), OffLength) => Some(r.off_length.unwrap_or(0.0)),
      (ElementKind::Rectangle(r), DashOffset) => Some(r.dash_offset.unwrap_or(0.0)),
      (ElementKind::Oval(o), OnLength) => Some(o.on_length.unwrap_or(0.0)),
      (ElementKind::Oval(o), OffLength) => Some(o.off_length.unwrap_or(0.0)),
      (ElementKind::Oval(o), DashOffset) => Some(o.dash_offset.unwrap_or(0.0)),
      (ElementKind::View(v), Rotate) => Some(v.rotate.unwrap_or(0.0)),
      (ElementKind::View(v), RotateX) => Some(v.rotate_x.unwrap_or(0.0)),
      (ElementKind::View(v), RotateY) => Some(v.rotate_y.unwrap_or(0.0)),
      (ElementKind::View(v), Scale) => Some(v.scale.unwrap_or(1.0)),
      (ElementKind::View(v), ScaleX) => Some(v.scale_x.unwrap_or(1.0)),
      (ElementKind::View(v), ScaleY) => Some(v.scale_y.unwrap_or(1.0)),

      (ElementKind::Rectangle(r), X) if detached => Some(r.geometry.x.unwrap_or(0.0)),
      (ElementKind::Rectangle(r), Y) if detached => Some(r.geometry.y.unwrap_or(0.0)),
      // W/H default to the inherited box, unknowable here: animate only from
      // an explicit value.
      (ElementKind::Rectangle(r), W) if detached => r.geometry.w,
      (ElementKind::Rectangle(r), H) if detached => r.geometry.h,
      // Radius animates in its single-number form only: from an unset radius
      // (0) or four equal corners.
      (ElementKind::Rectangle(r), Radius) => match r.radius {
        None => Some(0.0),
        Some([a, b, c, d]) if a == b && b == c && c == d => Some(a),
        Some(_) => None,
      },
      (ElementKind::Texture(t), Radius) => match t.radius {
        None => Some(0.0),
        Some([a, b, c, d]) if a == b && b == c && c == d => Some(a),
        Some(_) => None,
      },
      (ElementKind::Shader(sh), Radius) => match sh.radius {
        None => Some(0.0),
        Some([a, b, c, d]) if a == b && b == c && c == d => Some(a),
        Some(_) => None,
      },

      (ElementKind::Oval(o), X) if detached => Some(o.geometry.x.unwrap_or(0.0)),
      (ElementKind::Oval(o), Y) if detached => Some(o.geometry.y.unwrap_or(0.0)),
      (ElementKind::Oval(o), W) if detached => o.geometry.w,
      (ElementKind::Oval(o), H) if detached => o.geometry.h,

      (ElementKind::Text(t), X) if detached => Some(t.x.unwrap_or(0.0)),
      (ElementKind::Text(t), Y) if detached => Some(t.y.unwrap_or(0.0)),

      (ElementKind::Texture(t), X) if detached => Some(t.geometry.x.unwrap_or(0.0)),
      (ElementKind::Texture(t), Y) if detached => Some(t.geometry.y.unwrap_or(0.0)),
      (ElementKind::Texture(t), W) if detached => t.geometry.w,
      (ElementKind::Texture(t), H) if detached => t.geometry.h,

      (ElementKind::Shader(sh), X) if detached => Some(sh.geometry.x.unwrap_or(0.0)),
      (ElementKind::Shader(sh), Y) if detached => Some(sh.geometry.y.unwrap_or(0.0)),
      (ElementKind::Shader(sh), W) if detached => sh.geometry.w,
      (ElementKind::Shader(sh), H) if detached => sh.geometry.h,

      (ElementKind::Path(p), X) if detached => Some(p.x.unwrap_or(0.0)),
      (ElementKind::Path(p), Y) if detached => Some(p.y.unwrap_or(0.0)),

      (ElementKind::Line(l), X1) if detached => Some(l.x1.unwrap_or(0.0)),
      (ElementKind::Line(l), Y1) if detached => Some(l.y1.unwrap_or(0.0)),
      // x2/y2 default to the inherited box size, unknowable here: animate
      // only from an explicit value.
      (ElementKind::Line(l), X2) if detached => l.x2,
      (ElementKind::Line(l), Y2) if detached => l.y2,

      (kind, StrokeWidth) if kind.has_stroke() => kind.paint().map(|p| p.stroke_width),

      _ => None,
    };
    scalar.map(AnimValue::Scalar)
  }

  /// Write an animatable property through its typed setter, returning the
  /// setter's damage. Must accept exactly the (kind, prop) pairs
  /// `anim_value` answers; anything else is a no-op (`Damage::None`).
  pub fn set_anim_value(&mut self, prop: AnimProp, value: AnimValue) -> Damage {
    use AnimProp::*;
    let detached = !self.has_layout();
    if let AnimValue::Color(c) = value {
      return match (prop, self.kind.paint_mut()) {
        (Color, Some(p)) => p.set_color(Some(c)),
        _ => Damage::None,
      };
    }
    if let AnimValue::Box(r) = value {
      return match (prop, &self.layout) {
        (Layout, Some(layout)) => {
          let was = self.frame_size(Size::zero());
          // Back on the solved box (a settle writes the target exactly)
          // the lane drops, so the node reads as not sliding.
          let at = (r != layout.solved_box()).then_some(r);
          self.lifecycle.slide.get_or_insert_with(Slide::default).at = at;
          // A size change redraws the node's own content (its fill, clip,
          // backdrop) and re-lays out its children, so its own recording
          // is stale; a move alone is a translate write's damage: the
          // parent's walk places the child, so only the parent's
          // recording goes stale. On a frozen node a size change is its
          // quad stretching over a picture of the old box, as when a
          // layout pass resizes it (LayoutContext::set_unrounded_layout):
          // the snapshot is stale, and the clear passes the node from its
          // parent.
          if self.frame_size(Size::zero()) == was {
            Damage::Compose
          } else if self.frozen() {
            self.mark_snapshot_stale();
            Damage::Compose
          } else {
            Damage::Paint
          }
        }
        _ => Damage::None,
      };
    }
    if let AnimValue::Shadow(s) = value {
      // A settle on the zero shadow clears the element's shadow instead of
      // leaving an invisible one behind. A path never carries spread (the
      // property path rejects it); a rect endpoint's spread reaching a path
      // through a shared declaration is dropped rather than painted wrong.
      let next = (!s.is_none()).then_some(s);
      return match (prop, &mut self.kind) {
        (Shadow, ElementKind::Rectangle(r)) => r.set_shadow(next),
        (Shadow, ElementKind::Oval(o)) => o.set_shadow(next),
        (Shadow, ElementKind::Path(p)) => p.set_shadow(next.map(|s| ShadowState { spread: 0.0, ..s })),
        _ => Damage::None,
      };
    }
    let AnimValue::Scalar(v) = value else {
      return Damage::None;
    };
    match (&mut self.kind, prop) {
      (ElementKind::View(view), X) => view.set_x(Some(v)),
      (ElementKind::View(view), Y) => view.set_y(Some(v)),
      (ElementKind::View(view), ScrollX) => view.set_scroll_x(Some(v)),
      (ElementKind::View(view), ScrollY) => view.set_scroll_y(Some(v)),
      (ElementKind::View(view), Opacity) => view.set_opacity(Some(v)),
      (ElementKind::View(view), OriginX) => view.set_origin_x(Some(OriginCoord::Px(v))),
      (ElementKind::View(view), OriginY) => view.set_origin_y(Some(OriginCoord::Px(v))),
      (ElementKind::View(view), Perspective) => view.set_perspective(Some(v)),
      (ElementKind::View(view), ClipRadius) => view.set_clip_radius(Some([v.max(0.0); 4])),
      (ElementKind::Texture(t), Opacity) => t.set_opacity(Some(v)),
      (ElementKind::Texture(t), SrcX) => t.set_src_x(Some(v)),
      (ElementKind::Texture(t), SrcY) => t.set_src_y(Some(v)),
      (ElementKind::Texture(t), SrcW) => t.set_src_w(Some(v)),
      (ElementKind::Texture(t), SrcH) => t.set_src_h(Some(v)),
      (ElementKind::Line(l), OnLength) => l.set_on_length(Some(v)),
      (ElementKind::Line(l), OffLength) => l.set_off_length(Some(v)),
      (ElementKind::Line(l), DashOffset) => l.set_dash_offset(Some(v)),
      (ElementKind::Path(p), OnLength) => p.set_on_length(Some(v)),
      (ElementKind::Path(p), OffLength) => p.set_off_length(Some(v)),
      (ElementKind::Path(p), DashOffset) => p.set_dash_offset(Some(v)),
      (ElementKind::Rectangle(r), OnLength) => r.set_on_length(Some(v)),
      (ElementKind::Rectangle(r), OffLength) => r.set_off_length(Some(v)),
      (ElementKind::Rectangle(r), DashOffset) => r.set_dash_offset(Some(v)),
      (ElementKind::Oval(o), OnLength) => o.set_on_length(Some(v)),
      (ElementKind::Oval(o), OffLength) => o.set_off_length(Some(v)),
      (ElementKind::Oval(o), DashOffset) => o.set_dash_offset(Some(v)),
      (ElementKind::View(view), Rotate) => view.set_rotate(Some(v)),
      (ElementKind::View(view), RotateX) => view.set_rotate_x(Some(v)),
      (ElementKind::View(view), RotateY) => view.set_rotate_y(Some(v)),
      (ElementKind::View(view), Scale) => view.set_scale(Some(v)),
      (ElementKind::View(view), ScaleX) => view.set_scale_x(Some(v)),
      (ElementKind::View(view), ScaleY) => view.set_scale_y(Some(v)),

      (ElementKind::Rectangle(r), X) if detached => r.set_x(Some(v)),
      (ElementKind::Rectangle(r), Y) if detached => r.set_y(Some(v)),
      (ElementKind::Rectangle(r), W) if detached => r.set_w(Some(v)),
      (ElementKind::Rectangle(r), H) if detached => r.set_h(Some(v)),
      (ElementKind::Rectangle(r), Radius) => r.set_radius(Some([v.max(0.0); 4])),
      (ElementKind::Texture(t), Radius) => t.set_radius(Some([v.max(0.0); 4])),
      (ElementKind::Shader(sh), Radius) => sh.set_radius(Some([v.max(0.0); 4])),

      (ElementKind::Oval(o), X) if detached => o.set_x(Some(v)),
      (ElementKind::Oval(o), Y) if detached => o.set_y(Some(v)),
      (ElementKind::Oval(o), W) if detached => o.set_w(Some(v)),
      (ElementKind::Oval(o), H) if detached => o.set_h(Some(v)),

      (ElementKind::Text(t), X) if detached => t.set_x(Some(v)),
      (ElementKind::Text(t), Y) if detached => t.set_y(Some(v)),

      (ElementKind::Texture(t), X) if detached => t.set_x(Some(v)),
      (ElementKind::Texture(t), Y) if detached => t.set_y(Some(v)),
      (ElementKind::Texture(t), W) if detached => t.set_w(Some(v)),
      (ElementKind::Texture(t), H) if detached => t.set_h(Some(v)),

      (ElementKind::Shader(sh), X) if detached => sh.set_x(Some(v)),
      (ElementKind::Shader(sh), Y) if detached => sh.set_y(Some(v)),
      (ElementKind::Shader(sh), W) if detached => sh.set_w(Some(v)),
      (ElementKind::Shader(sh), H) if detached => sh.set_h(Some(v)),

      (ElementKind::Path(p), X) if detached => p.set_x(Some(v)),
      (ElementKind::Path(p), Y) if detached => p.set_y(Some(v)),

      (ElementKind::Line(l), X1) if detached => l.set_x1(Some(v)),
      (ElementKind::Line(l), Y1) if detached => l.set_y1(Some(v)),
      (ElementKind::Line(l), X2) if detached => l.set_x2(Some(v)),
      (ElementKind::Line(l), Y2) if detached => l.set_y2(Some(v)),

      (kind, StrokeWidth) if kind.has_stroke() => match kind.paint_mut() {
        Some(p) => p.set_stroke_width(Some(v.max(0.0))),
        None => Damage::None,
      },

      _ => Damage::None,
    }
  }
}

#[cfg(test)]
pub(crate) fn test_oklab_roundtrip(c: Color) -> Color {
  oklab_to_color(color_to_oklab(c))
}

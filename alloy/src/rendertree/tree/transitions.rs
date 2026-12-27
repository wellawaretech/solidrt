//! Tree-side transition plumbing: starting enter/exit tracks against nodes,
//! the stagger ladder, the JS write interception, and the per-frame advance
//! that settles tracks and applies damage. The element-side state (configs,
//! tracks, property mapping) lives in `rendertree::transitions`; the node
//! map and damage application this drives live in the parent module.

use super::RenderTree;
use crate::motion::{check_time_scale, TrackStart};
use crate::rendertree::transitions::{AnimValue, PendingWrite};
use crate::rendertree::{AnimProp, Damage, ElementKind, Endpoint, Rect, Size, Slide, Vector};

/// What a sliding node has still to cover to its solved box: the offset of
/// its painted origin and the growth of its painted size, for the dev
/// tooling's dump.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlideRemaining {
  pub offset: Vector,
  pub growth: Vector,
}

// The properties whose running track moves a node's box, and so drops the
// rounding to the device grid for its subtree until the track settles
// (`RenderTree::unrounded`): the transform (on a detached kind `X` and `Y`
// are its own position) and the layout slide.
const MOTION_PROPS: [AnimProp; 12] = [
  AnimProp::X,
  AnimProp::Y,
  AnimProp::Scale,
  AnimProp::ScaleX,
  AnimProp::ScaleY,
  AnimProp::Rotate,
  AnimProp::RotateX,
  AnimProp::RotateY,
  AnimProp::OriginX,
  AnimProp::OriginY,
  AnimProp::Perspective,
  AnimProp::Layout,
];

// The properties whose running track the paint walk reads as motion: the
// box moving (`MOTION_PROPS`, the scale props among them: the raster
// density follows the end of a zoom) and the stroke width (not floored to
// device pixels). A frozen track is at rest for all three, so an element
// carrying one is repainted when its rate goes to 0 or leaves it.
const PAINT_MOTION_PROPS: [AnimProp; 13] = [
  AnimProp::X,
  AnimProp::Y,
  AnimProp::Scale,
  AnimProp::ScaleX,
  AnimProp::ScaleY,
  AnimProp::Rotate,
  AnimProp::RotateX,
  AnimProp::RotateY,
  AnimProp::OriginX,
  AnimProp::OriginY,
  AnimProp::Perspective,
  AnimProp::Layout,
  AnimProp::StrokeWidth,
];

/// The least scroll offset a shift leaves as a destination: the start of the
/// content.
const SCROLL_FLOOR: f32 = 0.0;

impl RenderTree {
  /// Mount-time enter animations: a per-property `from` in the node's
  /// transition declaration snaps the property to `from` and starts a track
  /// toward the value it mounted with (with the entry's delay honored - the
  /// element sits at `from` until the hold expires). Runs from
  /// `start_enters`, after the script work that attached the node
  /// (insert_node queues it) and before the paint: whatever the mount tick
  /// wrote after the insert - the config itself, the mounted values - has
  /// landed and snapped, and the node's first painted frame is at `from`. Fires
  /// on the node's first attach only; a move or reorder re-runs nothing. A
  /// property whose mounted value is unreadable (no explicit value, a
  /// gradient) skips its enter animation and simply shows the mounted
  /// state. A node detached again before its enter ran enters at its next
  /// attach; one already on its way out (attached under an exit root)
  /// spends its enter and leaves from its mounted state, so the enter pass
  /// never retargets an exit track back toward the mount.
  fn apply_enter_transitions(&mut self, node_id: u64) {
    let leaving = self.exit_root_of(node_id).is_some();
    let entries: Vec<(AnimProp, crate::rendertree::TransitionEntry)> = {
      let Some(el) = self.nodes.get_mut(&node_id) else { return };
      if el.lifecycle.entered || el.parent.is_none() {
        return;
      }
      el.lifecycle.entered = true;
      if leaving {
        return;
      }
      match &el.transitions {
        Some(t) => t.props.iter().filter(|(_, e)| e.from.is_some()).cloned().collect(),
        None => return,
      }
    };
    if entries.is_empty() {
      return;
    }
    // One stagger index per node, shared by all its entering properties, so
    // a multi-property enter moves as one item of the cascade.
    let stagger = self.stagger_delay_for(node_id, false);
    let now = self.transitions.now_ms;
    for (prop, entry) in entries {
      let Some(enter) = entry.from else { continue };
      let from = enter.value;
      let Some(target) = self.nodes.get(&node_id).and_then(|el| el.anim_value(prop)) else { continue };
      if from.kind() != target.kind() {
        continue;
      }
      let damage = self.nodes.get_mut(&node_id).map(|el| el.set_anim_value(prop, from)).unwrap_or(Damage::None);
      self.apply_damage(node_id, damage);
      let delay_ms = enter.delay_ms + stagger;
      if delay_ms > 0.0 {
        let write = PendingWrite {
          node: node_id,
          prop,
          to: target,
          spec: enter.spec,
          remaining_ms: delay_ms as f64,
          since_ms: now,
        };
        self.transitions.schedule(write);
      } else {
        self.transitions.retarget(node_id, prop, from, target, enter.spec, TrackStart::now(now));
      }
    }
  }

  /// The exit root that owns `node_id`'s removal, if any: the nearest
  /// ancestor-or-self marked `exiting`. Structure is membership - a node
  /// under an exit root leaves with it, whatever its own tracks do - so
  /// there is no per-member state to keep in step, and every event on the
  /// way out (a settle, a destroy, a second detach, a re-insert, an owed
  /// enter) finds its cascade through this climb.
  pub fn exit_root_of(&self, node_id: u64) -> Option<u64> {
    let mut cursor = Some(node_id);
    while let Some(id) = cursor {
      let el = self.nodes.get(&id)?;
      if el.lifecycle.exiting {
        return Some(id);
      }
      cursor = el.parent;
    }
    None
  }

  /// `root` and its descendants in tree order (pre-order, children order).
  /// `skip_nested_exits` leaves out any subtree under an exiting node other
  /// than `root` itself: a cascade of its own, already running.
  fn subtree(&self, root: u64, skip_nested_exits: bool) -> Vec<u64> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
      let Some(el) = self.nodes.get(&id) else { continue };
      if skip_nested_exits && id != root && el.lifecycle.exiting {
        continue;
      }
      out.push(id);
      stack.extend(el.children.iter().rev().copied());
    }
    out
  }

  /// Start the exit animation instead of detaching, when the removed
  /// subtree declares `exit` values and at least one has somewhere to move.
  /// Every node under `node_id` that declares exits starts them, in tree
  /// order so the stagger cascade mirrors the enter's, and `node_id`
  /// becomes the exit root: it stays linked, out of the layout flow and
  /// hit-test invisible with its subtree, until the last of those tracks
  /// settles (`advance_transitions` -> `finish_exit`). Returns whether the
  /// node is now exiting (still linked). A subtree whose exit values all
  /// already hold (or are unreadable) detaches instantly - an exit that
  /// animates nothing must not defer the removal - and so does one the
  /// paint walk never entered (attached and removed ahead of a paint, or
  /// only ever out of sight): nothing of it was shown, so there is nothing
  /// to animate away.
  ///
  /// A second removal reaching a cascade in flight (the node is under an
  /// exit root already) starts nothing and keeps the node where it is: the
  /// root's free takes it. A nested root already exiting keeps its own
  /// cascade, skipped by the walk; the outer gate waits for it all the same.
  pub(super) fn begin_exit(&mut self, parent_id: u64, node_id: u64) -> bool {
    match self.nodes.get(&node_id) {
      Some(el) if el.parent == Some(parent_id) => {}
      _ => return false,
    }
    if self.exit_root_of(node_id).is_some() {
      if let Some(el) = self.nodes.get_mut(&node_id) {
        el.lifecycle.removed = !el.lifecycle.exiting;
      }
      return true;
    }
    let mut started = false;
    for id in self.subtree(node_id, true) {
      started |= self.start_exit_tracks(id);
    }
    if started {
      if let Some(el) = self.nodes.get_mut(&node_id) {
        el.lifecycle.exiting = true;
      }
      // Leaving: the subtree's own declarations stop counting, it runs at
      // the rate of the parent it leaves from.
      self.update_rates(node_id, true);
      self.pop_from_layout(parent_id, node_id);
    }
    started
  }

  /// One node's share of a cascade: a track (or a held write, with the
  /// exit's delay plus the stagger slot) per declared `exit` value that
  /// has somewhere to move, on a node that was shown. Returns whether
  /// anything started.
  fn start_exit_tracks(&mut self, node_id: u64) -> bool {
    let entries: Vec<(AnimProp, crate::rendertree::TransitionEntry)> = match self.nodes.get(&node_id) {
      Some(el) if !el.lifecycle.painted.get() => return false,
      Some(el) => match &el.transitions {
        Some(t) => t.props.iter().filter(|(_, e)| e.exit.is_some()).cloned().collect(),
        None => return false,
      },
      None => return false,
    };
    if entries.is_empty() {
      return false;
    }
    // One stagger index per node, shared by all its exiting properties.
    let stagger = self.stagger_delay_for(node_id, true);
    let now = self.transitions.now_ms;
    let mut started = false;
    for (prop, entry) in entries {
      let Some(exit) = entry.exit else { continue };
      let to = exit.value;
      let Some(current) = self.nodes.get(&node_id).and_then(|el| el.anim_value(prop)) else { continue };
      if current.kind() != to.kind() {
        continue;
      }
      let delay_ms = exit.delay_ms + stagger;
      if delay_ms > 0.0 {
        let write =
          PendingWrite { node: node_id, prop, to, spec: exit.spec, remaining_ms: delay_ms as f64, since_ms: now };
        self.transitions.schedule(write);
        started = true;
      } else {
        started |= self.transitions.retarget(node_id, prop, current, to, exit.spec, TrackStart::now(now));
      }
    }
    started
  }

  /// The properties of a node's transition declaration that carry an `exit`
  /// value - the set whose tracks gate its exit root's free.
  fn exit_props(&self, node_id: u64) -> Vec<AnimProp> {
    self
      .nodes
      .get(&node_id)
      .and_then(|el| el.transitions.as_ref())
      .map(|t| t.props.iter().filter(|(_, e)| e.exit.is_some()).map(|(p, _)| *p).collect())
      .unwrap_or_default()
  }

  /// The exit root's liveness gate: whether any declared exit under `root`
  /// still runs. The walk includes nested roots, so an outer removal waits
  /// for an inner cascade already in flight instead of cutting it short.
  fn subtree_exit_running(&self, root: u64) -> bool {
    self.subtree(root, false).into_iter().any(|id| self.transitions.any_running(id, &self.exit_props(id)))
  }

  /// A re-insert reached a node on its way out: the removal turned out to
  /// be a move. Drops the exit tracks under the node (it holds its current
  /// values; later writes take over as usual) and clears its root marks. A
  /// nested root exiting on its own keeps its cascade. A descendant the
  /// renderer already destroyed while the cascade ran (`doomed` under a
  /// root) has no proxy left to move, so it is freed here instead of
  /// travelling with the subtree, and one it removed but kept is unlinked
  /// (`release_removed`). A member moved out of a root leaves the root's
  /// gate to the next advance, which frees the root if that was its last
  /// running exit. Returns whether the node was on its way out.
  pub(super) fn abandon_exit(&mut self, node_id: u64) -> bool {
    let Some(root) = self.exit_root_of(node_id) else { return false };
    let members = self.subtree(node_id, true);
    for &id in &members {
      let props = self.exit_props(id);
      self.transitions.cancel_props(id, &props);
    }
    if let Some(el) = self.nodes.get_mut(&node_id) {
      el.lifecycle.exiting = false;
      el.lifecycle.doomed = false;
      el.lifecycle.removed = false;
    }
    self.release_removed(node_id, true);
    if root != node_id {
      self.transitions.exit_checks.push(root);
    }
    true
  }

  /// The cascade under `root` resolved (its settle, or the abandon of a
  /// root that turned out to be a move): the members the renderer removed
  /// or destroyed during it stop riding along. A destroyed one is freed; a
  /// removed one that is still kept is unlinked from its parent and left
  /// for its own destroy or a re-insert, so neither a free of the root nor
  /// its return to the tree takes it along. `skip_nested` leaves a nested
  /// cascade (an abandon's) to resolve on its own.
  fn release_removed(&mut self, root: u64, skip_nested: bool) {
    for id in self.subtree(root, skip_nested) {
      if id == root {
        continue;
      }
      // A member an earlier free in this walk took is gone already.
      let Some(el) = self.nodes.get_mut(&id) else { continue };
      if !(el.lifecycle.removed || el.lifecycle.doomed) {
        continue;
      }
      let doomed = el.lifecycle.doomed;
      el.lifecycle.removed = false;
      el.lifecycle.doomed = false;
      let parent = el.parent;
      // Unlinked from the old parent either way. A destroyed member is freed
      // here and now: its destroy already came, and the member may still sit
      // under an outer cascade, whose gate destroy_node would wrongly defer
      // it to again.
      let mut unseen = false;
      if let Some(parent_id) = parent {
        if self.nodes.contains_key(&parent_id) {
          unseen = self.detach_node_now(parent_id, id, true);
        }
      }
      if doomed {
        self.delete_recursive(id);
        if !unseen {
          self.bump_revision();
        }
      }
    }
  }

  /// A free reached `node_id`, a node the renderer removed that lingers for
  /// an exit, before its own destroy: it leaves the freed subtree instead,
  /// unlinked (the caller is freeing its parent) with its exit dropped,
  /// since nothing it is linked to paints any more. Its own cascade's
  /// members resolve now, as at a settle. A nested exit root under it keeps
  /// its own cascade and finishes on its own (unseen), as at an abandon.
  pub(super) fn let_go(&mut self, node_id: u64) {
    for id in self.subtree(node_id, true) {
      let props = self.exit_props(id);
      self.transitions.cancel_props(id, &props);
    }
    if let Some(el) = self.nodes.get_mut(&node_id) {
      el.lifecycle.exiting = false;
      el.lifecycle.removed = false;
      el.parent = None;
    }
    self.update_rates(node_id, true);
    self.release_removed(node_id, true);
  }

  /// The last exit track under an exit root settled: complete the removal
  /// that was deferred at detach - unlink, and free the subtree if the
  /// deferred destroy already ran (the renderer's sweep found the node
  /// exiting). Returns the exit root the node was nested in, if any: its
  /// gate may have just emptied and wants the same check.
  fn finish_exit(&mut self, node_id: u64) -> Option<u64> {
    for id in self.subtree(node_id, false) {
      self.transitions.cancel_node(id);
    }
    let el = self.nodes.get_mut(&node_id)?;
    el.lifecycle.exiting = false;
    let doomed = el.lifecycle.doomed;
    let parent = el.parent;
    self.release_removed(node_id, false);
    let outer = parent.and_then(|p| self.exit_root_of(p));
    // An exit under a frozen node shows nothing (its unlink's walk stopped
    // there), and neither does freeing it.
    let mut unseen = false;
    if let Some(parent_id) = parent {
      if self.nodes.contains_key(&parent_id) {
        unseen = self.detach_node_now(parent_id, node_id, true);
      }
    }
    if doomed {
      self.delete_recursive(node_id);
      if !unseen {
        self.bump_revision();
      }
    }
    outer
  }

  /// Declare (or with None clear) the element's time scale: the rate the
  /// native motion of its subtree runs at - transitions with their delays,
  /// enters, exits, stagger slots and layout slides. 0 freezes, 1 is app
  /// time, other values are slow or fast motion. The nearest declaring
  /// ancestor wins, never a product: a child declaring 1 keeps running in
  /// a frozen parent, and an element's own tracks follow its own
  /// declaration. A removed subtree ignores its own declarations and
  /// leaves at its live parent's rate. The new rate governs from the
  /// current stamp: the motion up to it ran at the old one
  /// (`Transitions::rebase`). A frozen track is no frame demand; the caller
  /// requests the frame that resumes one. Returns whether the element's
  /// rate changed. Errs for an unknown node, and for a negative or
  /// non-finite scale (`check_time_scale`) with nothing stored.
  pub fn set_time_scale(&mut self, id: u64, scale: Option<f64>) -> Result<bool, String> {
    self.known(id)?;
    if let Some(scale) = scale {
      check_time_scale(scale)?;
    }
    self.node_mut(id).time_scale = scale;
    Ok(self.update_rates(id, false))
  }

  /// The rate the element's motion runs at (see `set_time_scale`): its own
  /// declaration, else the nearest declaring ancestor's, else 1. None for a
  /// node the tree does not hold.
  pub fn time_rate(&self, id: u64) -> Option<f64> {
    self.nodes.get(&id).map(|el| el.rate)
  }

  /// The rule for one element's rate, given its parent's: its own
  /// declaration, unless it is in a removed subtree (under an exit root,
  /// itself included), where only the live parent counts. The climb to
  /// find the exit root runs for a declaring element only.
  fn rate_for(&self, id: u64, parent_rate: f64) -> f64 {
    match self.nodes.get(&id).and_then(|el| el.time_scale) {
      Some(scale) if self.exit_root_of(id).is_none() => scale,
      _ => parent_rate,
    }
  }

  /// Recompute `id`'s rate from its declaration and its parent, and carry
  /// it down: an eager propagation, so a track reads its rate in O(1) and
  /// no frame of motion leaks after a pause. Called where an input
  /// changes: a declaration, a parent change, a subtree starting or
  /// ending its way out. `force` walks the whole subtree, for the changes
  /// that flip whether its declarations count (leaving): a descendant's
  /// rate may change where `id`'s does not. Otherwise the walk stops where
  /// a rate holds, so a reorder or a move under a parent at the same rate
  /// costs one compare. Every element whose rate moved has its motion
  /// rebased at the current stamp, and one that froze or resumed with
  /// motion running is repainted: the paint walk reads a frozen track as
  /// at rest (rounding, stroke floor, raster density). Returns whether
  /// `id`'s rate changed.
  pub(super) fn update_rates(&mut self, id: u64, force: bool) -> bool {
    let Some(el) = self.nodes.get(&id) else { return false };
    let parent_rate = el.parent.and_then(|p| self.nodes.get(&p)).map_or(1.0, |p| p.rate);
    if !force && self.rate_for(id, parent_rate) == el.rate {
      return false;
    }
    let mut changed: super::NodeMap<f64> = super::NodeMap::default();
    let mut stack = vec![(id, parent_rate)];
    while let Some((node, parent_rate)) = stack.pop() {
      let rate = self.rate_for(node, parent_rate);
      let Some(el) = self.nodes.get_mut(&node) else { continue };
      if el.rate != rate {
        changed.insert(node, el.rate);
        el.rate = rate;
      } else if !force {
        continue;
      }
      stack.extend(el.children.iter().map(|&child| (child, rate)));
    }
    if changed.is_empty() {
      return false;
    }
    let own = changed.contains_key(&id);
    self.transitions.rebase(&changed);
    for (&node, &old) in &changed {
      let rate = self.nodes.get(&node).map_or(old, |el| el.rate);
      if (old == 0.0) != (rate == 0.0) && self.transitions.any_track(node, &PAINT_MOTION_PROPS) {
        self.apply_damage(node, Damage::Paint);
      }
    }
    own
  }

  /// Stamp the animation clock: the app-timeline time (ms) of the frame
  /// about to run, set by the embedder before the frame's script work so
  /// writes (track starts) and the advance agree on time. The paced clock's
  /// pause/scale/step semantics ride in through this value. The first
  /// stamp starts the clock (Transitions::set_now).
  pub fn set_transition_now(&mut self, now_ms: f64) {
    self.transitions.set_now(now_ms);
  }

  /// The extra delay a stagger group imposes on this node's lifecycle event
  /// (enter when `exit` is false, exit when true): `index * stagger_ms` under
  /// the nearest ancestor declaring `stagger`, zero without one. Counting is
  /// per group per frame, in occurrence order.
  fn stagger_delay_for(&mut self, node_id: u64, exit: bool) -> f32 {
    let mut cursor = self.nodes.get(&node_id).and_then(|el| el.parent);
    while let Some(id) = cursor {
      let Some(el) = self.nodes.get(&id) else { break };
      if let Some(stagger_ms) = el.transitions.as_ref().and_then(|t| t.stagger_ms) {
        return self.transitions.stagger_index(id, exit) as f32 * stagger_ms;
      }
      cursor = el.parent;
    }
    0.0
  }

  /// A property write arriving for an animatable property: consume it as a
  /// transition target when this element declares a transition covering the
  /// property, or fall back to the normal (snapping) write path.
  ///
  /// `value` is the numeric target; `None` (a null reset, a non-numeric
  /// value) never animates. Returns true when the write was consumed (a
  /// track now runs, a delayed write is held, or the target already holds);
  /// false means the caller must perform the normal write, and any running
  /// track or held write for the pair has been cancelled so it cannot
  /// overwrite the snap on the next frame.
  ///
  /// Initial values never animate: a write to a node the paint walk has not
  /// entered yet (detached, or attached but not painted since) snaps, so an
  /// element's first painted state is what it holds then and never a fade
  /// from the kind's defaults. The attach check alone is not enough: JSX
  /// inserts a template's children into their parent before the effect that
  /// writes their props runs, so a child's mount-time writes land on an
  /// attached node. The one thing that animates before the first paint is
  /// an explicit enter animation (`from`, see `apply_enter_transitions`),
  /// started after the mount tick's writes have snapped (`start_enters`): a
  /// write that reaches the node between an enter the advance started and
  /// the paint (a transition-end or a post-layout handler's) retargets the
  /// track instead of snapping it away.
  ///
  /// A write of the value the property is already on its way to changes
  /// nothing (`Transitions::already_headed`): a tween does not start again and a
  /// held write is not held longer. The rule is a write's only: an enter,
  /// an exit and a layout slide start the motion they declare.
  pub fn transition_write(&mut self, id: u64, prop: AnimProp, value: Option<AnimValue>) -> bool {
    let animate = value.and_then(|to| {
      let el = self.nodes.get(&id)?;
      if el.parent.is_none() || (!el.lifecycle.painted.get() && !self.transitions.any_running(id, &[prop])) {
        return None;
      }
      let entry = el.transitions.as_ref()?.entry_for(prop)?;
      let current = el.anim_value(prop)?;
      // A kind mismatch (a scalar arriving for the color prop or vice
      // versa) is not animatable; the normal path sorts it out.
      if current.kind() != to.kind() {
        return None;
      }
      Some((current, to, entry))
    });
    match animate {
      Some((_, to, _)) if self.transitions.already_headed(id, prop, to) => true,
      Some((current, to, entry)) => {
        let now = self.transitions.now_ms;
        if entry.delay_ms > 0.0 {
          let write =
            PendingWrite { node: id, prop, to, spec: entry.spec, remaining_ms: entry.delay_ms as f64, since_ms: now };
          self.transitions.schedule(write);
        } else {
          // Last write wins: an immediate write supersedes a held one (the
          // config may have changed since the hold was scheduled).
          self.transitions.unschedule(id, prop);
          self.transitions.retarget(id, prop, current, to, entry.spec, TrackStart::now(now));
        }
        true
      }
      None => {
        self.transitions.cancel(id, prop);
        false
      }
    }
  }

  /// Move a view's scroll offset by `delta` together with whatever moves
  /// it: for a correction when content ahead of the viewport changed size.
  /// The painted offset moves now; a running track keeps its elapsed time
  /// and velocity and its destination moves along, as does the value of a
  /// held write (`Transitions::shift`). A destination stops at the start of
  /// the content; so does the offset of a view at rest, which is its own
  /// destination. Returns the new destination, the value a property write
  /// repeats to leave the motion alone. None for an id that is not in the
  /// tree or not a view.
  pub fn shift_scroll(&mut self, id: u64, delta: Vector) -> Option<Vector> {
    let at = self.scroll_offset(id)?;
    let x = self.shift_scroll_axis(id, AnimProp::ScrollX, at.x, delta.x);
    let y = self.shift_scroll_axis(id, AnimProp::ScrollY, at.y, delta.y);
    Some(Vector::new(x, y))
  }

  fn shift_scroll_axis(&mut self, id: u64, prop: AnimProp, at: f32, delta: f32) -> f32 {
    if delta == 0.0 {
      return self.transitions.destination(id, prop).unwrap_or(at);
    }
    let moving = self.transitions.any_track(id, &[prop]);
    let destination = self.transitions.shift(id, prop, delta, SCROLL_FLOOR);
    let next = if moving { at + delta } else { (at + delta).max(SCROLL_FLOOR) };
    if next != at {
      self.edit(id, |el| el.set_anim_value(prop, AnimValue::Scalar(next)));
    }
    destination.unwrap_or(next)
  }

  /// Note that a layout pass moved or resized a node declaring a `layout`
  /// transition: the box it had (None for the empty box) is what
  /// `start_layout_slides` slides it from.
  pub(crate) fn note_reflow(&mut self, id: u64, old: Option<Rect>) {
    self.reflowed.push((id, old));
  }

  /// Layout slides (okf/done/transition-layout-animations.md,
  /// okf/done/transition-layout-size.md): after a layout pass, every
  /// declaring node the pass moved or resized slides from the box it was
  /// painted at to its new solved box. The slide lane is the painted box
  /// itself, so a reflow mid-slide is the ordinary retarget (a spring keeps
  /// position and velocity, a tween restarts from the painted box), and the
  /// paint that follows this pass draws the node where it was (`Slide::at`
  /// snapped, the enter pass's snap-to-from) with motion starting at the
  /// next advance. Nothing slides from nowhere: a node's first layout, a
  /// reparent (the old box is in another parent's frame), a node not yet
  /// painted and a hidden box on either side (the pass says which,
  /// `LayoutData::laid_out`) all snap and anchor the node where it now is.
  /// A node whose size is in flight joins `resizing`, so its children are
  /// laid out against the painted box (layout/context.rs
  /// animated_layouts). Runs from `layout_phase`, which the frame builder
  /// and the paint phase both call: a post-layout hook that reflows again
  /// is picked up, and an unchanged second run has nothing to drain.
  pub(crate) fn start_layout_slides(&mut self) {
    if self.reflowed.is_empty() {
      return;
    }
    let reflowed = std::mem::take(&mut self.reflowed);
    let now = self.transitions.now_ms;
    for (id, old) in reflowed {
      let Some(el) = self.nodes.get_mut(&id) else { continue };
      let Some(entry) = el.transitions.as_ref().and_then(|t| t.layout) else { continue };
      let Some(layout) = el.layout.as_ref() else { continue };
      let placed = layout.laid_out;
      let to = layout.solved_box();
      let parent = el.parent;
      let painted = el.lifecycle.painted.get();
      let slide = el.lifecycle.slide.get_or_insert_with(Slide::default);
      let anchored = parent.is_some() && slide.under == parent;
      slide.under = parent;
      let from = match old {
        Some(old) if anchored && painted && placed => slide.at.unwrap_or(old),
        _ => {
          let was_resizing = slide.at.is_some_and(|at| at.size != to.size);
          slide.at = None;
          self.transitions.cancel(id, AnimProp::Layout);
          if was_resizing {
            self.resizing.insert(id, None);
          }
          continue;
        }
      };
      slide.at = Some(from);
      if from.size != to.size {
        self.resizing.insert(id, None);
      }
      let running = if entry.delay_ms > 0.0 {
        let write = PendingWrite {
          node: id,
          prop: AnimProp::Layout,
          to: AnimValue::Box(to),
          spec: entry.spec,
          remaining_ms: entry.delay_ms as f64,
          since_ms: now,
        };
        self.transitions.schedule(write);
        true
      } else {
        self.transitions.unschedule(id, AnimProp::Layout);
        let start = TrackStart::now(now);
        self.transitions.retarget(id, AnimProp::Layout, AnimValue::Box(from), AnimValue::Box(to), entry.spec, start)
      };
      if !running {
        // Nowhere to move (the painted box is the new box): on it.
        slide.at = None;
      }
    }
  }

  /// Keeps a node's slide state in step with its declaration, after every
  /// edit: declaring `layout` anchors the node under its current parent, so
  /// its next reflow slides; clearing it drops the state and any running
  /// slide, so the node snaps to its solved box and no stale track can
  /// write it again.
  pub(super) fn reconcile_slide(&mut self, node_id: u64) {
    let Some(el) = self.nodes.get_mut(&node_id) else { return };
    let declares = el.transitions.as_ref().is_some_and(|t| t.layout.is_some());
    match (declares, el.lifecycle.slide.is_some()) {
      (true, false) => el.lifecycle.slide = Some(Slide { under: el.parent, at: None }),
      (false, true) => {
        let resized = el
          .lifecycle
          .slide
          .and_then(|s| s.at)
          .is_some_and(|at| at.size != el.layout.as_ref().map(|l| l.size()).unwrap_or(at.size));
        el.lifecycle.slide = None;
        self.transitions.cancel(node_id, AnimProp::Layout);
        // Its children were laid out against the painted box; one run at
        // the solved size puts them back.
        if resized {
          self.resizing.insert(node_id, None);
        }
      }
      _ => {}
    }
  }

  /// Drop a node's running slide, keeping its declaration and anchor: the
  /// node snaps to its solved box. For the nodes a resizing ancestor's
  /// animated sub-layout places - the ancestor's motion carries them, and a
  /// slide of their own would fight the box that layout just wrote.
  pub(crate) fn drop_slide(&mut self, node_id: u64) {
    let Some(el) = self.nodes.get_mut(&node_id) else { return };
    let Some(slide) = el.lifecycle.slide.as_mut() else { return };
    if slide.at.take().is_some() {
      self.transitions.cancel(node_id, AnimProp::Layout);
    }
  }

  /// The nodes whose children need a layout against their painted box (see
  /// `resizing`), with the size the last run used; taken, so the caller
  /// re-adds the ones still in flight through `keep_resizing`.
  pub(crate) fn take_resizing(&mut self) -> super::NodeMap<Option<Size>> {
    std::mem::take(&mut self.resizing)
  }

  pub(crate) fn keep_resizing(&mut self, node_id: u64, laid_out_against: Size) {
    self.resizing.insert(node_id, Some(laid_out_against));
  }

  /// Whether the paint walk leaves this node and its subtree off the device
  /// grid (grid.rs): the node declares `pixelSnap={false}`, or a running
  /// track moves its box (`MOTION_PROPS`). Motion is a fact of the
  /// transition engine, not an observation of the value: a value written
  /// directly has no track and stays rounded, and so does a write held by
  /// a delay.
  pub fn unrounded(&self, node_id: u64) -> bool {
    let Some(el) = self.nodes.get(&node_id) else { return false };
    el.pixel_snap_off || (el.rate > 0.0 && self.transitions.any_track(node_id, &MOTION_PROPS))
  }

  /// Whether a running track moves the node's stroke width: tracks only, a
  /// held write is not motion and the value sits still until its track
  /// starts. A rect's stroke is not floored to device pixels while its width
  /// moves (okf/done/border-width-device-pixels.md); the settling tick
  /// writes the end value, so that frame is floored again. A frozen track
  /// (`timeScale` 0) is at rest, as a held write is.
  pub fn stroke_width_moving(&self, node_id: u64) -> bool {
    self.nodes.get(&node_id).is_some_and(|el| el.rate > 0.0)
      && self.transitions.any_track(node_id, &[AnimProp::StrokeWidth])
  }

  /// Where a view's own scale is headed: the end of a running transition
  /// on its scale props (the longer axis of `scale` times `scaleX`/`scaleY`,
  /// as the grid measures scale)
  /// relative to the value it holds now; 1 with no scale transition
  /// running, for a frozen view (it rests where it is: `timeScale` 0), or
  /// for a node that is no view. What the paint walk carries down the
  /// chain so a text or a snapshot below rasters for the end of a zoom at
  /// once (text::raster_density).
  pub fn scale_transition_factor(&self, node_id: u64) -> f32 {
    let Some(el) = self.nodes.get(&node_id) else { return 1.0 };
    let ElementKind::View(view) = &el.kind else { return 1.0 };
    if el.rate == 0.0 {
      return 1.0;
    }
    let scalar = |value: Option<AnimValue>| match value {
      Some(AnimValue::Scalar(s)) => Some(s),
      _ => None,
    };
    // The effective axis is the uniform factor times the per-axis one, each
    // the end of its running track, else the value held now.
    let uniform = scalar(self.transitions.target(node_id, AnimProp::Scale));
    let target_x = scalar(self.transitions.target(node_id, AnimProp::ScaleX));
    let target_y = scalar(self.transitions.target(node_id, AnimProp::ScaleY));
    if uniform.is_none() && target_x.is_none() && target_y.is_none() {
      return 1.0;
    }
    let (cur_s, cur_x, cur_y) = (view.scale.unwrap_or(1.0), view.scale_x.unwrap_or(1.0), view.scale_y.unwrap_or(1.0));
    let now = (cur_s * cur_x).abs().max((cur_s * cur_y).abs());
    let then_s = uniform.unwrap_or(cur_s);
    let then = (then_s * target_x.unwrap_or(cur_x)).abs().max((then_s * target_y.unwrap_or(cur_y)).abs());
    if now > 0.0 && then.is_finite() && then > 0.0 {
      then / now
    } else {
      1.0
    }
  }

  /// The exit endpoints in force on a node on its way out - for each
  /// property of its declaration with an `exit`, that endpoint - the motion
  /// the dev tooling names per node of a cascade. Empty for a node not
  /// under an exit root.
  pub fn exit_motions(&self, node_id: u64) -> Vec<(AnimProp, Endpoint)> {
    if self.exit_root_of(node_id).is_none() {
      return Vec::new();
    }
    self
      .nodes
      .get(&node_id)
      .and_then(|el| el.transitions.as_ref())
      .map(|t| t.props.iter().filter_map(|(prop, entry)| entry.exit.map(|exit| (*prop, exit))).collect())
      .unwrap_or_default()
  }

  /// What a sliding node has still to cover, solved minus painted box, for
  /// the dev tooling's dump; None when it sits on its box.
  pub fn slide_remaining(&self, node_id: u64) -> Option<SlideRemaining> {
    let el = self.nodes.get(&node_id)?;
    let at = el.lifecycle.slide?.at?;
    let solved = el.layout.as_ref()?.solved_box();
    Some(SlideRemaining {
      offset: solved.origin - at.origin,
      growth: Vector::new(solved.size.width - at.size.width, solved.size.height - at.size.height),
    })
  }

  /// Settled (node, prop) pairs since the last drain, for the embedder's
  /// onTransitionEnd dispatch. Natural settles only; cancelled or
  /// destroyed-node tracks never report.
  pub fn take_settled_transitions(&mut self) -> Vec<(u64, AnimProp)> {
    std::mem::take(&mut self.transitions.settled)
  }

  /// Start the enter animations of the nodes attached since the last call.
  /// The advance calls it, and so does the paint pass ahead of its layout:
  /// script work between the two (a transition-end or a post-layout handler)
  /// attaches nodes as well, and a node enters in the first frame that paints
  /// it, wherever in the frame it was attached. Both calls stamp their tracks
  /// with the frame's clock, so the nodes of one frame share one stagger
  /// cascade.
  pub(crate) fn start_enters(&mut self) {
    for node_id in std::mem::take(&mut self.transitions.entering) {
      self.apply_enter_transitions(node_id);
    }
  }

  /// Advance every running track to the stamped animation clock, writing the
  /// interpolated values through the typed setters (damage applies as for
  /// any property write) and dropping settled tracks and tracks whose node
  /// is gone. Each track steps at its element's rate; a frozen one moves its
  /// stamp and writes nothing. Returns whether any track or held write is
  /// still running on an element that is not frozen - the embedder's signal
  /// to keep requesting frames. A repeated call at an unchanged clock (the
  /// paused path) writes nothing.
  pub fn advance_transitions(&mut self) -> bool {
    // Nodes attached since the last advance start their enter animations
    // first, so a `from` snap never shows and its track advances below.
    self.start_enters();
    // Exit roots whose gate may have emptied this pass; each is checked
    // (and freed when the gate is empty) after the advance. A member moved
    // out mid-cascade queued its root ahead of time (abandon_exit).
    let mut exit_checks: Vec<u64> = std::mem::take(&mut self.transitions.exit_checks);
    if self.transitions.is_empty() && exit_checks.is_empty() {
      return false;
    }
    let now = self.transitions.now_ms;
    // Delayed writes whose hold expired apply now, exactly as a JS write
    // this frame would: retarget from the property's present value. State
    // may have shifted during the hold (a gradient took over, the node
    // died); a write that no longer applies is dropped silently.
    // A due write whose slot the frame overshot starts its track that far
    // in, banked on the track (`owed_ms`): the pass below writes that
    // value even though the track is at this very stamp, frozen or not.
    let nodes = &self.nodes;
    let due = self.transitions.take_due(now, &|id| nodes.get(&id).map(|el| el.rate));
    for (w, lead_ms) in due {
      let current = self.nodes.get(&w.node).and_then(|el| el.anim_value(w.prop));
      let mut running = false;
      if let Some(current) = current {
        if current.kind() == w.to.kind() {
          let start = TrackStart { since_ms: now, lead_ms };
          running = self.transitions.retarget(w.node, w.prop, current, w.to, w.spec, start);
        }
      }
      // A due exit write that starts no track (value already there, state
      // shifted) may have been the last thing keeping its root around.
      if !running {
        if let Some(root) = self.exit_root_of(w.node) {
          exit_checks.push(root);
        }
      }
    }
    let (mut tracks, dt) = self.transitions.begin_advance();
    // Every track started at this very clock with nothing banked: nothing
    // can move yet, and the pass stays active for the next frame.
    if dt <= 0.0 && !tracks.is_empty() && exit_checks.is_empty() {
      self.transitions.end_advance(tracks);
      return self.demand();
    }
    let mut damages: Vec<(u64, Damage)> = Vec::with_capacity(tracks.len());
    // A layout slide that changed a painted size this frame, the settle
    // included: the next layout pass lays the node's children out against
    // the new box, so it dirties layout like a Layout write, also where its
    // paint walk stops at a frozen node and moves no revision of its own
    // (RenderTree::settle_walk).
    let mut resized = false;
    tracks.retain_mut(|t| {
      let Some(rate) = self.nodes.get(&t.node).map(|el| el.rate) else { return false };
      // Frozen: the track waits where it is, unwritten.
      let Some((value, settled)) = t.advance(now, rate) else { return true };
      let damage = match self.nodes.get_mut(&t.node) {
        Some(el) => {
          let was = el.painted_size();
          let damage = el.set_anim_value(t.prop, value);
          resized |= t.prop == AnimProp::Layout && el.painted_size() != was;
          damage
        }
        None => Damage::None,
      };
      damages.push((t.node, damage));
      // A painted size off the solved one needs the children laid out
      // against it this frame (layout/context.rs animated_layouts); the
      // settle's run at the solved size is owed by the frame before.
      if t.prop == AnimProp::Layout {
        let resizing = self.nodes.get(&t.node).is_some_and(|el| {
          el.lifecycle
            .slide
            .and_then(|s| s.at)
            .is_some_and(|at| el.layout.as_ref().is_some_and(|l| at.size != l.size()))
        });
        if resizing {
          self.resizing.insert(t.node, None);
        }
      }
      if settled {
        // Anything under an exit root settles into the root's free, not
        // into onTransitionEnd: the components that could observe the
        // event are already disposed.
        match self.exit_root_of(t.node) {
          Some(root) => exit_checks.push(root),
          None => self.transitions.settled.push((t.node, t.prop)),
        }
      }
      !settled
    });
    self.apply_damage_batch(&damages);
    if resized {
      self.bump_revision();
    }
    self.transitions.end_advance(tracks);
    exit_checks.sort_unstable();
    exit_checks.dedup();
    // A worklist: an inner root finishing may empty the gate of the root it
    // was nested in, which then frees in the same pass.
    while let Some(root) = exit_checks.pop() {
      let exiting = self.nodes.get(&root).map(|el| el.lifecycle.exiting).unwrap_or(false);
      if exiting && !self.subtree_exit_running(root) {
        if let Some(outer) = self.finish_exit(root) {
          exit_checks.push(outer);
        }
      }
    }
    self.demand()
  }

  /// Whether a track or held write runs on an element that is not frozen:
  /// the frame demand (`Transitions::demand`).
  fn demand(&self) -> bool {
    self.transitions.demand(&|id| self.nodes.get(&id).map(|el| el.rate))
  }
}

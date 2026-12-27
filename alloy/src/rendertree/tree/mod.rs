mod geometry;
mod inspect;
mod observe;
mod transitions;

pub use inspect::{AimRegion, Hidden, Match, NodeMatch, NodeQuery, NodeSnapshot, Visibility};
pub use observe::Observation;
pub use transitions::SlideRemaining;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use taffy::NodeId;

use crate::gpu::DirtySet;
use crate::rendertree::boundary::Deferral;
use crate::rendertree::cull;
use crate::rendertree::damage::DamageLedger;
use crate::rendertree::transitions::Transitions;
use crate::rendertree::{
  BoundaryMode, Damage, Element, ElementKind, FrameDamage, PaintCache, Rect, RunOverrides, Shown, Size, TextRun,
  Texture, ATOM_CHAR,
};

/// A map keyed by node id, on rustc-hash's hasher: one multiply per
/// lookup, where the layout traits look a node up on every style read,
/// cache lookup and box write. Node ids are the app's own counters, not
/// input from outside, so SipHash's flooding resistance buys nothing here.
pub(crate) type NodeMap<V> = HashMap<u64, V, rustc_hash::FxBuildHasher>;
/// A set of node ids, on the hasher of `NodeMap`.
pub(crate) type NodeSet = HashSet<u64, rustc_hash::FxBuildHasher>;

// Paint walks a boundary switched off keeps its snapshot storage for the
// switch back before it is released (RenderTree::release_off_snapshots):
// two seconds at 60 Hz, counted in text atlas frames, so a switch that
// comes right back finds its storage.
const SNAPSHOT_RELEASE_FRAMES: u64 = 120;

pub struct RenderTree {
  nodes: NodeMap<Element>,
  pub root: Option<u64>,
  // Content revision: bumped on structural changes and on property writes
  // whose damage says content changed (apply_damage, Compose and up).
  // None/Present writes and internal layout writes (node_mut) do not count.
  // Nor does a change whose paint walk stops at a frozen node
  // (Element::frozen), which shows nothing new, unless it dirtied layout:
  // the next frame must run the layout pass (`settle_walk`). Lets a painter
  // detect "tree unchanged since last build" and reuse its display list.
  revision: u64,
  // Native transitions (see transitions.rs): the running tracks and the
  // animation clock.
  transitions: Transitions,
  // Vended snapshot texture ids (Element::snapshot_texture_id) whose boundary
  // was deleted, awaiting release by the frame loop. Interior-mutable so the
  // paint walk can drain it through the shared tree borrow it already holds.
  released_snapshot_textures: RefCell<Vec<u64>>,
  // Text nodes that recorded glyph placements (Text::has_raster), held
  // until the node goes or the paint caches drop: the ones a move of the
  // text atlas or a text rendering change re-records
  // (composite::apply_content_changes), so that costs the texts that drew
  // and not every node.
  text_rasters: RefCell<NodeSet>,
  // Nodes switched off a snapshot boundary that hold its snapshot for the
  // switch back (Element::holds_off_snapshot), each with the text atlas
  // frame its release age counts from: None until the first sweep after it
  // joined (release_off_snapshots), the sweep after the walk its mode write
  // caused. Membership is reconciled after every edit/try_edit and dropped
  // with the node and with drop_paint_caches.
  off_snapshots: NodeMap<Option<u64>>,
  // Texts and recording boundaries that kept their raster under a composite
  // scale that moved this frame and want a look at the next, to tell rest
  // from motion (text::raster_scale), and snapshot boundaries whose
  // over-limit decision changed this frame (boundary::over_limit): the
  // frame start gives each a Compose damage, caches intact, so the walk
  // reaches it.
  scale_waits: RefCell<NodeSet>,
  // Snapshot boundaries whose raster for density the raster budget deferred
  // in the last walk (boundary::RasterBudget), each with the place it was
  // deferred at in that walk and what it noted: the next walk grants them,
  // the most stretched first, and takes the list. Dropped with the node.
  snapshot_deferrals: RefCell<NodeMap<(usize, Deferral)>>,
  // Recording boundaries' frames as the last walk that reached each saw
  // them (cull::RecordingFrame): what content damage under a replayed
  // recording composes its window position from. Written on every visit of
  // a Recording boundary (composite::build_recursive), dropped when the
  // node is destroyed or stops being one.
  recording_frames: RefCell<NodeMap<cull::RecordingFrame>>,
  // Nodes referencing any texture-registry id (Element::references_textures):
  // texture elements with a source, views whose shader samples extra texture
  // inputs. Keeps texture_content_changed and the destroy sweep at
  // O(referencers) instead of O(nodes). Membership is reconciled after every
  // edit/try_edit and on create/destroy, so it cannot drift from element
  // state whatever a write closure touched.
  texture_referencers: NodeSet,
  // Partial repaint (okf/done/partial-repaint.md): the damage accumulated
  // since the last resolve and the resolution state, owned as one protocol
  // (see damage.rs). Every damage and structural mutation path funnels into
  // note_damage; the composite damage resolves drain and settle it.
  damage: DamageLedger,
  // Nodes declaring a `layout` transition whose solved box a layout pass
  // changed, with the box they had (None: the empty box, never laid out or
  // hidden). Filled at the one seam a solved box changes
  // (layout/context.rs set_unrounded_layout), drained by the pass that ran
  // (tree/transitions.rs start_layout_slides).
  reflowed: Vec<(u64, Option<Rect>)>,
  // Nodes whose children need a layout against their painted box: a
  // layout slide changing size is in flight on them, or has just settled
  // (one last run at the solved size lands the children on their solved
  // boxes). The value is the painted size the last run laid them out
  // against, so the second layout_phase of a frame (paint_phase re-runs
  // it) skips an unchanged box; None forces a run (a fresh entry, or a
  // layout invalidation anywhere, which may have re-solved the children).
  // Fed by the slide diff and the advance, drained by layout/context.rs
  // animated_layouts, which re-adds the ones still in flight.
  resizing: NodeMap<Option<Size>>,
  // The nodes whose handlers want their size or scroll offset, with what
  // was last reported (tree/observe.rs). Reconciled with the interest bits,
  // dropped with the node.
  observed: observe::Observed,
  // Within `reading`: each text's placed runs, worked out once for the
  // read (hit::PlacedText), so the pointer regions of a text's every span
  // cost the text's runs once, not once per span. None outside a read.
  pub(crate) read_cache: RefCell<Option<NodeMap<crate::rendertree::hit::PlacedText>>>,
}

// Taffy's CompactLength stores f32 values as tagged pointers (*const ()),
// which prevents the auto Send impl. RenderTree is only moved once to the
// UI thread and never shared across threads.
unsafe impl Send for RenderTree {}

impl RenderTree {
  pub fn new() -> Self {
    Self {
      nodes: NodeMap::default(),
      root: None,
      revision: 0,
      transitions: Transitions::default(),
      released_snapshot_textures: RefCell::new(Vec::new()),
      text_rasters: RefCell::new(NodeSet::default()),
      off_snapshots: NodeMap::default(),
      scale_waits: RefCell::new(NodeSet::default()),
      snapshot_deferrals: RefCell::new(NodeMap::default()),
      recording_frames: RefCell::new(NodeMap::default()),
      texture_referencers: NodeSet::default(),
      damage: DamageLedger::new(),
      reflowed: Vec::new(),
      resizing: NodeMap::default(),
      observed: observe::Observed::default(),
      read_cache: RefCell::new(None),
    }
  }

  /// Run `read` as one inspection read of the tree (a `/tree` answer, a
  /// test's find): what it works out per text for the pointer regions of
  /// the text and its spans is kept for the read and dropped after it, so
  /// a read over a text with N spans is linear in them. `read` holds the
  /// tree shared, so no write reaches it; the one change interior
  /// mutability could still make, a text laid out anew, takes a paint and
  /// the platform context, which a read does not hold. That rule is not in
  /// the type (a read-only view of the whole inspection surface would be),
  /// so a caller that paints must not do it inside a read. A read inside a
  /// read is the same read; the cache is dropped when the outermost one
  /// ends, a panic included.
  pub fn reading<R>(&self, read: impl FnOnce(&Self) -> R) -> R {
    if self.read_cache.borrow().is_some() {
      return read(self);
    }
    // Drops the cache when the read ends, however it ends.
    struct EndRead<'a>(&'a RefCell<Option<NodeMap<crate::rendertree::hit::PlacedText>>>);
    impl Drop for EndRead<'_> {
      fn drop(&mut self) {
        // Held only when a region panicked while it filled the cache; a
        // second panic here would abort, and the next read starts over.
        if let Ok(mut cache) = self.0.try_borrow_mut() {
          *cache = None;
        }
      }
    }
    *self.read_cache.borrow_mut() = Some(NodeMap::default());
    let _end = EndRead(&self.read_cache);
    read(self)
  }

  fn reconcile_texture_referencer(&mut self, node_id: u64) {
    if self.nodes.get(&node_id).is_some_and(Element::references_textures) {
      self.texture_referencers.insert(node_id);
    } else {
      self.texture_referencers.remove(&node_id);
    }
  }

  // A node that is no Recording boundary after a write has no frame to
  // keep (`recording_frames`).
  fn reconcile_recording_frame(&mut self, node_id: u64) {
    if !self.nodes.get(&node_id).is_some_and(|e| e.repaint_boundary == BoundaryMode::Recording) {
      self.recording_frames.get_mut().remove(&node_id);
    }
  }

  // A node that is off and holds a snapshot after a write is in the release
  // registry (`off_snapshots`), keeping the age it already has; any other
  // node leaves it (switched back, switched to Recording).
  fn reconcile_off_snapshot(&mut self, node_id: u64) {
    if self.nodes.get(&node_id).is_some_and(Element::holds_off_snapshot) {
      self.off_snapshots.entry(node_id).or_insert(None);
    } else {
      self.off_snapshots.remove(&node_id);
    }
  }

  #[cfg(test)]
  pub(crate) fn texture_referencers(&self) -> &NodeSet {
    &self.texture_referencers
  }

  #[cfg(test)]
  pub(crate) fn off_snapshot_nodes(&self) -> Vec<u64> {
    self.off_snapshots.keys().copied().collect()
  }

  pub fn revision(&self) -> u64 {
    self.revision
  }

  fn bump_revision(&mut self) {
    self.revision = self.revision.wrapping_add(1);
  }

  // Errs for an id the tree does not hold: the entries a script reaches
  // with an id (insert, detach, destroy, a property write) refuse a freed or
  // never-created node with a script error instead of a process abort. The
  // message is built on the miss only, off the hot path.
  fn known(&self, id: u64) -> Result<(), String> {
    if self.nodes.contains_key(&id) {
      Ok(())
    } else {
      Err(format!("Node {id} not found"))
    }
  }

  /// Create a node with the given id. Errs, with the tree untouched, for an
  /// id the tree already holds.
  pub fn try_create_node(&mut self, id: u64, element: Element) -> Result<(), String> {
    if self.nodes.contains_key(&id) {
      return Err(format!("Duplicate node id {id}"));
    }
    self.nodes.insert(id, element);
    self.reconcile_texture_referencer(id);
    self.bump_revision();
    Ok(())
  }

  /// `try_create_node` for callers whose ids are unique by construction:
  /// panics on a duplicate.
  pub fn create_node(&mut self, id: u64, element: Element) -> u64 {
    if let Err(msg) = self.try_create_node(id, element) {
      panic!("{msg}");
    }
    id
  }

  /// Create a window node with the given id and make it the root (creating
  /// a window takes the root over; `set_root` is the way back to another).
  pub fn create_root(&mut self, id: u64) -> Result<(), String> {
    self.try_create_node(id, crate::rendertree::Window::default().with_layout())?;
    self.root = Some(id);
    Ok(())
  }

  /// Make `id`, an existing window node, the root. Creating a window sets
  /// the root as a side effect, so a second window (an error window
  /// replacing the app's) takes it over; this is the way back to the first
  /// without recreating it, same node and subtree. Layout reads the window
  /// size from the platform each frame, so a re-rooted window needs nothing
  /// else; the paint invalidation and revision bump force a fresh frame.
  pub fn set_root(&mut self, id: u64) -> Result<(), String> {
    self.known(id)?;
    if self.root == Some(id) {
      return Ok(());
    }
    self.root = Some(id);
    self.damage_all();
    self.invalidate_paint(id);
    self.bump_revision();
    Ok(())
  }

  /// Insert `node_id` under `parent_id` (before `anchor_id`, else last). Refused,
  /// with the tree untouched, when a laid-out node would land under a detached
  /// parent: a detached subtree must stay entirely detached so a detached
  /// node's inherited position and size resolve to a single laid-out ancestor.
  /// The message names the kinds as JSX tags, since that is where the mistake
  /// is made. An unknown node or parent (a freed id) is refused the same
  /// way, so a renderer bug surfaces as a script error, not a process abort.
  pub fn insert_node(&mut self, parent_id: u64, node_id: u64, anchor_id: Option<u64>) -> Result<(), String> {
    let child = self.try_node(node_id).ok_or_else(|| format!("Node {node_id} not found"))?;
    let parent = self.try_node(parent_id).ok_or_else(|| format!("Node {parent_id} not found"))?;
    let child_has_layout = child.has_layout();
    let child_is_span = matches!(child.kind, ElementKind::Span(_));
    if child_has_layout && !parent.has_layout() {
      return Err(format!(
        "<{}> cannot be a child of <d-{}>: a detached subtree must be entirely detached (d-* elements only)",
        child.kind.name(),
        parent.kind.name()
      ));
    }

    // A re-insert of an exiting node is a move (Solid detaches before
    // re-inserting), not a removal: abandon the exit and carry on.
    let was_leaving = self.abandon_exit(node_id);

    // Unlink from a previous parent first, so the node never lives in two
    // children lists. Solid's control flow detaches before re-inserting, but a
    // bare move into a different parent (no explicit remove) must stay
    // DOM-faithful. A same-parent reorder falls through to the retain below.
    let old_parent = self.try_node(node_id).and_then(|n| n.parent);
    if let Some(old_parent) = old_parent {
      if old_parent != parent_id && self.try_node(old_parent).is_some() {
        self.detach_node_now(old_parent, node_id, false);
      }
    }

    self.node_mut(node_id).parent = Some(parent_id);
    // The rate follows the new parent. A subtree coming back from its way
    // out, or going under one on its way out, flips whether its own
    // declarations count, so every rate in it is looked at. A reorder under
    // the same parent flips nothing: the node was not leaving (that climb
    // went through this parent), so neither is the parent.
    let reorder = !was_leaving && old_parent == Some(parent_id);
    let leaving_flips = !reorder && (was_leaving || self.exit_root_of(parent_id).is_some());
    self.update_rates(node_id, leaving_flips);

    let parent = self.node_mut(parent_id);
    parent.children.retain(|&id| id != node_id);
    if let Some(layout) = &mut parent.layout {
      layout.layout_children.retain(|&id| id != NodeId::from(node_id));
    }

    match anchor_id {
      Some(anchor) => {
        let pos = match parent.children.iter().position(|&id| id == anchor) {
          Some(pos) => {
            parent.children.insert(pos, node_id);
            pos
          }
          None => {
            parent.children.push(node_id);
            parent.children.len() - 1
          }
        };
        if child_has_layout {
          if let Some(layout) = &mut parent.layout {
            // The anchor may sit outside the layout flow (a d-* element, an
            // exiting node): the layout slot is before the first sibling
            // after it that is in the flow.
            let node_nid = NodeId::from(node_id);
            let layout_pos = parent.children[pos + 1..]
              .iter()
              .find_map(|&id| layout.layout_children.iter().position(|&lid| lid == NodeId::from(id)));
            match layout_pos {
              Some(lpos) => layout.layout_children.insert(lpos, node_nid),
              None => layout.layout_children.push(node_nid),
            }
          }
        }
      }
      None => {
        parent.children.push(node_id);
        if child_has_layout {
          if let Some(layout) = &mut parent.layout {
            layout.layout_children.push(NodeId::from(node_id));
          }
        }
      }
    }

    self.sync_text(parent_id);

    // A detached child is not in layout_children, so inserting it cannot
    // change layout and only paint needs to catch up - except a span, whose
    // text feeds its paragraph's measure (invalidate_cache walks it up).
    // The parent id carries the damage: its extent covered the subtree
    // before the insert and covers the new child after the next layout.
    self.structural_damage(parent_id, child_has_layout || child_is_span);

    // The enter pass (`from`) runs later in the frame (`start_enters`), not
    // here: the config and the mounted values may still be on their way.
    if !self.node(node_id).lifecycle.entered {
      self.transitions.entering.push(node_id);
    }
    Ok(())
  }

  /// Unlinks `node_id` from its parent but keeps the subtree alive, so it can be
  /// re-inserted elsewhere (a move). This mirrors DOM removeChild, which detaches
  /// rather than destroys; the renderer frees the node later via destroy_node if
  /// nothing re-attaches it. See renderer.ts for the deferred-destroy sweep.
  ///
  /// Exit animations hook in here: a subtree that declares `exit` values
  /// anywhere in it stays linked and animates them instead, the removed node
  /// as the exit root (see `begin_exit`). It leaves the layout flow at once
  /// (`pop_from_layout`), so siblings reflow as if it were gone while it is
  /// painted at its last box. If the same tick re-inserts the node - a move
  /// - the exit is abandoned and the unlink happens then, so moves never
  /// play removal animations. The deferred destroy finding the node under an
  /// exit root defers the free to the settle. A node detached inside a
  /// running cascade rides it but is no longer its parent's
  /// (`Lifecycle::removed`): the cascade's end unlinks it, and frees it only
  /// if it was destroyed meanwhile.
  ///
  /// Errs, with the tree untouched, for an unknown node or parent.
  pub fn detach_node(&mut self, parent_id: u64, node_id: u64) -> Result<(), String> {
    self.known(parent_id)?;
    // A detach names the child's actual parent, or it is refused with the
    // tree untouched: unlinking from the wrong parent would clear the
    // child's parent link while the real parent still lists it.
    match self.try_node(node_id) {
      None => return Err(format!("Node {node_id} not found")),
      Some(el) if el.parent != Some(parent_id) => {
        return Err(format!("Node {node_id} is not a child of node {parent_id}"));
      }
      Some(_) => {}
    }
    if self.begin_exit(parent_id, node_id) {
      return Ok(());
    }
    self.detach_node_now(parent_id, node_id, false);
    Ok(())
  }

  /// Takes `node_id` out of `parent_id`'s layout flow while it stays a
  /// painted child: the exit pop-out. Siblings reflow at the next layout;
  /// the node keeps its last computed box, relative to the parent, so it
  /// follows the parent's moves but not the parent's own reflow. A detached
  /// (d-*) child was never in the flow and needs nothing.
  fn pop_from_layout(&mut self, parent_id: u64, node_id: u64) {
    let child_has_layout = self.try_node(node_id).map(|n| n.has_layout()).unwrap_or(false);
    if !child_has_layout {
      return;
    }
    if let Some(layout) = &mut self.node_mut(parent_id).layout {
      layout.layout_children.retain(|&id| id != NodeId::from(node_id));
    }
    self.structural_damage(parent_id, true);
  }

  // A structural change under `parent_id` (an insert, a removal, an exit's
  // pop-out), `layout` when it changes the parent's layout: the layout
  // caches clear from the parent up, then the paint walk runs from the
  // parent, and the damage and the revision follow it (`settle_walk`).
  // Returns whether the walk stopped at a frozen node.
  fn structural_damage(&mut self, parent_id: u64, layout: bool) -> bool {
    if layout {
      self.invalidate_cache(parent_id);
    }
    let stopped = self.invalidate_paint(parent_id);
    self.settle_walk(parent_id, stopped, layout);
    stopped
  }

  // The end of a change whose paint walk has run: `node` is noted for the
  // screen damage and the revision moves, unless the walk stopped at a
  // frozen node (Element::frozen), whose held picture still shows what the
  // screen shows. Such a change notes nothing, and moves the revision only
  // where it dirtied layout (`layout`): layout and hit testing stay live
  // inside the frozen subtree, so the next frame must run the layout pass,
  // whose paint walk then finds every cache intact.
  fn settle_walk(&mut self, node: u64, stopped: bool, layout: bool) {
    if !stopped {
      self.note_damage(node);
    }
    if !stopped || layout {
      self.bump_revision();
    }
  }

  // Returns whether the removal's paint walk stopped at a frozen node.
  // `was_leaving`: the node was in a removed subtree (an exit's end), so its
  // declarations count again and every rate in it is looked at.
  fn detach_node_now(&mut self, parent_id: u64, node_id: u64, was_leaving: bool) -> bool {
    let child_has_layout = self.try_node(node_id).map(|n| n.has_layout()).unwrap_or(false);
    let child_is_span = self.try_node(node_id).map(|n| matches!(n.kind, ElementKind::Span(_))).unwrap_or(false);
    let parent = self.node_mut(parent_id);
    parent.children.retain(|&id| id != node_id);
    if let Some(layout) = &mut parent.layout {
      layout.layout_children.retain(|&id| id != NodeId::from(node_id));
    }
    if let Some(node) = self.nodes.get_mut(&node_id) {
      node.parent = None;
    }
    self.update_rates(node_id, was_leaving);
    self.sync_text(parent_id);
    // The parent's last extent covers the detached subtree's pixels.
    self.structural_damage(parent_id, child_has_layout || child_is_span)
  }

  /// Frees `node_id` and its whole subtree. Call after detach_node once the node
  /// is confirmed dead (not moved). Defensively unlinks from any parent still
  /// referencing it, so a direct destroy leaves no dangling child entry.
  ///
  /// A node under an exit root - the exiting node itself, or a descendant
  /// of one whose own removal reached the cascade in flight - is not freed
  /// yet: the destroy is remembered (`doomed`) and happens when the cascade
  /// settles, the root freeing its whole subtree. A doomed descendant whose
  /// root turns out to be a move is freed at the abandon instead. A
  /// descendant the renderer detached that still lingers for an exit is not
  /// freed with the subtree (`delete_recursive`): the renderer keeps it for
  /// a later insert until it destroys it itself.
  ///
  /// A node still linked under a frozen node (Element::frozen) changes
  /// nothing on screen: its parent is not noted and the revision moves only
  /// where the removal changes layout (`settle_walk`). One already unlinked
  /// (core's flow: the detach, then the end-of-tick destroy) moves the
  /// revision as ever, as a node's creation does.
  ///
  /// Errs for an unknown node (one already freed, or never created).
  pub fn destroy_node(&mut self, node_id: u64) -> Result<(), String> {
    self.known(node_id)?;
    if self.exit_root_of(node_id).is_some() {
      if let Some(el) = self.nodes.get_mut(&node_id) {
        el.lifecycle.doomed = true;
      }
      return Ok(());
    }
    let mut settled = false;
    if let Some(parent_id) = self.try_node(node_id).and_then(|n| n.parent) {
      // A span's text feeds its paragraph's measure, as at the detach.
      let child_has_layout = self.try_node(node_id).map(|n| n.has_layout()).unwrap_or(false);
      let child_is_span = self.try_node(node_id).is_some_and(|n| matches!(n.kind, ElementKind::Span(_)));
      if let Some(parent) = self.nodes.get_mut(&parent_id) {
        parent.children.retain(|&id| id != node_id);
        if let Some(layout) = &mut parent.layout {
          layout.layout_children.retain(|&id| id != NodeId::from(node_id));
        }
        self.sync_text(parent_id);
        // The parent's last extent covers the destroyed subtree's pixels.
        self.structural_damage(parent_id, child_has_layout || child_is_span);
        settled = true;
      }
    }
    self.delete_recursive(node_id);
    if !settled {
      self.bump_revision();
    }
    Ok(())
  }

  /// Detach then destroy in one step. Retained for callers (and tests) that want
  /// the old remove-and-free semantics without the deferred sweep.
  pub fn delete_node(&mut self, parent_id: u64, node_id: u64) -> Result<(), String> {
    self.detach_node(parent_id, node_id)?;
    self.destroy_node(node_id)
  }

  /// A scoped property write: hands `f` the element, then completes the write
  /// with the Damage it reports - `apply_damage` (where the revision bumps for
  /// content-bearing damage) plus the span parent-text resync. The closure
  /// must produce a Damage to compile, so a mutation cannot forget the
  /// invalidation half of the transaction.
  pub fn edit(&mut self, id: u64, f: impl FnOnce(&mut Element) -> Damage) {
    let damage = f(self.node_mut(id));
    self.reconcile_texture_referencer(id);
    self.reconcile_recording_frame(id);
    self.reconcile_off_snapshot(id);
    self.reconcile_slide(id);
    self.apply_damage(id, damage);
    self.sync_span_parent(id);
  }

  /// Which deliveries `id`'s handlers want (`EventInterest`): pure dispatch
  /// metadata, no damage. Errs for an unknown node.
  pub fn set_event_interest(&mut self, id: u64, listens: crate::rendertree::EventInterest) -> Result<(), String> {
    self.known(id)?;
    self.edit(id, |el| {
      el.set_event_interest(listens);
      Damage::None
    });
    self.observe(id, listens);
    Ok(())
  }

  /// Partial repaint (okf/done/partial-repaint.md): note that `id`'s
  /// on-screen pixels may differ from the last painted frame. Every damage
  /// and structural mutation path funnels here.
  pub(crate) fn note_damage(&mut self, id: u64) {
    self.damage.note(id);
  }

  /// Degrade the frame being accumulated to full damage (resize, re-root).
  pub fn damage_all(&mut self) {
    self.damage.all();
  }

  /// The damage the last painted frame resolved to.
  pub fn frame_damage(&self) -> FrameDamage {
    self.damage.frame_damage()
  }

  /// The backdrop regions as of the last paint walk (see
  /// `DamageRect::backdrop_reads`, which the submits send them as).
  pub(crate) fn backdrop_regions(&self) -> &[crate::rendertree::BackdropRegion] {
    self.damage.backdrop_regions()
  }

  /// The damage ledger, for the composite damage resolves (take + resolve;
  /// see damage.rs).
  pub(crate) fn damage_ledger(&mut self) -> &mut DamageLedger {
    &mut self.damage
  }

  /// `apply_damage` for a frame's worth of writes at once: one revision
  /// bump, and the ancestor invalidation walks share a visited set so
  /// common ancestors are cleared once per batch instead of once per write
  /// (the per-write walk is O(depth), and a frame of N animated nodes would
  /// otherwise pay it N times). A write whose walk stops at a frozen node
  /// notes nothing, and moves the revision only with layout damage
  /// (`settle_walk`); the visited set keeps each node's answer, so a walk
  /// that ends early at a visited node takes it from there.
  pub fn apply_damage_batch(&mut self, items: &[(u64, Damage)]) {
    let mut bump = false;
    let mut visited: NodeMap<bool> = NodeMap::default();
    for &(node_id, damage) in items {
      if matches!(damage, Damage::None | Damage::Present) {
        continue;
      }
      let start = self.begin_damage(node_id, damage);
      let stopped = start.is_some_and(|start| self.invalidate_paint_batched(start, &mut visited));
      if !stopped {
        self.note_damage(node_id);
      }
      bump |= !stopped || damage == Damage::Layout;
    }
    if bump {
      self.bump_revision();
    }
  }

  // What a write's damage (Compose and up) invalidates ahead of its paint
  // walk, and where that walk starts: the node, or its parent where the
  // node's own cache survives (Compose; Scroll on a Recording boundary,
  // whose cache holds children only and composite re-applies clip and
  // scroll; elsewhere a Snapshot texture lacks scrolled-out pixels, and a
  // non-boundary has no cache of its own to keep). Layout damage clears the
  // layout caches from the node up. The node's paint envelope (cull.rs) is
  // stated past its own matrix and scroll, so even the damages that spare
  // its paint cache invalidate it; the ancestors' envelopes go with the
  // walk. Except a frozen node's own write that the walk starts at: the
  // walk stops there, and the node's envelope stays as it was at the
  // freeze, which covers the held quad (RenderTree::invalidate_paint).
  //
  // A frozen node's own Layout write can reflow what is around it without
  // moving or resizing it (an inline atom's margin, float or clear in its
  // text), which the ancestors hold: its snapshot is marked stale (its
  // content's layout may change too) and the walk starts at its parent.
  // Its own Paint and Scroll writes are inside the held raster.
  fn begin_damage(&mut self, node_id: u64, damage: Damage) -> Option<u64> {
    let element = self.try_node(node_id)?;
    let start = match damage {
      Damage::None | Damage::Present => return None,
      Damage::Compose => element.parent,
      Damage::Scroll if element.repaint_boundary == BoundaryMode::Recording => element.parent,
      Damage::Layout if element.frozen() => {
        element.mark_snapshot_stale();
        element.parent
      }
      Damage::Scroll | Damage::Paint | Damage::Layout => Some(node_id),
    };
    if !(element.frozen() && start == Some(node_id)) {
      element.envelope.clear();
    }
    if damage == Damage::Layout {
      self.invalidate_cache(node_id);
    }
    start
  }

  /// An unknown node (a freed id) errs with "Node N not found", nothing
  /// written.
  pub fn try_edit<E: From<String>>(
    &mut self,
    id: u64,
    f: impl FnOnce(&mut Element) -> Result<Damage, E>,
  ) -> Result<(), E> {
    // One lookup on the property-write hot path: the message is built only
    // on a miss.
    let element = self.nodes.get_mut(&id).ok_or_else(|| E::from(format!("Node {id} not found")))?;
    let result = f(element);
    // Even on Err: the closure may have mutated before failing, and the
    // referencer index must track element state, not the damage outcome.
    self.reconcile_texture_referencer(id);
    self.reconcile_recording_frame(id);
    self.reconcile_off_snapshot(id);
    self.reconcile_slide(id);
    let damage = result?;
    self.apply_damage(id, damage);
    self.sync_span_parent(id);
    Ok(())
  }

  /// Completes a property write by invalidating what the setter reported (see
  /// `Damage`). Compose writes keep the node's own paint cache - the state is
  /// applied at composite time - and clear from the parent up, since ancestor
  /// recordings hold the node's old composited result. A write whose walk
  /// stops at a frozen node (Element::frozen: inside it, or a Paint or Scroll
  /// write on it) shows nothing new: it notes no damage and moves the
  /// revision only with Layout damage, for the layout pass (`settle_walk`).
  pub fn apply_damage(&mut self, node_id: u64, damage: Damage) {
    self.apply_damage_walk(node_id, damage);
  }

  // `apply_damage`, returning whether the write's walk stopped at a frozen
  // node.
  fn apply_damage_walk(&mut self, node_id: u64, damage: Damage) -> bool {
    if matches!(damage, Damage::None | Damage::Present) {
      return false;
    }
    let start = self.begin_damage(node_id, damage);
    let stopped = start.is_some_and(|start| self.invalidate_paint(start));
    self.settle_walk(node_id, stopped, damage == Damage::Layout);
    stopped
  }

  /// Take the window root's pending shader change without a paint walk. The
  /// rebuild path flushes the same pending in `Window::build`; the
  /// present-only reuse path (which skips the walk) calls this before
  /// resubmitting the cached display list, keeping the raster channel's
  /// declaration-before-frame ordering.
  pub fn take_pending_window_shader(&mut self) -> Option<Option<crate::gpu::WindowShader>> {
    let root = self.root?;
    match &mut self.nodes.get_mut(&root)?.kind {
      ElementKind::Window(w) => w.take_pending_shader(),
      _ => None,
    }
  }

  /// Clear cached boundary recordings from `node_id` up to the root. A content
  /// or layout change invalidates the enclosing boundary and - because
  /// draw_display_list copies commands into the enclosing recording - every
  /// boundary above it as well. A stale recording is dropped (it is worthless
  /// and costs nothing to rebuild); a stale snapshot keeps its texture and is
  /// only marked invalid, so the next raster reuses the allocation instead of
  /// rebuilding the offscreen rig.
  ///
  /// A frozen node (Element::frozen) ends the walk, whether it is reached
  /// from below or the walk starts at it: its snapshot is marked stale and
  /// its envelope stays (the held quad still covers what it covered), and
  /// the ancestors keep their caches, since the held picture they composite
  /// is unchanged. It stops at any node with `freeze` set on a snapshot
  /// boundary, held or not: before the picture is taken, the freeze write's
  /// own damage brings the paint that takes it. Returns whether the walk
  /// stopped at a frozen node; the change then shows nothing new.
  pub fn invalidate_paint(&self, node_id: u64) -> bool {
    let mut current = Some(node_id);
    while let Some(id) = current {
      match self.invalidate_paint_step(id) {
        PaintStep::Up(parent) => current = parent,
        PaintStep::Frozen => return true,
      }
    }
    false
  }

  // One node of the invalidate_paint walk: clear the node's retained paint
  // (a snapshot is marked stale, keeping its texture allocation) and its
  // envelope, and hand back the parent to continue with; a frozen node is
  // marked stale, keeps its envelope, and ends the walk.
  fn invalidate_paint_step(&self, id: u64) -> PaintStep {
    let Some(element) = self.try_node(id) else {
      return PaintStep::Up(None);
    };
    let mut cache = element.paint_cache.borrow_mut();
    match &mut *cache {
      Some(PaintCache::Snapshot(snap)) => snap.valid = false,
      _ => {
        cache.take();
      }
    }
    if element.frozen() {
      return PaintStep::Frozen;
    }
    element.envelope.clear();
    PaintStep::Up(element.parent)
  }

  /// The invalidate_paint walk for a batch of start nodes sharing one
  /// `visited` set: an ancestor already cleared by an earlier walk in the
  /// batch ends the walk, so N animated siblings clear their shared
  /// ancestors once per frame instead of once per write, and a layout
  /// pass clears what a resize moved once per node (LayoutContext).
  /// Idempotent per node, so stopping at a visited ancestor loses nothing.
  /// The set holds, for each node a walk cleared, whether that walk stopped
  /// at a frozen node, and a walk that ends at a visited node returns that
  /// answer. A frozen node is never put in it: a walk that reaches it again
  /// stops there again, by the node's own rule, and the clear of its own box
  /// change, which passes it, starts at its parent
  /// (LayoutContext::set_unrounded_layout).
  pub(crate) fn invalidate_paint_batched(&self, node_id: u64, visited: &mut NodeMap<bool>) -> bool {
    let mut cleared = 0usize;
    let mut stopped = false;
    let mut current = Some(node_id);
    while let Some(id) = current {
      if let Some(&ended) = visited.get(&id) {
        stopped = ended;
        break;
      }
      match self.invalidate_paint_step(id) {
        PaintStep::Frozen => {
          stopped = true;
          break;
        }
        PaintStep::Up(parent) => {
          visited.insert(id, false);
          cleared += 1;
          current = parent;
        }
      }
    }
    // The nodes this walk cleared take its answer, up the same parent
    // links. Only a stopped walk pays for it, and only under a frozen node.
    if stopped {
      let mut current = Some(node_id);
      for _ in 0..cleared {
        let Some(id) = current else { break };
        visited.insert(id, true);
        current = self.try_node(id).and_then(|e| e.parent);
      }
    }
    stopped
  }

  pub(crate) fn node(&self, id: u64) -> &Element {
    // See node_mut: no eager format! on the hot path.
    self.nodes.get(&id).unwrap_or_else(|| panic!("Node {} not found", id))
  }

  /// Read access to a node for inspection surfaces (the dev-server tree
  /// query reads current property values through this). Mutation stays
  /// behind edit/try_edit, which own damage tracking.
  pub fn try_node(&self, id: u64) -> Option<&Element> {
    self.nodes.get(&id)
  }

  pub(crate) fn node_mut(&mut self, id: u64) -> &mut Element {
    // unwrap_or_else keeps the hot path allocation-free: expect(&format!(..))
    // would build the message string on every call, hit or miss.
    self.nodes.get_mut(&id).unwrap_or_else(|| panic!("Node {} not found", id))
  }

  // Frees `node_id` and the subtree it still owns. A child the renderer
  // removed that lingers for an exit (an exit root of its own, or a member
  // removed inside a running cascade) is not this subtree's any more: unless
  // its own destroy already came (doomed), it is let go instead, unlinked
  // with its exit dropped unseen, for that destroy or a re-insert.
  fn delete_recursive(&mut self, node_id: u64) {
    let child_ids: Vec<u64> = self.nodes.get(&node_id).map(|e| e.children.clone()).unwrap_or_default();
    for child_id in child_ids {
      let lingering = self
        .nodes
        .get(&child_id)
        .is_some_and(|el| (el.lifecycle.exiting || el.lifecycle.removed) && !el.lifecycle.doomed);
      if lingering {
        self.let_go(child_id);
      } else {
        self.delete_recursive(child_id);
      }
    }
    if let Some(element) = self.nodes.remove(&node_id) {
      self.texture_referencers.remove(&node_id);
      self.text_rasters.borrow_mut().remove(&node_id);
      self.off_snapshots.remove(&node_id);
      self.scale_waits.borrow_mut().remove(&node_id);
      self.snapshot_deferrals.get_mut().remove(&node_id);
      self.recording_frames.get_mut().remove(&node_id);
      self.forget_observed(node_id);
      if let Some(id) = element.snapshot_texture_id.get() {
        self.released_snapshot_textures.borrow_mut().push(id);
      }
    }
  }

  /// The texture id of `node_id`'s snapshot rasterization, allocated by
  /// `alloy` on the first call and stable for the node's lifetime. Errs when
  /// the node is not a snapshot repaint boundary: only a boundary retains
  /// pixels to vend.
  pub fn snapshot_texture(&self, node_id: u64, alloy: &crate::Context) -> Result<u64, String> {
    let element = self.try_node(node_id).ok_or_else(|| format!("Node {node_id} not found"))?;
    if element.repaint_boundary != BoundaryMode::Snapshot {
      return Err(format!("Node {node_id} is not a snapshot repaint boundary"));
    }
    if let Some(id) = element.snapshot_texture_id.get() {
      return Ok(id);
    }
    let id = alloy.borrow_texture_id();
    element.snapshot_texture_id.set(Some(id));
    // A boundary that already baked publishes its current pixels now; the
    // paint walk only re-publishes after a rasterization, which a static
    // subtree may never trigger again. So does a frozen one that holds its
    // picture (SnapshotCache::held), stale or not: those pixels are what is
    // on screen, and it rasterizes nothing until the unfreeze.
    if let Some(PaintCache::Snapshot(snap)) = &*element.paint_cache.borrow() {
      if snap.valid || snap.held {
        let (tex_w, tex_h) = snap.texture_dims();
        alloy.publish_snapshot_texture(id, &snap.texture, tex_w, tex_h);
      }
    }
    Ok(id)
  }

  /// The textures the snapshot boundaries hold, by node, for the GPU
  /// inventory (`GpuResources::add_snapshot_textures`) and the stats'
  /// texture count: each boundary's raster, under its vended id when the
  /// registry holds that (`snapshot_texture`), and a boundary shader's
  /// pass output and history. A walk of every node, attached or not: an
  /// on-demand query, never per frame.
  pub fn snapshot_textures(&self, alloy: &crate::Context) -> Vec<crate::gpu::SnapshotTextureInfo> {
    let mut out = Vec::new();
    for (&node, element) in self.nodes.iter() {
      let vended = element.snapshot_texture_id.get().filter(|id| alloy.textures.get(*id).is_some());
      if let Some(id) = vended {
        out.push(crate::gpu::SnapshotTextureInfo { node, id: Some(id), width: 0, height: 0 });
      }
      let cache = element.paint_cache.borrow();
      let Some(PaintCache::Snapshot(snap)) = &*cache else { continue };
      let (width, height) = snap.texture_dims();
      let entry = crate::gpu::SnapshotTextureInfo { node, id: None, width, height };
      if vended.is_none() {
        out.push(entry);
      }
      if let Some(shaded) = &snap.shaded {
        out.push(entry);
        if shaded.history.is_some() {
          out.push(entry);
        }
      }
    }
    out.sort_by_key(|s| (s.node, s.id.is_none()));
    out
  }

  /// A text node was built: whether it recorded glyph placements. The
  /// paint walk notes every text it builds.
  pub fn note_text_raster(&self, node_id: u64, has_raster: bool) {
    let mut rasters = self.text_rasters.borrow_mut();
    if has_raster {
      rasters.insert(node_id);
    } else {
      rasters.remove(&node_id);
    }
  }

  /// A text or a recording boundary kept its raster under a composite scale
  /// that moved this frame and wants a look at the next, or a snapshot
  /// boundary's over-limit decision changed (see `take_scale_waits`).
  pub fn note_scale_wait(&self, node_id: u64) {
    self.scale_waits.borrow_mut().insert(node_id);
  }

  /// The paint walk deferred snapshot boundary `node_id`'s raster for
  /// density (boundary::RasterBudget): the next walk grants it or defers it
  /// again. A second visit in the same walk keeps its first place and
  /// notes what it saw last.
  pub(crate) fn note_snapshot_deferred(&self, node_id: u64, deferral: Deferral) {
    let mut deferrals = self.snapshot_deferrals.borrow_mut();
    let place = deferrals.len();
    deferrals.entry(node_id).and_modify(|noted| noted.1 = deferral).or_insert((place, deferral));
  }

  /// The snapshots the last walk deferred, in the order it deferred them,
  /// taken by the next walk: those still in the tree and still snapshot
  /// boundaries.
  pub(crate) fn take_snapshot_deferrals(&self) -> Vec<(u64, Deferral)> {
    let mut taken: Vec<(usize, u64, Deferral)> = self
      .snapshot_deferrals
      .borrow_mut()
      .drain()
      .filter(|(id, _)| self.try_node(*id).is_some_and(|e| e.repaint_boundary == BoundaryMode::Snapshot))
      .map(|(id, (place, deferral))| (place, id, deferral))
      .collect();
    taken.sort_by_key(|&(place, _, _)| place);
    taken.into_iter().map(|(_, id, deferral)| (id, deferral)).collect()
  }

  /// A Recording boundary was visited by the paint walk: its frame's map to
  /// the window is `frame`, and `enclosing` the recording the walk was
  /// recording when it got there (BuildContext::recording), which this
  /// boundary's replay is part of. The frame it was recorded at stands.
  pub(crate) fn note_recording_frame(
    &self,
    node_id: u64,
    enclosing: Option<(u64, cull::WindowMap)>,
    frame: cull::WindowMap,
  ) {
    let mut frames = self.recording_frames.borrow_mut();
    let recorded = frames.get(&node_id).and_then(|f| f.recorded);
    let entry = cull::RecordingFrame {
      within: enclosing.map(|(id, _)| id),
      to_window: frame,
      to_within: enclosing.and_then(|(_, outer)| cull::map_relative(&frame, &outer)),
      recorded,
    };
    frames.insert(node_id, entry);
  }

  /// The walk that visited Recording boundary `node_id` records it: the
  /// frame noted for this visit is the one its recording is made at.
  pub(crate) fn note_recording_recorded(&self, node_id: u64) {
    if let Some(frame) = self.recording_frames.borrow_mut().get_mut(&node_id) {
      frame.recorded = Some(frame.to_window);
    }
  }

  /// The node whose cell stands for damaged node `id`'s window extent, when
  /// it is not `id` itself: the outermost repaint boundary above it, of
  /// any kind, where a boundary on the way may show its cached content
  /// somewhere else than the cells inside say. A Recording boundary does
  /// where it moved since it recorded or has no frame noted
  /// (`RecordingFrame::moved_since_recorded`); a snapshot boundary keeps no
  /// frame and always counts as moved. A reused cache is not walked, so the
  /// cells inside it keep the walk that made it, while the outermost
  /// boundary of any kind has a parent outside every cache, whose loop
  /// writes its cell on every walk. None under no boundary, or under
  /// Recording boundaries alone that each show their recording where it
  /// was made, and the cells inside are where they show. Asked for damaged
  /// nodes only (composite::damaged_extent). A snapshot boundary over the
  /// texture limit paints as if it had none, yet counts here as a boundary
  /// (its mode, not Element::snapshot_raster_root): its stand-in covers at
  /// least the cells inside, so the damage only grows, the safe direction.
  pub(crate) fn boundary_stand_in(&self, id: u64) -> Option<u64> {
    let frames = self.recording_frames.borrow();
    let mut outermost = None;
    let mut moved = false;
    let mut current = self.try_node(id).and_then(|e| e.parent);
    while let Some(cur) = current {
      let Some(element) = self.try_node(cur) else { break };
      match element.repaint_boundary {
        BoundaryMode::Recording => {
          outermost = Some(cur);
          moved |= frames.get(&cur).is_none_or(cull::RecordingFrame::moved_since_recorded);
        }
        BoundaryMode::Snapshot => {
          outermost = Some(cur);
          moved = true;
        }
        BoundaryMode::None => {}
      }
      current = element.parent;
    }
    outermost.filter(|_| moved)
  }

  /// A walk entered Recording boundary `node_id`'s replayed subtree without
  /// recording it (a capture's walk) and wrote the cells inside at the
  /// boundary's current frame: the recorded frame no longer says where
  /// they are, so the boundary counts as moved until it records again.
  pub(crate) fn note_recording_walked(&self, node_id: u64) {
    if let Some(frame) = self.recording_frames.borrow_mut().get_mut(&node_id) {
      frame.recorded = None;
    }
  }

  /// The nodes waiting for the next frame's look, taken once per frame by
  /// the frame producer, which gives each a Compose damage.
  pub fn take_scale_waits(&self) -> Vec<u64> {
    self.scale_waits.borrow_mut().drain().collect()
  }

  /// The text nodes whose last build recorded glyph placements.
  pub fn text_raster_nodes(&self) -> Vec<u64> {
    self.text_rasters.borrow().iter().copied().collect()
  }

  /// Drop every retained paint result and text raster record: they are
  /// textures, display lists and atlas placements of a GL context that is
  /// gone (the context-loss
  /// restore, okf/done/gpu-context-loss.md). Snapshot caches go whole,
  /// allocation included (a stale snapshot otherwise keeps its texture for
  /// the next raster to reuse), and the revision moves so the next frame
  /// rebuilds rather than re-presenting the retained display list. The
  /// vended snapshot texture ids stand: the next raster publishes the new
  /// backing under them.
  pub fn drop_paint_caches(&mut self) {
    for element in self.nodes.values() {
      element.paint_cache.borrow_mut().take();
      element.envelope.clear();
      if let ElementKind::Text(text) = &element.kind {
        text.drop_raster();
      }
    }
    self.text_rasters.borrow_mut().clear();
    self.off_snapshots.clear();
    self.bump_revision();
  }

  /// Release the snapshot storage of boundaries switched off
  /// (Element::holds_off_snapshot) that held it past SNAPSHOT_RELEASE_FRAMES
  /// as of text atlas frame `frame`, valid or stale: the age counts from the
  /// first sweep after the switch, and a switch back within it finds the
  /// storage. Called once per paint walk, after it, beside the text layer
  /// sweep: the walk never visits an off node that is culled or under a
  /// replayed recording, and an off node's paint never looks at its cache.
  /// A vended snapshot texture id (`snapshot_texture`) keeps its registry
  /// entry, which holds the last raster's texture, until a raster after the
  /// switch back publishes under it or the node is destroyed.
  pub(crate) fn release_off_snapshots(&mut self, frame: u64) {
    let nodes = &self.nodes;
    self.off_snapshots.retain(|id, since| {
      let Some(element) = nodes.get(id) else { return false };
      if !element.holds_off_snapshot() {
        return false;
      }
      let since = *since.get_or_insert(frame);
      if frame.saturating_sub(since) > SNAPSHOT_RELEASE_FRAMES {
        element.paint_cache.borrow_mut().take();
        return false;
      }
      true
    });
  }

  /// Drain the vended snapshot texture ids whose boundary was deleted since
  /// the last drain; the frame loop releases them (`Context::release_borrowed`).
  pub fn take_released_snapshot_textures(&self) -> Vec<u64> {
    std::mem::take(&mut *self.released_snapshot_textures.borrow_mut())
  }

  /// Drain every snapshot texture id the tree still holds: the queued
  /// releases plus the live boundaries' own, which leave their elements. For
  /// whoever drops the tree whole (an engine teardown), which destroys no
  /// node and so queues nothing; the ids go the same release path.
  pub fn drain_snapshot_textures(&mut self) -> Vec<u64> {
    let mut ids = self.take_released_snapshot_textures();
    ids.extend(self.nodes.values().filter_map(|element| element.snapshot_texture_id.take()));
    ids
  }

  /// Rebuild a Text's computed_text and styled runs from its Span subtree.
  /// `id` may be the Text or any span inside it: spans nest, so the owning
  /// Text is found by walking up. No-op for other kinds. Detached text never
  /// enters layout, so structural and span changes sync eagerly here.
  fn sync_text(&mut self, id: u64) {
    let mut text_id = id;
    loop {
      let Some(element) = self.try_node(text_id) else { return };
      match element.kind {
        ElementKind::Text(_) => break,
        ElementKind::Span(_) => match element.parent {
          Some(parent) => text_id = parent,
          None => return,
        },
        _ => return,
      }
    }
    let mut text = String::new();
    let mut runs = Vec::new();
    // The text's own map, refilled: a sync runs per span change, so it
    // allocates nothing once the map has grown to the text's spans.
    let mut span_runs = match &mut self.node_mut(text_id).kind {
      ElementKind::Text(t) => std::mem::take(&mut t.span_runs),
      _ => return,
    };
    span_runs.clear();
    let children = self.node(text_id).children.clone();
    for child_id in children {
      self.collect_runs(child_id, &RunOverrides::default(), &mut text, &mut runs, &mut span_runs);
    }
    if let ElementKind::Text(t) = &mut self.node_mut(text_id).kind {
      // An atom's box is the layout pass's to write; a resync keeps the box
      // it last measured so the paragraph is not re-shaped for nothing.
      for run in runs.iter_mut().filter(|r| r.atom.is_some()) {
        if let Some(size) = t.runs.iter().find(|r| r.node == run.node).and_then(|r| r.atom) {
          run.atom = Some(size);
        }
      }
      t.computed_text = text;
      t.runs = runs;
      t.span_runs = span_runs;
    }
  }

  /// Depth-first over a span subtree: a span's own text is a run under the
  /// overrides layered so far, then its children under those plus its own. A
  /// laid-out element (necessarily a direct child of the text: an attached
  /// node cannot sit under a span) is an inline atom run. Each span's runs,
  /// its own and its subtree's, are one stretch of `runs`, noted in
  /// `span_runs`.
  fn collect_runs(
    &self,
    id: u64,
    inherited: &RunOverrides,
    text: &mut String,
    runs: &mut Vec<TextRun>,
    span_runs: &mut NodeMap<Range<usize>>,
  ) {
    let node = self.node(id);
    let ElementKind::Span(span) = &node.kind else {
      if node.has_layout() {
        text.push_str(ATOM_CHAR);
        runs.push(TextRun {
          text: ATOM_CHAR.to_string(),
          overrides: inherited.clone(),
          node: id,
          atom: Some(Size::zero()),
          float: node.float,
          clear: node.clear,
        });
      }
      return;
    };
    let overrides = inherited.layer(&span.overrides);
    let start = runs.len();
    if !span.text.is_empty() {
      text.push_str(&span.text);
      runs.push(TextRun {
        text: span.text.clone(),
        overrides: overrides.clone(),
        node: id,
        atom: None,
        float: None,
        clear: None,
      });
    }
    for &child_id in &node.children {
      self.collect_runs(child_id, &overrides, text, runs, span_runs);
    }
    span_runs.insert(id, start..runs.len());
  }

  /// If `node_id` is a Span, or an inline atom (a laid-out child of a Text),
  /// resync the Text that owns it. Called after a property write; no-op for
  /// everything else, so callers need not check.
  pub fn sync_span_parent(&mut self, node_id: u64) {
    let Some(node) = self.try_node(node_id) else {
      return;
    };
    if matches!(node.kind, ElementKind::Span(_)) {
      self.sync_text(node_id);
    } else if let (true, Some(parent)) = (node.has_layout(), node.parent) {
      if matches!(self.try_node(parent).map(|n| &n.kind), Some(ElementKind::Text(_))) {
        self.sync_text(parent);
      }
    }
  }

  pub fn invalidate_cache(&mut self, node_id: u64) {
    // The pass may re-solve a resizing node's children: lay them out
    // against the painted box again whatever its size.
    for last in self.resizing.values_mut() {
      *last = None;
    }
    let mut current = Some(node_id);
    while let Some(id) = current {
      let element = self.node_mut(id);
      let Some(layout) = &mut element.layout else {
        // Of the layout-less kinds, only a span passes the invalidation
        // through: its text feeds the parent paragraph's measurement. Anything
        // else is a detached node, and a detached subtree can never alter
        // layout, so the attached ancestors' caches stay valid.
        current = match element.kind {
          ElementKind::Span(_) => element.parent,
          _ => None,
        };
        continue;
      };
      if layout.cache.is_empty() {
        break;
      }
      layout.cache.clear();
      crate::rendertree::counters::note_dirtied();
      current = element.parent;
    }
  }

  /// GPU-side content changed behind these texture ids - target re-renders,
  /// uploads, copies, camera frames - with no tree damage of their own
  /// (Context::take_content_changes is the source), each in full or inside
  /// rectangles of its own pixels. Live texture references need nothing to
  /// show it: the resubmitted display list samples the fresh pixels at the
  /// raster flush. Two things follow from it.
  ///
  /// Window damage, for partial repaint: every texture element showing a
  /// changed id shows new pixels, tree damage or not, on the present-only
  /// reuse path too. A full change damages the node. A change inside
  /// rectangles damages only what the node shows of them
  /// (`content_extent`), and the node where that is not known. Under
  /// Recording boundaries alone the same holds where the node shows now,
  /// composed up the boundaries' frames (`content_reach`), and a full change
  /// damages the node's drawn box there, not the boundary. Under a snapshot
  /// boundary, or where a map on the way is not known, the node is the
  /// outermost boundary above it, damaged whole (`content_reach` says why).
  ///
  /// Baked pixels, the one consumer that goes stale. Two reference shapes,
  /// two costs: a texture element under a snapshot boundary is IN the bake
  /// and re-rasterizes (`invalidate_paint`), as it is in the snapshot a
  /// boundary switched off keeps valid for the switch back, which is then
  /// marked stale once (`content_reach`); a boundary shader sampling the
  /// id as an extra input only needs its pass re-run over the still-valid
  /// snapshot, so it gets the params-write treatment (`mark_shader_dirty` +
  /// Compose damage: ancestor recordings repaint, the bake survives). Bumps
  /// the revision only on such a hit: a frame whose GPU writes touch no
  /// snapshot boundary keeps the present-only reuse path. Returns whether
  /// anything was invalidated.
  ///
  /// A shader element sampling a changed id as an input is simpler: Paint
  /// damage on the whole node (`apply_damage`), which re-records it and the
  /// recordings and bakes above it, and moves the revision.
  ///
  /// Under a frozen node (Element::frozen) nothing shows the change: its
  /// held picture keeps the old pixels. The content hit is dropped (no
  /// window damage), a bake hit's walk sets the stale marks up to the frozen
  /// node and stops there, and a shader hit on a view inside it stops there
  /// too. None of them moves the revision or counts in the return value, so
  /// a video in a frozen tile costs no frame. The frozen node's own shader
  /// inputs stay live: their hit re-runs its pass.
  pub fn texture_content_changed(&mut self, changes: &DirtySet) -> bool {
    if changes.is_empty() {
      return false;
    }
    let mut bake_hits: Vec<u64> = Vec::new();
    let mut shader_hits: Vec<u64> = Vec::new();
    // Shader elements whose inputs changed: the whole node is paint damage.
    let mut paint_hits: Vec<u64> = Vec::new();
    // Per node showing a changed id: the node whose extent stands for its
    // pixels, with the window extent the change stays inside; None is that
    // whole node.
    let mut content_hits: Vec<(u64, Option<cull::Extent>)> = Vec::new();
    for &id in &self.texture_referencers {
      let Some(element) = self.nodes.get(&id) else { continue };
      match &element.kind {
        ElementKind::Texture(t) => {
          if let Some(tex) = t.texture_id.filter(|t| changes.contains(t)) {
            let reach = self.content_reach(id, t, tex);
            if reach.frozen {
              if reach.baked {
                bake_hits.push(id);
              }
              continue;
            }
            let shown = match (changes.rects(&tex), reach.placed) {
              (Some(rects), Some((shown, map))) => shown.window_extent(&map, rects.rects()),
              (None, Some((shown, map))) if reach.bounded => Some(shown.drawn_extent(&map)),
              _ => None,
            };
            let extent = shown.and_then(|shown| self.content_extent(reach.node, shown));
            content_hits.push((reach.node, extent));
            if reach.baked {
              bake_hits.push(id);
            }
          }
        }
        // A shader element samples its inputs as it draws: the whole node is
        // the damage, and a recording or bake over it goes with it.
        ElementKind::Shader(s) => {
          if s.input_ids().any(|t| changes.contains(&t)) {
            paint_hits.push(id);
          }
        }
        // The shader only runs on the view's OWN snapshot boundary (declared
        // without one it is ignored with a warning), so ancestor boundaries
        // are irrelevant here.
        ElementKind::View(v) => {
          if element.repaint_boundary == BoundaryMode::Snapshot
            && v.shader.as_ref().is_some_and(|s| s.textures.iter().any(|b| changes.contains(&b.id)))
          {
            shader_hits.push(id);
          }
        }
        _ => {}
      }
    }
    for (node, extent) in content_hits {
      match extent {
        Some(extent) => self.damage.note_area(extent),
        None => self.note_damage(node),
      }
    }
    let mut painted = false;
    for id in paint_hits {
      painted |= !self.apply_damage_walk(id, Damage::Paint);
    }
    if bake_hits.is_empty() && shader_hits.is_empty() {
      return painted;
    }
    let mut baked = false;
    for id in &bake_hits {
      baked |= !self.invalidate_paint(*id);
    }
    if baked {
      self.bump_revision();
    }
    let mut shaded = false;
    for id in shader_hits {
      if let Some(element) = self.try_node(id) {
        if let ElementKind::View(v) = &element.kind {
          v.mark_shader_dirty();
        }
      }
      shaded |= !self.apply_damage_walk(id, Damage::Compose);
    }
    baked || shaded || painted
  }

  // One walk up from texture node `node_id` (`texture`), showing
  // `texture_id`, for the facts a content change needs (`ContentReach`).
  //
  // The node whose extent stands for the texture's pixels in a damage
  // resolve is the outermost node on it or above it that is a repaint
  // boundary; the node itself under none. That extent is current: the
  // outermost boundary's own is written by its parent's loop on every
  // walk, where a replayed recording is not walked and the extents under
  // it are those of the walk that recorded it.
  //
  // Where the texture shows now, when that is known: the box frame's map
  // to the window. Under no boundary, the one the last walk built it with
  // (`Shown`). Under Recording boundaries alone, composed up their frames
  // (cull::RecordingFrame): the build's map to the frame of the nearest
  // boundary, each boundary's map to the next one's, then the outermost
  // one's to the window, every boundary frame as the last walk reaching it
  // wrote it. That holds wherever the boundaries moved or scrolled since:
  // a recording is fixed inside its frame, and its replay draws it there.
  // Each link must name the boundary the walk finds next; a link to
  // another (a capture's walk built the node outside the recording that
  // replays, a boundary came or went) breaks the chain, and the outermost
  // node is damaged whole. So does a snapshot boundary on the way (its
  // raster is resampled, maybe shaded, at composite).
  //
  // Baked is the nearest snapshot boundary's word: boundary MODE, not cache
  // presence (a declared boundary that has not baked yet has nothing
  // stale, the invalidation is a no-op then, and mode is plain element
  // state). A boundary whose own vended texture (`snapshot_texture`) is
  // the changed id does not count: its rasterization IS the change, and
  // invalidating it would re-rasterize every frame. A node switched off a
  // snapshot boundary that holds a VALID snapshot for the switch back
  // (Element::holds_off_snapshot) counts as baked too, on the same terms:
  // it paints inline, but its kept pixels hold the old content. The hit
  // marks it stale, so a texture that changes every frame counts once.
  //
  // Frozen is whether a frozen node (Element::frozen) is on the way, whose
  // held picture shows none of the change (`texture_content_changed`).
  //
  // A snapshot boundary over the texture limit paints as if it had none,
  // yet counts here by its mode (not Element::snapshot_raster_root): it
  // breaks the chain and counts as baked, so the outermost node is damaged
  // whole: more damage than its inline paint needs, the safe direction.
  fn content_reach(&self, node_id: u64, texture: &Texture, texture_id: u64) -> ContentReach {
    let shown = texture.shown.get();
    let mut reach = ContentReach { node: node_id, baked: false, placed: None, bounded: false, frozen: false };
    let mut snapshot_seen = false;
    // A snapshot on the way, or a broken chain: the map is not known.
    let mut lost = shown.is_none();
    // The chain so far: the box frame's map to the frame of `within`, the
    // boundary the walk must meet next, and to the window once it is None.
    let mut map = shown.and_then(|s| s.to_frame);
    let mut within = shown.and_then(|s| s.within);
    let frames = self.recording_frames.borrow();
    let mut current = Some(node_id);
    while let Some(id) = current {
      let Some(element) = self.try_node(id) else { break };
      if !matches!(element.repaint_boundary, BoundaryMode::None) {
        reach.node = id;
      }
      reach.frozen |= element.frozen();
      match element.repaint_boundary {
        BoundaryMode::Recording => {
          reach.bounded = true;
          match frames.get(&id) {
            Some(frame) if !lost && within == Some(id) => {
              // On to the next boundary's frame, or to the window from
              // the outermost one.
              let next = if frame.within.is_some() { frame.to_within } else { frame.to_window };
              map = map.zip(next).map(|(m, f)| m.then(&f));
              within = frame.within;
            }
            _ => lost = true,
          }
        }
        BoundaryMode::Snapshot => {
          lost = true;
          if !snapshot_seen {
            snapshot_seen = true;
            reach.baked = element.snapshot_texture_id.get() != Some(texture_id);
          }
        }
        BoundaryMode::None => {
          let kept_valid = matches!(&*element.paint_cache.borrow(), Some(PaintCache::Snapshot(snap)) if snap.valid);
          if kept_valid && element.snapshot_texture_id.get() != Some(texture_id) {
            reach.baked = true;
          }
        }
      }
      current = element.parent;
    }
    if !lost && within.is_none() {
      reach.placed = shown.zip(map);
    }
    reach
  }

  // `shown`, the window extent of what texture node `node_id`'s draw shows
  // of a change, cut to the extent of `reach_node`, the node that stands for
  // its pixels (`content_reach`): the node itself, or the outermost
  // Recording boundary above it, whose extent the last walk wrote. None
  // where that extent is not bounded, and the whole node is damaged.
  fn content_extent(&self, reach_node: u64, shown: cull::Extent) -> Option<cull::Extent> {
    let cull::Extent::Bounded(own) = self.try_node(reach_node)?.last_extent.get() else {
      return None;
    };
    match shown {
      cull::Extent::Bounded(r) => Some(r.intersection(&own).map_or(cull::Extent::Empty, cull::Extent::Bounded)),
      extent => Some(extent),
    }
  }

  /// Texture registry ids referenced by any live element, attached or
  /// detached (a detached node can be re-inserted, so its reference counts):
  /// texture elements' sources, shader elements' inputs and boundary
  /// shaders' extra sampler inputs.
  /// Used by the deferred-destroy sweep to decide which pending ids are
  /// reclaimable, and (through `shown_texture_ids`) by the video upload
  /// gate; called only while destroys are pending or a YUV texture exists,
  /// so it stays off the per-frame path otherwise.
  pub fn referenced_texture_ids(&self) -> HashSet<u64> {
    let mut ids = HashSet::new();
    for element in self.texture_referencers.iter().filter_map(|id| self.nodes.get(id)) {
      match &element.kind {
        ElementKind::Texture(t) => {
          if let Some(id) = t.texture_id {
            ids.insert(id);
          }
        }
        ElementKind::Shader(s) => ids.extend(s.input_ids()),
        ElementKind::View(v) => {
          if let Some(shader) = &v.shader {
            ids.extend(shader.textures.iter().map(|b| b.id));
          }
        }
        _ => {}
      }
    }
    ids
  }

  /// Texture registry ids something in the tree samples: the
  /// `referenced_texture_ids` plus the window shader's sampler inputs.
  /// What decides whether a video texture's frames are uploaded
  /// (`Context::note_shown_video`); called per frame only while a YUV
  /// texture exists.
  pub fn shown_texture_ids(&self) -> HashSet<u64> {
    let mut ids = self.referenced_texture_ids();
    if let Some(ElementKind::Window(w)) = self.root.and_then(|root| self.nodes.get(&root)).map(|e| &e.kind) {
      if let Some(shader) = &w.shader {
        ids.extend(shader.textures.iter().map(|b| b.id));
      }
    }
    ids
  }
}

// Where one node of the invalidate_paint walk sends it: up to the parent
// (None at the top), or nowhere past a frozen node.
enum PaintStep {
  Up(Option<u64>),
  Frozen,
}

// What one walk up from a texture node finds (`RenderTree::content_reach`):
// the node whose extent stands for the texture's pixels, whether a
// snapshot boundary bakes them, where the node shows now when that is
// known (its draw, and its box frame's map to the window), whether a
// Recording boundary is on the way, and whether a frozen node is.
struct ContentReach {
  node: u64,
  baked: bool,
  placed: Option<(Shown, euclid::default::Transform2D<f32>)>,
  bounded: bool,
  frozen: bool,
}

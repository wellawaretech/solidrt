//! Observed nodes: what a layout pass and a frame's motion did to the nodes
//! whose handlers asked for it (`EventInterest::RESIZE`, `SCROLL`). The tree
//! keeps what it last reported per node and answers with what differs; the
//! embedder decides when to ask and whom to tell. Only observed nodes are
//! looked at: a tree with none pays a flag check per solved box.

use super::{NodeMap, NodeSet, RenderTree};
use crate::rendertree::{EventInterest, Size, Vector};

/// One change to an observed node since the last report.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Observation {
  /// The scroll offset the view is painted at.
  Scroll { node: u64, offset: Vector },
  /// The size of the node's layout box (`RenderTree::layout_box`).
  Resize { node: u64, size: Size },
}

/// The registry of the observed nodes, with what was last reported.
#[derive(Default)]
pub(super) struct Observed {
  // RESIZE nodes: the size last reported, None before the first layout.
  sizes: NodeMap<Option<Size>>,
  // RESIZE nodes a layout pass has solved since they were last compared.
  // Filled at the one seam a solved box is written
  // (layout/context.rs set_unrounded_layout).
  relaid: NodeSet,
  // SCROLL nodes: the offset last reported. Compared as they are: an
  // offset has many writers (a track, a property, a shift) and an app has
  // few scrollers.
  offsets: NodeMap<Vector>,
}

// Whether a value is the one last reported. NaN counts as itself, unlike in a
// float compare: a value that never equals its report is news in every round
// of every frame.
fn told(last: f32, now: f32) -> bool {
  last == now || (last.is_nan() && now.is_nan())
}

impl RenderTree {
  /// Keep the registry in step with `id`'s interest. What the node has when
  /// it is first observed is not a change: a laid-out node reports its next
  /// size, a view already shown its next offset. A node not laid out yet
  /// reports its first size, and a view not shown yet a first offset other
  /// than zero, whichever way its properties and its handlers were ordered.
  pub(super) fn observe(&mut self, id: u64, listens: EventInterest) {
    if !listens.has(EventInterest::RESIZE) {
      self.observed.sizes.remove(&id);
      self.observed.relaid.remove(&id);
    } else if !self.observed.sizes.contains_key(&id) {
      let size = self.layout_box(id).map(|b| b.size);
      self.observed.sizes.insert(id, size);
    }
    if !listens.has(EventInterest::SCROLL) {
      self.observed.offsets.remove(&id);
    } else if !self.observed.offsets.contains_key(&id) {
      let shown = self.try_node(id).is_some_and(|el| el.lifecycle.painted.get());
      let offset = if shown { self.scroll_offset(id).unwrap_or_default() } else { Vector::zero() };
      self.observed.offsets.insert(id, offset);
    }
  }

  /// Drop a freed node.
  pub(super) fn forget_observed(&mut self, id: u64) {
    self.observed.sizes.remove(&id);
    self.observed.relaid.remove(&id);
    self.observed.offsets.remove(&id);
  }

  /// A layout pass solved the box of a node that observes its size.
  pub(crate) fn note_relaid(&mut self, id: u64) {
    self.observed.relaid.insert(id);
  }

  /// Whether the node is on screen as far as the tree's structure says: it
  /// has a box and is linked up to the root, with nothing on its way out
  /// above it. The one that is not keeps its change until it is again.
  fn observable(&self, id: u64) -> bool {
    if !self.try_node(id).and_then(|el| el.layout.as_ref()).is_some_and(|layout| layout.laid_out) {
      return false;
    }
    let mut cursor = id;
    loop {
      let Some(el) = self.try_node(cursor) else { return false };
      if el.lifecycle.exiting {
        return false;
      }
      match el.parent {
        Some(parent) => cursor = parent,
        None => return self.root == Some(cursor),
      }
    }
  }

  fn scrolled(&self) -> impl Iterator<Item = (u64, Vector)> + '_ {
    self.observed.offsets.iter().filter_map(|(&id, last)| {
      let offset = self.scroll_offset(id)?;
      (!(told(last.x, offset.x) && told(last.y, offset.y)) && self.observable(id)).then_some((id, offset))
    })
  }

  fn resized(&self) -> impl Iterator<Item = (u64, Size)> + '_ {
    self.observed.relaid.iter().filter_map(|&id| {
      let size = self.layout_box(id)?.size;
      let last = self.observed.sizes.get(&id).copied().flatten();
      let same = last.is_some_and(|last| told(last.width, size.width) && told(last.height, size.height));
      (!same && self.observable(id)).then_some((id, size))
    })
  }

  /// Whether `observations` has something to report.
  pub fn has_observations(&self) -> bool {
    self.scrolled().next().is_some() || self.resized().next().is_some()
  }

  /// What changed for the observed nodes since it was last reported: the
  /// scroll offsets first, then the sizes, each in the order the nodes were
  /// created. Call after a layout pass, and pass each one to
  /// `report_observation` ahead of telling anybody. A node that is hidden,
  /// not mounted or on its way out is not in it; what changed for it
  /// meanwhile is, once it shows again.
  pub fn observations(&mut self) -> Vec<Observation> {
    let mut scrolled: Vec<(u64, Vector)> = self.scrolled().collect();
    let mut resized: Vec<(u64, Size)> = self.resized().collect();
    scrolled.sort_unstable_by_key(|&(id, _)| id);
    resized.sort_unstable_by_key(|&(id, _)| id);
    // A box solved again at the size last reported needs no second look.
    if !self.observed.relaid.is_empty() {
      let mut relaid = std::mem::take(&mut self.observed.relaid);
      relaid.retain(|&id| !self.observable(id));
      relaid.extend(resized.iter().map(|&(id, _)| id));
      self.observed.relaid = relaid;
    }
    let scrolls = scrolled.into_iter().map(|(node, offset)| Observation::Scroll { node, offset });
    let resizes = resized.into_iter().map(|(node, size)| Observation::Resize { node, size });
    scrolls.chain(resizes).collect()
  }

  /// Count `observation` as reported, and answer whether to tell the node's
  /// handler. False when a handler told before it took the node out, or took
  /// its interest away: it is not told then, and what changed for it waits
  /// until it shows again.
  pub fn report_observation(&mut self, observation: &Observation) -> bool {
    let (Observation::Scroll { node, .. } | Observation::Resize { node, .. }) = *observation;
    if !self.observable(node) {
      return false;
    }
    match *observation {
      Observation::Scroll { offset, .. } => match self.observed.offsets.get_mut(&node) {
        Some(last) => *last = offset,
        None => return false,
      },
      Observation::Resize { size, .. } => match self.observed.sizes.get_mut(&node) {
        Some(last) => {
          *last = Some(size);
          self.observed.relaid.remove(&node);
        }
        None => return false,
      },
    }
    true
  }

  /// Have a node measured again though nothing about it changed: the next
  /// layout pass solves it and its ancestors, and the children it holds
  /// answer from their caches. For an embedder that lays out until its
  /// handlers settle, where one of them has to see the result once more.
  /// False for an id that is not in the tree.
  pub fn request_layout(&mut self, id: u64) -> bool {
    let known = self.try_node(id).is_some();
    if known {
      self.invalidate_cache(id);
    }
    known
  }

  /// Whether a layout pass would solve anything: a write since the last one
  /// reached the root (`invalidate_cache` clears up to it), or the children
  /// of a resizing node wait for a layout against its painted box. False
  /// with no root.
  pub fn layout_dirty(&self) -> bool {
    let Some(root) = self.root.and_then(|id| self.try_node(id)) else { return false };
    let stale = root.layout.as_ref().is_some_and(|layout| layout.cache.is_empty());
    stale || self.resizing.values().any(Option::is_none)
  }
}

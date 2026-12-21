//! Partial repaint, UI side (okf/done/partial-repaint.md): the ledger that
//! accumulates per-node damage between frames and resolves it into a
//! frame's FrameDamage. One owner: both resolution paths - the paint walk
//! (composite::paint_phase) and the walk-less reuse path
//! (composite::resolve_reuse_damage) - end in a `resolve_*` here, so the
//! backdrop widening always runs before the window clamp by construction,
//! not by call-site convention.

use crate::rendertree::cull;
use crate::rendertree::tree::NodeSet;
use crate::rendertree::{BackdropRegion, FrameDamage, Rect};

// Damage accumulation cap: past this many damaged nodes in one frame the
// frame is treated as fully damaged instead of paying per-node rect math (a
// resize-scale relayout damages nearly every node, and a near-window union
// is worth no less than a full repaint).
const MAX_DAMAGED_NODES: usize = 256;

/// The tree's damage state. Accumulation: every damage and structural
/// mutation path funnels into `note` (RenderTree::note_damage); a resolve
/// drains it with `take` and settles the union through `resolve_walk` or
/// `resolve_reuse`.
pub(crate) struct DamageLedger {
  // Nodes whose on-screen pixels may differ from the last painted frame;
  // resolved against the elements' last_extent cells by the caller.
  damaged: NodeSet,
  // Window rectangles (logical px) whose pixels may differ, noted already
  // resolved: the part of a texture node a content change stayed inside
  // (RenderTree::texture_content_changed), smaller than the node's extent.
  damaged_area: cull::Extent,
  damaged_full: bool,
  // The damage the last painted frame resolved to, for stats and the
  // raster pass. A reuse frame does not write it: nothing was painted.
  frame_damage: FrameDamage,
  // Backdrop-filter regions as of the last paint walk (window space + blur
  // reach). Both resolves widen any damage rect touching one to the whole
  // panel and the blur's reach past it, walk or no walk.
  backdrop_regions: Vec<BackdropRegion>,
}

impl DamageLedger {
  /// Starts fully damaged: nothing has been painted yet.
  pub(crate) fn new() -> Self {
    Self {
      damaged: NodeSet::default(),
      damaged_area: cull::Extent::Empty,
      damaged_full: true,
      frame_damage: FrameDamage::Full,
      backdrop_regions: Vec::new(),
    }
  }

  /// Note that a node's on-screen pixels may differ from the last painted
  /// frame; past the cap the frame degrades to full damage.
  pub(crate) fn note(&mut self, id: u64) {
    if self.damaged_full {
      return;
    }
    if self.damaged.len() >= MAX_DAMAGED_NODES {
      self.all();
      return;
    }
    self.damaged.insert(id);
  }

  /// Note that the pixels inside `area`, a window extent as of the last
  /// paint walk, may differ from the last painted frame: damage smaller
  /// than any node's extent. A node that moved since that walk carries its
  /// own damage: its old extent, from its cell or, under a Recording
  /// boundary that moved since it recorded, the outermost Recording
  /// boundary's above it (composite::damaged_extent), and its new one, which together cover
  /// the area where it was and where it is.
  pub(crate) fn note_area(&mut self, area: cull::Extent) {
    if self.damaged_full {
      return;
    }
    self.damaged_area = self.damaged_area.union(area);
  }

  /// Degrade the frame being accumulated to full damage (resize, re-root).
  pub(crate) fn all(&mut self) {
    self.damaged_full = true;
    self.damaged.clear();
    self.damaged_area = cull::Extent::Empty;
  }

  /// Drain the accumulated damage for the frame being resolved: the damaged
  /// node ids, the window area noted beside them, and whether the frame is
  /// fully damaged regardless of both.
  pub(crate) fn take(&mut self) -> (Vec<u64>, cull::Extent, bool) {
    let full = self.damaged_full;
    self.damaged_full = false;
    let area = std::mem::replace(&mut self.damaged_area, cull::Extent::Empty);
    (self.damaged.drain().collect(), area, full)
  }

  /// The damage the last painted frame resolved to (`resolve_walk` writes it).
  pub(crate) fn frame_damage(&self) -> FrameDamage {
    self.frame_damage
  }

  /// The backdrop regions as of the last paint walk (`resolve_walk` adopts
  /// them), which a reuse frame keeps too.
  pub(crate) fn backdrop_regions(&self) -> &[BackdropRegion] {
    &self.backdrop_regions
  }

  /// Resolve a paint walk's damage union: adopt the walk's fresh backdrop
  /// regions, widen by them, clamp to the window, and record the result as
  /// the painted frame's damage.
  pub(crate) fn resolve_walk(
    &mut self,
    damage: cull::Extent,
    full: bool,
    regions: Vec<BackdropRegion>,
    window: Rect,
  ) -> FrameDamage {
    self.backdrop_regions = regions;
    let resolved = self.resolve(damage, full, window);
    self.frame_damage = resolved;
    resolved
  }

  /// Resolve WITHOUT a walk (the present-only reuse path): the tree is
  /// unchanged, so the retained regions from the last walk still hold.
  /// `frame_damage` keeps the last painted frame's value.
  pub(crate) fn resolve_reuse(&self, damage: cull::Extent, full: bool, window: Rect) -> FrameDamage {
    self.resolve(damage, full, window)
  }

  fn resolve(&self, damage: cull::Extent, full: bool, window: Rect) -> FrameDamage {
    clamp_damage(expand_damage_for_backdrops(damage, &self.backdrop_regions), full, window)
  }
}

// A backdrop panel re-filters what lies beneath it, so a change within the
// blur's reach of a panel changes the panel's own pixels too - the repaint
// rect must grow to cover the whole panel, or the blit leaves its edge
// stale. And past the panel by the blur's reach: a patch draws nothing
// outside itself (the rig's clip leaves cleared pixels there, the patch
// layer ends there), and a patch whose edge is the panel's draws the
// panel's edge pixels unlike a whole frame does (a band at the panel's
// edges, packages/2d/tests/target-damage.test.tsx, backdrop case). Grown
// by the reach, the patch's edge stays clear of the panel, and every pixel
// the blur can read is drawn inside the patch. An unmappable region
// (non-2D transform) makes any damage full-frame rather than risking that.
// Iterates because one panel's growth can reach another; bounded by the
// region count.
pub(crate) fn expand_damage_for_backdrops(damage: cull::Extent, regions: &[BackdropRegion]) -> cull::Extent {
  if regions.is_empty() {
    return damage;
  }
  let mut current = match damage {
    cull::Extent::Bounded(r) => r,
    other => return other,
  };
  if regions.iter().any(Option::is_none) {
    return cull::Extent::Unbounded;
  }
  for _ in 0..regions.len() {
    let mut grew = false;
    for entry in regions {
      let Some((region, reach)) = entry else { continue };
      let read = region.inflate(*reach, *reach);
      if current.intersects(&read) && !current.contains_rect(&read) {
        current = current.union(&read);
        grew = true;
      }
    }
    if !grew {
      break;
    }
  }
  cull::Extent::Bounded(current)
}

// A resolved damage union cut to the window and to the FrameDamage form.
fn clamp_damage(damage: cull::Extent, full: bool, window_rect: Rect) -> FrameDamage {
  if full {
    return FrameDamage::Full;
  }
  match damage {
    cull::Extent::Empty => FrameDamage::None,
    cull::Extent::Unbounded => FrameDamage::Full,
    cull::Extent::Bounded(r) => match r.intersection(&window_rect) {
      // Damage entirely outside the window changes no visible pixel.
      None => FrameDamage::None,
      Some(clamped) if clamped.contains_rect(&window_rect) => FrameDamage::Full,
      Some(clamped) => FrameDamage::Rect(clamped),
    },
  }
}

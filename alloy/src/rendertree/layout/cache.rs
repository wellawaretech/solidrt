// A node's layout cache: taffy's `Cache`, with the measure entries of a
// node that reads its parent's height kept per parent height.
//
// taffy's `Cache::get` answers a size-only (measure) lookup from an entry
// made under another parent height: its measure comparison takes the
// parent's width alone (okf/upstream/taffy-measure-cache-ignores-parent-height.md).
// A node whose `height`, `min-height` or `max-height` resolves against the
// parent's height (reads_parent_height) measures differently under another
// one, so its container would get a stale size after a write that changed
// only the height it is measured under. Such a node keeps one taffy `Cache`
// per parent height for its measure entries; taffy's own rules (the mode,
// the axis guard, the eviction, the margin-collapse rule) stay taffy's.
//
// The final layout stays one entry per node: a final hit skips the node's
// algorithm, so its children keep the boxes the pass that made the entry
// wrote, and only the newest final entry matches them. Its key holds the
// parent's height exactly when the node reads it: a node that does not is
// keyed without it, so a child whose box did not change answers from its
// cache when its container grows, and a sibling that is a container is not
// run again.

use std::sync::atomic::{AtomicU64, Ordering};
use taffy::tree::{Cache, LayoutInput, LayoutOutput};
use taffy::{RunMode, Size};

/// The parent heights a reader keeps measure entries for, least recently
/// used out first. A pass asks under two (none and the solved one); two
/// more keep the previous frame's while a height animates. An eviction
/// costs a measure, never a wrong answer, and allocates nothing: the new
/// entry takes the evicted one's slot.
pub(crate) const MEASURE_PARENT_HEIGHTS: usize = 4;

// The measure entries of a reader under one parent height.
struct HeightEntry {
  // The parent height, by its bits: `None` (indefinite) is a height of its own.
  height: Option<u32>,
  cache: Cache,
  // When the entry was last hit or stored into, against the other entries'
  // stamps: one past the newest. Atomic because `get` takes `&self`
  // (taffy's `CacheTree`); only written with plain Relaxed stores, so a
  // racing write can at worst lose a recency hint, as with taffy's own
  // recently-used flags. 64 bits, so the stamps never wrap in a run.
  used: AtomicU64,
}

#[derive(Default)]
pub struct LayoutCache {
  // The final layout, and the measure entries of a node that does not read
  // its parent's height.
  base: Cache,
  // The measure entries of a node that reads its parent's height, one
  // `Cache` per parent height, at most MEASURE_PARENT_HEIGHTS.
  by_parent_height: Vec<HeightEntry>,
  // Whether the node reads its parent's height, as `store` was told: every
  // entry held was made under one style, since a style write clears the
  // node's cache (layout damage, RenderTree::invalidate_cache). So a lookup,
  // which runs for every node a pass asks, does not evaluate the style.
  reads_parent_height: bool,
}

// A parent height as the per-height entries key it.
fn height_key(input: &LayoutInput) -> Option<u32> {
  input.parent_size.height.map(f32::to_bits)
}

// A final layout's input with the parent's height cleared, the key of a
// node that does not read it. taffy's measure entries compare the parent's
// width alone already.
fn without_parent_height(input: &LayoutInput) -> Option<LayoutInput> {
  if input.run_mode != RunMode::PerformLayout || input.parent_size.height.is_none() {
    return None;
  }
  Some(LayoutInput { parent_size: Size { width: input.parent_size.width, height: None }, ..*input })
}

impl LayoutCache {
  pub fn new() -> Self {
    Self::default()
  }

  // Marks `index` as the most recently used entry.
  fn touch(&self, index: usize) {
    let newest = self.by_parent_height.iter().map(|e| e.used.load(Ordering::Relaxed)).max().unwrap_or(0);
    self.by_parent_height[index].used.store(newest + 1, Ordering::Relaxed);
  }

  /// The cached layout for `input`, if any.
  #[inline]
  pub fn get(&self, input: &LayoutInput) -> Option<LayoutOutput> {
    if !self.reads_parent_height {
      return match without_parent_height(input) {
        Some(key) => self.base.get(&key),
        None => self.base.get(input),
      };
    }
    if input.run_mode != RunMode::ComputeSize {
      return self.base.get(input);
    }
    let height = height_key(input);
    let index = self.by_parent_height.iter().position(|e| e.height == height)?;
    let out = self.by_parent_height[index].cache.get(input);
    if out.is_some() {
      self.touch(index);
    }
    out
  }

  /// Stores `output` for `input`. `reads_parent_height` is whether the
  /// node's style reads its parent's height (the same for every entry until
  /// a `clear`). A reader's measure under a parent height it has no entry
  /// for takes a new one, or at the bound the least recently used one,
  /// cleared.
  #[inline]
  pub fn store(&mut self, input: &LayoutInput, reads_parent_height: bool, output: LayoutOutput) {
    debug_assert!(
      self.is_empty() || self.reads_parent_height == reads_parent_height,
      "a style write that reads the parent's height differently did not clear the node's layout cache"
    );
    self.reads_parent_height = reads_parent_height;
    if !reads_parent_height {
      match without_parent_height(input) {
        Some(key) => self.base.store(&key, output),
        None => self.base.store(input, output),
      }
      return;
    }
    if input.run_mode != RunMode::ComputeSize {
      self.base.store(input, output);
      return;
    }
    let height = height_key(input);
    if let Some(index) = self.by_parent_height.iter().position(|e| e.height == height) {
      self.touch(index);
      self.by_parent_height[index].cache.store(input, output);
      return;
    }
    // A new height takes a slot only for an entry taffy keeps (it refuses a
    // measure that carries margin-collapse metadata): filled first, then
    // placed, so a refused one evicts nothing.
    let mut cache = Cache::new();
    cache.store(input, output);
    if cache.is_empty() {
      return;
    }
    let entry = HeightEntry { height, cache, used: AtomicU64::new(0) };
    let index = if self.by_parent_height.len() < MEASURE_PARENT_HEIGHTS {
      self.by_parent_height.push(entry);
      self.by_parent_height.len() - 1
    } else {
      let (index, _) = self
        .by_parent_height
        .iter()
        .enumerate()
        .min_by_key(|(_, e)| e.used.load(Ordering::Relaxed))
        .expect("the bound is above zero");
      self.by_parent_height[index] = entry;
      index
    };
    self.touch(index);
  }

  /// Drops every entry, under every parent height.
  pub fn clear(&mut self) {
    self.base.clear();
    self.by_parent_height.clear();
    self.reads_parent_height = false;
  }

  /// No entry under any parent height (taffy's `Cache::is_empty`).
  pub fn is_empty(&self) -> bool {
    self.base.is_empty() && self.by_parent_height.iter().all(|e| e.cache.is_empty())
  }
}

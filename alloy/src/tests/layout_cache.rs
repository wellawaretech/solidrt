// LayoutCache on its own, with inputs made by hand: a node that reads its
// parent's height keeps its measure entries per parent height, its final
// layout stays one entry.

use crate::rendertree::layout::{LayoutCache, MEASURE_PARENT_HEIGHTS};
use taffy::tree::{LayoutInput, LayoutOutput};
use taffy::{AvailableSpace, RunMode, Size, SizingMode};

// A size-only lookup in a 400 wide parent of `parent_height`.
fn measure(parent_height: Option<f32>) -> LayoutInput {
  LayoutInput {
    run_mode: RunMode::ComputeSize,
    sizing_mode: SizingMode::InherentSize,
    parent_size: Size { width: Some(400.0), height: parent_height },
    available_space: Size { width: AvailableSpace::Definite(400.0), height: AvailableSpace::MaxContent },
    ..LayoutInput::HIDDEN
  }
}

// The final layout lookup of the same node.
fn final_layout(parent_height: Option<f32>) -> LayoutInput {
  LayoutInput { run_mode: RunMode::PerformLayout, ..measure(parent_height) }
}

fn sized(width: f32, height: f32) -> LayoutOutput {
  LayoutOutput::from_outer_size(Size { width, height })
}

fn size_of(out: Option<LayoutOutput>) -> Option<Size<f32>> {
  out.map(|o| o.size)
}

#[test]
fn a_reader_measured_under_another_parent_height_misses() {
  let mut cache = LayoutCache::new();
  cache.store(&measure(Some(100.0)), true, sized(54.0, 80.0));
  assert_eq!(size_of(cache.get(&measure(Some(200.0)))), None, "another parent height");
  assert_eq!(size_of(cache.get(&measure(Some(100.0)))), Some(Size { width: 54.0, height: 80.0 }));
  cache.store(&measure(Some(200.0)), true, sized(54.0, 160.0));
  assert_eq!(size_of(cache.get(&measure(Some(100.0)))), Some(Size { width: 54.0, height: 80.0 }));
  assert_eq!(size_of(cache.get(&measure(Some(200.0)))), Some(Size { width: 54.0, height: 160.0 }));
  assert_eq!(size_of(cache.get(&measure(None))), None, "an indefinite height is a height of its own");
}

// What keeps a sibling container from being solved again when only its
// parent's height changed.
#[test]
fn a_node_that_reads_no_height_answers_under_any() {
  let mut cache = LayoutCache::new();
  cache.store(&measure(Some(100.0)), false, sized(54.0, 20.0));
  assert_eq!(size_of(cache.get(&measure(Some(200.0)))), Some(Size { width: 54.0, height: 20.0 }));
  assert_eq!(size_of(cache.get(&measure(None))), Some(Size { width: 54.0, height: 20.0 }));
  // Its final layout too: keyed without the parent's height.
  cache.store(&final_layout(Some(100.0)), false, sized(54.0, 20.0));
  assert_eq!(size_of(cache.get(&final_layout(Some(200.0)))), Some(Size { width: 54.0, height: 20.0 }));
}

// The cache keeps whether its node reads the height from the stores, so a
// lookup does not evaluate the style; a style write that changes it must
// clear the cache first, as layout damage does.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "did not clear the node's layout cache")]
fn a_changed_reading_without_a_clear_is_caught() {
  let mut cache = LayoutCache::new();
  cache.store(&measure(Some(100.0)), true, sized(54.0, 80.0));
  cache.store(&measure(Some(100.0)), false, sized(54.0, 80.0));
}

// A final hit skips the node's algorithm, so its children keep the boxes of
// the pass that made the entry: only the newest final may answer.
#[test]
fn the_final_layout_is_one_entry() {
  let mut cache = LayoutCache::new();
  cache.store(&final_layout(Some(100.0)), true, sized(54.0, 80.0));
  cache.store(&final_layout(Some(200.0)), true, sized(54.0, 160.0));
  assert_eq!(size_of(cache.get(&final_layout(Some(100.0)))), None, "the older final is gone");
  assert_eq!(size_of(cache.get(&final_layout(Some(200.0)))), Some(Size { width: 54.0, height: 160.0 }));
}

#[test]
fn the_oldest_parent_height_goes_first() {
  let mut cache = LayoutCache::new();
  let height = |i: usize| Some(100.0 + i as f32);
  for i in 0..MEASURE_PARENT_HEIGHTS {
    cache.store(&measure(height(i)), true, sized(10.0, i as f32));
  }
  // A hit on the first height keeps it; the second is now the oldest.
  assert!(cache.get(&measure(height(0))).is_some());
  cache.store(&measure(height(MEASURE_PARENT_HEIGHTS)), true, sized(10.0, 0.0));
  assert_eq!(size_of(cache.get(&measure(height(1)))), None, "the least recently used height went");
  for i in (0..=MEASURE_PARENT_HEIGHTS).filter(|&i| i != 1) {
    assert!(cache.get(&measure(height(i))).is_some(), "height {i} stays");
  }
}

// A measure taffy will not keep (it carries margin-collapse metadata) under
// a new height at the bound takes no slot: the heights held stay.
#[test]
fn a_refused_measure_evicts_nothing() {
  let mut cache = LayoutCache::new();
  let height = |i: usize| Some(100.0 + i as f32);
  for i in 0..MEASURE_PARENT_HEIGHTS {
    cache.store(&measure(height(i)), true, sized(10.0, i as f32));
  }
  let refused = LayoutOutput { margins_can_collapse_through: true, ..sized(10.0, 0.0) };
  cache.store(&measure(height(MEASURE_PARENT_HEIGHTS)), true, refused);
  assert!(cache.get(&measure(height(MEASURE_PARENT_HEIGHTS))).is_none(), "not kept");
  for i in 0..MEASURE_PARENT_HEIGHTS {
    assert!(cache.get(&measure(height(i))).is_some(), "height {i} stays");
  }
}

#[test]
fn clear_empties_every_height() {
  let mut cache = LayoutCache::new();
  assert!(cache.is_empty());
  cache.store(&measure(Some(100.0)), true, sized(54.0, 80.0));
  assert!(!cache.is_empty(), "a per-height entry alone");
  cache.clear();
  assert!(cache.is_empty());
  assert!(cache.get(&measure(Some(100.0))).is_none());
}

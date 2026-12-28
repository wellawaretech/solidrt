use flux::heap::{Collection, CollectionCause, Measured};

use crate::overlay::{text, Badge};
use crate::stats::StatsSnapshot;

// The FPS figure the snapshots below carry.
const FPS: u32 = 60;

fn snapshot() -> StatsSnapshot {
  StatsSnapshot { fps: FPS, ..StatsSnapshot::default() }
}

#[test]
fn the_badge_alone_is_its_word_with_no_fps() {
  assert_eq!(text(&snapshot(), None, false, Some(Badge::Muted)), "MUTED");
  assert_eq!(text(&snapshot(), None, false, Some(Badge::Installing)), "INSTALLING");
  assert_eq!(text(&snapshot(), None, false, None), "");
}

#[test]
fn the_hud_shows_the_fps_on_its_first_line() {
  let hud = text(&snapshot(), None, true, None);
  let first = hud.lines().next().expect("a first line");
  assert!(first.ends_with(&format!("{FPS} FPS")), "{hud:?}");
  assert!(!first.starts_with(' '), "{hud:?}");
}

#[test]
fn the_badge_leads_the_huds_first_line() {
  let hud = text(&snapshot(), None, true, Some(Badge::Muted));
  let first = hud.lines().next().expect("a first line");
  assert!(first.starts_with("MUTED "), "{hud:?}");
  assert!(first.ends_with(&format!("{FPS} FPS")), "{hud:?}");
}

#[test]
fn the_hud_shows_the_heap_and_the_last_collection() {
  let mut s = snapshot();
  s.heap.used_bytes = 21 * 1024 * 1024;
  s.heap.collections = 3;
  assert!(text(&s, None, true, None).lines().any(|line| line == "HEAP 21 GC 3"));
  let measured = Some(Measured { ms: 51.8, freed_bytes: 0 });
  s.heap.last = Some(Collection { cause: CollectionCause::Rest, measured });
  assert!(text(&s, None, true, None).lines().any(|line| line == "HEAP 21 GC 3 52ms"));
}

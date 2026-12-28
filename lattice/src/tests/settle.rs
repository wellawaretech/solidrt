use std::time::{Duration, Instant};

use crate::settle::{Drain, DrainEnd, Stopped, Unsettled, DRAIN_POLL, STALL_MAX};

const SECOND: Duration = Duration::from_secs(1);

/// The drain that began with `raster` commands and `sort` re-sorts, and how
/// it ends when each of `reads` is one second after the one before.
fn drained(raster: usize, sort: usize, wall: Option<Duration>, reads: &[(usize, usize)]) -> Result<(), DrainEnd> {
  let start = Instant::now();
  let mut drain = Drain::new(raster, sort, start);
  for (second, (raster, sort)) in (1..).zip(reads) {
    let passed = SECOND * second;
    let left = wall.map(|wall| wall.saturating_sub(passed));
    let pause = drain.wait(*raster, *sort, start + passed, left)?;
    // Never none, which would spin, and never past the cap.
    assert!(!pause.is_zero() && pause <= DRAIN_POLL.min(left.unwrap_or(DRAIN_POLL)), "{pause:?}");
  }
  Ok(())
}

/// Reads enough to pass `STALL_MAX` several times.
const MANY: usize = 40;

#[test]
fn a_thread_that_gets_on_is_waited_for_however_long_it_takes() {
  let raster: Vec<_> = (0..MANY).map(|n| (MANY - n, 1)).collect();
  assert_eq!(drained(MANY + 1, 1, None, &raster), Ok(()));
  let sort: Vec<_> = (0..MANY).map(|n| (1, MANY - n)).collect();
  assert_eq!(drained(1, MANY + 1, None, &sort), Ok(()));
}

#[test]
fn a_thread_that_stands_still_ends_the_wait() {
  let limit = STALL_MAX.as_secs() as usize;
  assert_eq!(drained(9, 0, None, &vec![(9, 0); limit - 1]), Ok(()));
  assert_eq!(drained(9, 0, None, &vec![(9, 0); limit]), Err(DrainEnd::Stalled));
  // Also one that got on before: the time counts from its last command.
  let mut reads = vec![(8, 0); limit];
  assert_eq!(drained(9, 0, None, &reads), Ok(()));
  reads.push((8, 0));
  assert_eq!(drained(9, 0, None, &reads), Err(DrainEnd::Stalled));
}

#[test]
fn a_queue_that_is_fed_as_fast_as_it_drains_does_not_get_on() {
  let reads: Vec<_> = (0..MANY).map(|n| (8 + n % 2, 0)).collect();
  assert_eq!(drained(9, 0, None, &reads), Err(DrainEnd::Stalled));
}

#[test]
fn the_wall_cap_ends_a_wait_that_gets_on() {
  let reads: Vec<_> = (0..MANY).map(|n| (MANY - n, 0)).collect();
  assert_eq!(drained(MANY + 1, 0, Some(STALL_MAX + SECOND), &reads), Err(DrainEnd::Cap));
}

#[test]
fn a_pause_ends_with_the_wall_cap() {
  let start = Instant::now();
  let left = DRAIN_POLL / 2;
  assert_eq!(Drain::new(9, 0, start).wait(9, 0, start, Some(left)), Ok(left));
}

#[test]
fn the_error_names_the_bound_that_ended_the_wait() {
  let left = || Unsettled {
    in_flight: Vec::new(),
    demand: Vec::new(),
    timer_due: false,
    idle_due: false,
    raster_queue: 9,
    sort_queue: 0,
    sort_running: 0,
  };
  assert_eq!(Stopped::Cap(left()).bound(200.0), "within 200 ms of app time");
  assert_eq!(Stopped::Stalled(left()).bound(200.0), "before a thread stood still for 5 s");
}

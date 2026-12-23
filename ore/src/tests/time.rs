// ore::time: the monotonic clock the video codecs release on moves forward
// with the wall of time, on every OS (one arm is unix's, the other the
// rest's).

use std::time::Duration;

use crate::time::monotonic_ns;

/// How long the test sleeps between two readings.
const SLEEP: Duration = Duration::from_millis(2);

#[test]
fn the_monotonic_clock_does_not_go_back() {
  let a = monotonic_ns();
  std::thread::sleep(SLEEP);
  let b = monotonic_ns();
  assert!(b >= a + SLEEP.as_nanos() as i64, "{a} -> {b}");
}

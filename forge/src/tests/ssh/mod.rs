use std::future::Future;
use std::time::Duration;

mod algorithms;
mod channel;
mod channel_end;
mod error;
mod hello;
mod keys;
mod over;
mod quote;
mod real;
mod rekey_peer;
mod session;
mod transport;

/// Longer than any test takes on a machine under load. A test that meets it
/// hangs.
const TEST_MAX: Duration = Duration::from_secs(120);

/// Runs a test on a runtime of its own.
fn run<T>(test: impl Future<Output = T>) -> T {
  let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
  runtime.block_on(async { tokio::time::timeout(TEST_MAX, test).await.expect("the test hangs") })
}

/// The same with a clock that stands still, and goes to the next timer when
/// nothing else is left to do. Only for tests in one runtime, without
/// sockets.
fn run_paused<T>(test: impl Future<Output = T>) -> T {
  let runtime =
    tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build().expect("a runtime");
  runtime.block_on(async {
    // Longer than the timers of the tests.
    tokio::time::timeout(TEST_MAX * 1000, test).await.expect("the test hangs")
  })
}

/// `count` bytes that differ from place to place and from `seed` to `seed`.
fn bytes(count: usize, seed: u32) -> Vec<u8> {
  let mut state = seed.wrapping_mul(2_654_435_761) | 1;
  let next = || {
    // xorshift32
    state ^= state << 13;
    state ^= state >> 17;
    state ^= state << 5;
    state as u8
  };
  std::iter::repeat_with(next).take(count).collect()
}

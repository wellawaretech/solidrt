//! The platform's two clocks. SDL's tick timeline (`ticks_ns`, the instant
//! it counts from, and the instant an event timestamp on it stands for) is
//! what events and camera frames are stamped on; `SDL_GetTicksNS` needs no
//! SDL_Init and is thread safe. The system's monotonic clock
//! (`monotonic_ns`, CLOCK_MONOTONIC on unix) is what the video codecs
//! release pictures on and what the video plane's vsync times are read on.

use sdl3::sys::timer::SDL_GetTicksNS;

/// The instant an SDL event timestamp stands for. SDL stamps events in
/// nanoseconds on its own tick base (the platform's event time where the
/// backend has one, the receipt in the pump otherwise, never later than
/// now); `epoch` is that base as an Instant (see `ticks_epoch`).
pub fn event_instant(epoch: std::time::Instant, timestamp_ns: u64) -> std::time::Instant {
  // Windows is the exception: its event time is the message tick, which
  // moves in steps of the system timer, coarser than the receipt. Input is
  // not batched on a desktop and the pump blocks on the queue, so the
  // receipt is the better reading there.
  if cfg!(target_os = "windows") {
    return std::time::Instant::now();
  }
  (epoch + std::time::Duration::from_nanos(timestamp_ns)).min(std::time::Instant::now())
}

/// Now on SDL's tick timeline, ns since `ticks_epoch`: what SDL stamps
/// camera frames with, and what a session's open is stamped with.
pub fn ticks_ns() -> u64 {
  // SAFETY: SDL_GetTicksNS takes no arguments and only reads the
  // platform's monotonic clock; it is safe from any thread, before or
  // after SDL_Init.
  unsafe { SDL_GetTicksNS() }
}

/// SDL's tick base as an Instant: the instant SDL_GetTicksNS counts from.
pub fn ticks_epoch() -> std::time::Instant {
  let now = std::time::Instant::now();
  let ticks = ticks_ns();
  now.checked_sub(std::time::Duration::from_nanos(ticks)).unwrap_or(now)
}

/// Now on the system's monotonic clock in nanoseconds: CLOCK_MONOTONIC on
/// unix (Android's `System.nanoTime`, which a decoder's
/// `Output::release_at` and the video plane's `vsync_ns` are on), a
/// process-relative monotonic reading elsewhere (only the differences
/// matter there). Any thread.
pub fn monotonic_ns() -> i64 {
  #[cfg(unix)]
  {
    let ts = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    ts.tv_sec as i64 * 1_000_000_000 + ts.tv_nsec as i64
  }
  #[cfg(not(unix))]
  {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as i64
  }
}

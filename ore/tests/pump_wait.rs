//! A blocked windowless wait (`Platform::wait_windowless`, ore's own block
//! on the desktops, where SDL with no video device only polls) is reached
//! from other threads: a `Waker` wake, an SDL event pushed (the platform's
//! event watch), a call through the main-thread bridge and an availability
//! change. `harness = false`: SDL takes the process's main thread for its
//! main-thread calls, and a process holds one platform at a time, so the
//! cases run in sequence on the main thread, each with a platform of its
//! own.

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use ore::availability::{Availability, Facility};
use ore::event::PlatformEvent;
use ore::platform::{Platform, PlatformConfig};

/// A wait that must end early, or run to its timeout: far past what a
/// wake takes on a loaded machine, so "early" is `LONG / 2`.
const LONG: Duration = Duration::from_secs(10);

/// The wait that must run to its timeout, with a call inside it that must
/// run early: "early" is `GOES_ON / 2`.
const GOES_ON: Duration = Duration::from_secs(2);

/// How long a helper thread lets the main thread reach its block before it
/// acts. Not a wait for a thread: an action that lands before the block is
/// seen by the wait's first pump and passes too, it only tests less.
const LET_IT_BLOCK: Duration = Duration::from_millis(200);

fn platform() -> Platform {
  Platform::init(PlatformConfig { app_id: "ore.pump-wait-test", headless: true }).expect("the platform starts")
}

// A helper thread that lets the main thread block, then runs `act`.
fn after_the_block(act: impl FnOnce() + Send + 'static) -> thread::JoinHandle<()> {
  thread::spawn(move || {
    thread::sleep(LET_IT_BLOCK);
    act();
  })
}

fn a_wake_ends_the_wait() {
  let mut platform = platform();
  let waker = platform.waker();
  let helper = after_the_block(move || waker.wake());
  let start = Instant::now();
  platform.wait_windowless(LONG);
  assert!(start.elapsed() < LONG / 2, "the wake did not end the wait");
  helper.join().expect("the waking thread");
}

fn an_sdl_event_pushed_from_a_thread_ends_the_wait() {
  let mut platform = platform();
  let helper = after_the_block(|| {
    let mut event = sdl3::sys::events::SDL_Event::default();
    event.r#type = sdl3::sys::events::SDL_EVENT_USER.0;
    // SAFETY: a valid event for the call; SDL copies it. SDL_PushEvent is
    // safe to call from any thread.
    assert!(unsafe { sdl3::sys::events::SDL_PushEvent(&mut event) }, "SDL takes the event");
  });
  let start = Instant::now();
  platform.wait_windowless(LONG);
  assert!(start.elapsed() < LONG / 2, "the pushed event did not end the wait");
  helper.join().expect("the pushing thread");
}

fn a_bridged_call_runs_at_once_and_the_wait_goes_on() {
  let mut platform = platform();
  let (ran, outcome) = mpsc::channel::<(Instant, Instant, bool)>();
  let helper = after_the_block(move || {
    let queued = Instant::now();
    ore::main_thread::run(move |result| {
      ran.send((queued, Instant::now(), result.is_ok())).ok();
    });
  });
  let start = Instant::now();
  platform.wait_windowless(GOES_ON);
  assert!(start.elapsed() >= GOES_ON, "the wait goes on to its timeout");
  helper.join().expect("the queuing thread");
  let (queued, ran_at, ok) = outcome.try_recv().expect("the bridged call ran inside the wait");
  assert!(ok, "the call ran on the main thread");
  assert!(ran_at.duration_since(queued) < GOES_ON / 2, "the bridged call waited for the timeout");
}

// Runs last: the first availability read starts the probes of the
// facilities that need no window, and some settle later on threads of
// their own (the notify server's answer on Linux), each with a change that
// ends a wait too. So this case waits until the video-encode change comes
// out, and checks that the wait it came out of returned promptly after the
// report.
fn an_availability_change_ends_the_wait_and_comes_out_of_it() {
  assert_eq!(ore::video_codec::encoder_availability(), Availability::Unknown);
  let mut platform = platform();
  // The call forge sets the video-encode fact with: Unknown to Available is
  // a change, queued for the pump.
  let (acted, reported) = mpsc::channel::<Instant>();
  let helper = after_the_block(move || {
    let at = Instant::now();
    ore::video_codec::report_encoder(true);
    acted.send(at).ok();
  });
  let start = Instant::now();
  loop {
    let events = platform.wait_windowless(LONG);
    let returned = Instant::now();
    let changed = events.iter().any(|(event, _)| {
      matches!(event, PlatformEvent::Availability { facility: Facility::VideoEncode, state: Availability::Available })
    });
    if changed {
      let at = reported.recv_timeout(LONG).expect("the report's time");
      assert!(returned.duration_since(at) < LONG / 2, "the change did not end the wait");
      break;
    }
    assert!(start.elapsed() < LONG, "the change never came out of a wait");
  }
  helper.join().expect("the reporting thread");
}

fn main() {
  let cases: [(&str, fn()); 4] = [
    ("a wake ends the wait", a_wake_ends_the_wait),
    ("an SDL event pushed from a thread ends the wait", an_sdl_event_pushed_from_a_thread_ends_the_wait),
    ("a bridged call runs at once and the wait goes on", a_bridged_call_runs_at_once_and_the_wait_goes_on),
    (
      "an availability change ends the wait and comes out of it",
      an_availability_change_ends_the_wait_and_comes_out_of_it,
    ),
  ];
  for (name, case) in cases {
    case();
    println!("test {name} ... ok");
  }
}

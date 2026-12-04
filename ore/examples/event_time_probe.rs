// Probe for okf/done/event-timestamp.md (real sample times): what SDL's
// event timestamp is worth on this platform. For every mouse motion it
// compares the event's timestamp with the receipt (SDL_GetTicksNS when the
// pump hands it out) and reports, after RUN_SECONDS, how far the timestamp
// trails the receipt and in what steps it moves. A timestamp that moves in
// coarse steps (the system timer's tick) is worse than the receipt as a
// sample time. Move the mouse over the window while it runs:
// `cargo run --release -p ore --example event_time_probe`.

use std::collections::BTreeMap;

use ore::time::ticks_ns;
use sdl3::event::Event;

// How long the probe collects, seconds.
const RUN_SECONDS: u64 = 10;
// Window placement and size, so a script can aim a cursor at it.
const WINDOW_POS: i32 = 100;
const WINDOW_SIZE: u32 = 600;
// How long one wait for an event lasts before the deadline is rechecked.
const POLL: std::time::Duration = std::time::Duration::from_millis(100);

fn main() {
  let sdl = sdl3::init().expect("SDL init");
  let video = sdl.video().expect("SDL video");
  let _window = video
    .window("event time probe", WINDOW_SIZE, WINDOW_SIZE)
    .position(WINDOW_POS, WINDOW_POS)
    .build()
    .expect("window");
  let mut pump = sdl.event_pump().expect("event pump");
  let end = ticks_ns() + RUN_SECONDS * 1_000_000_000;
  let mut last: Option<u64> = None;
  // Timestamp steps between consecutive motions, in whole ms -> count.
  let mut steps: BTreeMap<u64, u32> = BTreeMap::new();
  let mut motions = 0u32;
  let mut lag_sum_ms = 0.0f64;
  let mut lag_max_ms = 0.0f64;
  let mut sub_ms = 0u32;
  'run: while ticks_ns() < end {
    let Some(event) = pump.wait_event_timeout(POLL) else { continue };
    let receipt = ticks_ns();
    match event {
      Event::Quit { .. } => break 'run,
      Event::MouseMotion { timestamp, .. } => {
        motions += 1;
        let lag_ms = receipt.saturating_sub(timestamp) as f64 / 1e6;
        lag_sum_ms += lag_ms;
        lag_max_ms = lag_max_ms.max(lag_ms);
        if timestamp % 1_000_000 != 0 {
          sub_ms += 1;
        }
        if let Some(last) = last {
          *steps.entry(timestamp.saturating_sub(last) / 1_000_000).or_default() += 1;
        }
        last = Some(timestamp);
      }
      _ => {}
    }
  }
  println!("Motions: {motions}");
  if motions == 0 {
    return;
  }
  println!("Timestamp behind receipt: mean {:.3} ms, max {:.3} ms", lag_sum_ms / motions as f64, lag_max_ms);
  println!("Timestamps with a sub-millisecond part: {sub_ms}");
  println!("Timestamp step between motions (ms -> count):");
  for (step, count) in steps {
    println!("  {step:>4} -> {count}");
  }
}

//! The GPU gate on a real GL context (alloy/src/gpu_gate.rs): what the app
//! loop does at resign-active, in the background and back in the
//! foreground, driven through the Context's test seams on a stepped run.
//!
//! Verified here:
//!   - frames off (resign-active): a blocking create completes, a frame is
//!     dropped (the window keeps the last picture), and the resume draws
//!     again;
//!   - the pause with the UI thread idle: acknowledged through the nudge,
//!     counted; a fire-and-forget upload and a blocking create sent while
//!     paused are held, not executed, and run in order at the resume;
//!   - the pause with the UI thread inside a batch: no park until the batch
//!     ends, and a create sent meanwhile executes;
//!   - a stop while paused: a blocking request held behind the pause is
//!     answered with an error within the stop's bound, and nothing held
//!     executes.
//!
//! Run: cargo test -p alloy --test gpu_pause

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use alloy::gpu_gate::{self, GateState, GPU_PAUSE_ACK_TIMEOUT};
use alloy::renderer::prelude::*;
use alloy::renderer::{Color, DisplayList, DisplayListBuilder, ISize, Paint, Point, Rect, Size};
use alloy::{SamplerState, TextureFormat};

const FPS: u32 = 60;
// The window, square, in pixels.
const WINDOW: i64 = 64;
// A small RGBA8 texture: the upload and the readback are the point, not
// the size.
const SIDE: u32 = 4;
// How long a held command is watched for not running: long enough that an
// executing raster thread would have run it many times over.
const HELD_WATCH: Duration = Duration::from_millis(100);
// threads.rs RASTER_STOP_DEADLINE: a stop that took this long timed out.
const STOP_DEADLINE: Duration = Duration::from_millis(250);

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn solid(color: [u8; 4]) -> Vec<u8> {
  color.repeat((SIDE * SIDE) as usize)
}

fn create(ctx: &alloy::Context, color: [u8; 4]) -> Result<u64, String> {
  ctx.create_texture_from_pixels(SIDE, SIDE, &solid(color), SamplerState::default(), TextureFormat::Rgba8, None)
}

// The whole window filled with `color`.
fn fill(color: [u8; 4]) -> DisplayList {
  let mut paint = Paint::default();
  let [r, g, b, a] = color.map(|c| c as f32 / 255.0);
  paint.set_color(Color { red: r, green: g, blue: b, alpha: a });
  let mut builder = DisplayListBuilder::new(None);
  builder.draw_rect(&Rect::new(Point::new(0.0, 0.0), Size::new(WINDOW as f32, WINDOW as f32)), &paint);
  builder.build().expect("build the window fill")
}

// The window's center pixel as the last drawn frame left it.
fn window_center(ctx: &alloy::Context) -> [u8; 4] {
  let (width, height, pixels) = ctx.read_window().expect("window readback");
  let i = (((height / 2) * width + width / 2) * 4) as usize;
  [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

fn main() {
  common::fail_on_panic();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "gpu pause probe",
    ISize::new(WINDOW, WINDOW),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  app.run(|ctx, _cmd_tx, _event_rx| {
    let mut frame = 0;
    let mut submit = |color: [u8; 4]| {
      frame += 1;
      ctx.submit(fill(color), alloy::PresentDamage::Full, Vec::new(), Instant::now(), frame).expect("frame submit");
    };
    let id = create(&ctx, RED).expect("texture create");
    let (_, _, pixels) = ctx.read_texture_by_id(id).expect("first readback");
    assert_eq!(pixels, solid(RED), "the texture starts red");
    assert_eq!(gpu_gate::state(), GateState::Open);
    submit(RED);
    assert_eq!(window_center(&ctx), RED, "the window starts red");

    // Resign-active: frames stop, everything else goes on.
    ctx.test_gpu_frames_off();
    assert_eq!(gpu_gate::state(), GateState::FramesOff);
    let start = Instant::now();
    create(&ctx, BLUE).expect("a create while frames are off");
    assert!(start.elapsed() < HELD_WATCH, "a create while frames are off is not held");
    submit(GREEN);
    assert_eq!(window_center(&ctx), RED, "a frame while frames are off is dropped");
    ctx.test_gpu_resume();
    submit(GREEN);
    assert_eq!(window_center(&ctx), GREEN, "frames draw again after the resume");
    assert_eq!(gpu_gate::state(), GateState::Open);
    assert_eq!(ctx.raster_counters().gpu_pauses, 0, "frames off is no pause");
    println!("ok: frames off drops frames and serves a create");

    // The pause, the UI thread idle: the idle raster thread is nudged to its
    // checkpoint and acknowledges.
    assert!(ctx.test_gpu_pause(), "an open gate closes");
    assert!(gpu_gate::wait_closed(GPU_PAUSE_ACK_TIMEOUT), "the pause is acknowledged");
    assert_eq!(gpu_gate::state(), GateState::Closed);
    let paused = ctx.raster_counters();
    assert_eq!(paused.gpu_pauses, 1, "one pause counted");
    println!("ok: the pause is acknowledged");

    // A fire-and-forget upload while paused is held: the queue keeps it
    // (beside the nudge the thread parked with in hand) and no command
    // executes.
    ctx.update_texture(id, &solid(GREEN), 0).expect("upload while paused");
    let queued = ctx.raster_counters().queue;
    std::thread::sleep(HELD_WATCH);
    let held = ctx.raster_counters();
    assert_eq!(held.queue, queued, "the held upload stays queued");
    assert!(held.queue >= 1, "the upload is in the queue");
    assert_eq!(held.cmd_micros, paused.cmd_micros, "no command executed while paused");
    println!("ok: an upload while paused is held ({} commands queued)", held.queue);

    // A blocking create while paused is held too: it returns only once the
    // gate opens, which a helper thread does after watching it stay parked.
    let opener = std::thread::spawn(|| {
      std::thread::sleep(HELD_WATCH);
      let seen = gpu_gate::state();
      gpu_gate::open();
      seen
    });
    let start = Instant::now();
    create(&ctx, BLUE).expect("the held create, answered at the resume");
    let waited = start.elapsed();
    assert_eq!(opener.join().expect("opener thread"), GateState::Closed, "still parked while the create waited");
    assert!(waited >= HELD_WATCH, "the create was held ({waited:?})");

    // The foreground: the held upload ran before the readback queued
    // behind it, and the rebind opens the gate for frames.
    ctx.test_gpu_resume();
    let (_, _, pixels) = ctx.read_texture_by_id(id).expect("readback after the resume");
    assert_eq!(pixels, solid(GREEN), "the held upload ran, in order, before the readback");
    assert_eq!(gpu_gate::state(), GateState::Open);
    let resumed = ctx.raster_counters();
    assert!(resumed.gpu_held_commands >= 2, "the held upload and create are counted");
    println!("ok: the held commands ran at the resume ({} held)", resumed.gpu_held_commands);

    // The pause, the UI thread inside a batch: the raster thread does not
    // park until the batch ends, and a request the batch sends meanwhile
    // executes.
    let busy = Arc::new(AtomicBool::new(true));
    gpu_gate::set_ui_busy_flag(busy.clone());
    assert!(ctx.test_gpu_pause(), "the gate closes again");
    let start = Instant::now();
    create(&ctx, BLUE).expect("a create inside the batch");
    assert!(start.elapsed() < HELD_WATCH, "a create inside the batch is not held");
    assert_eq!(gpu_gate::state(), GateState::Closing, "no park while the batch runs");
    busy.store(false, Ordering::Release);
    assert!(gpu_gate::wait_closed(GPU_PAUSE_ACK_TIMEOUT), "the pause follows the batch's end");
    assert_eq!(gpu_gate::state(), GateState::Closed);
    assert_eq!(ctx.raster_counters().gpu_pauses, 2, "two pauses counted");
    ctx.test_gpu_resume();
    assert_eq!(window_center(&ctx), GREEN, "the window is readable after the resume");
    assert_eq!(gpu_gate::state(), GateState::Open);
    println!("ok: a pause waits for the UI thread's batch");

    // The stop while paused: the parked thread is released into the drain,
    // and a blocking request held behind the pause is answered with an
    // error inside the stop's bound.
    assert!(ctx.test_gpu_pause(), "the gate closes a third time");
    assert!(gpu_gate::wait_closed(GPU_PAUSE_ACK_TIMEOUT), "the third pause is acknowledged");
    let paused = ctx.raster_counters();
    assert_eq!(paused.gpu_pauses, 3, "three pauses counted");
    ctx.update_texture(id, &solid(BLUE), 0).expect("upload before the stop");
    let stopper = std::thread::spawn(|| {
      std::thread::sleep(HELD_WATCH);
      let start = Instant::now();
      alloy::stop_raster();
      start.elapsed()
    });
    let start = Instant::now();
    let refused = create(&ctx, RED);
    let answered = start.elapsed();
    let took = stopper.join().expect("stopper thread");
    assert!(refused.is_err(), "a create held at the stop is refused");
    assert!(took < STOP_DEADLINE, "the stop of a paused raster thread took {took:?}");
    assert!(answered < HELD_WATCH + STOP_DEADLINE, "the held create was answered in {answered:?}");
    let stopped = ctx.raster_counters();
    assert_eq!(stopped.cmd_micros, paused.cmd_micros, "nothing executed between the pause and the stop");
    assert_eq!(stopped.queue, 0, "every held command was consumed by the drain or the stop");
    println!("ok: a paused raster thread stops in {took:?}, refusing what it held");
  });
}

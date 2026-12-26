//! The frame's timer span (gl/timing.rs: one span from the frame's first
//! command to the end of its window draw) on the real GL path. Frames on
//! the rig route, the window shader's route and the patch layer's route
//! log no fault: no GL error (the last frame's too, read by a frame after
//! it) and no failed draw. Where the context has timer queries, the frame
//! figure (`frame_exec_micros`) grows, by no more than the wall time the
//! frames took, and the pass figure (`pass_exec_micros`) does not grow
//! from frame spans. Where the timer is absent the test says so and checks
//! the warnings only.
//!
//! What a headless run does not cover: the window here is an owned target,
//! so no compositor owns a back buffer; the flush before the present is
//! issued for a window only (`raster/frame.rs`); the multisampled fast path
//! is not taken. Those are read by alloy/examples/frame_time_probe.rs on a
//! desktop.
//!
//! Run: cargo test -p alloy --test frame_spans

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use alloy::renderer::prelude::*;
use alloy::renderer::{Color, DisplayList, DisplayListBuilder, ISize, Paint, Point, Rect, Size};
use alloy::{DamageRect, HeadlessPatch, PresentDamage, WindowShader};

// The window in pixels, and the stepped clock's rate. Large against the
// patch layer's 64-pixel size step, so a stepped patch stays a patch.
const W: u32 = 256;
const H: u32 = 192;
const FPS: u32 = 60;
// Frames drawn per route.
const FRAMES: u64 = 12;
// The patch a damaged frame redraws: small against the window, so the
// patch route takes it.
const PATCH: DamageRect = DamageRect { x: 8, y: 8, width: 16, height: 12 };

const GRADIENT: &str = "void main() { fragColor = vec4(vUV, 0.0, 1.0); }";

/// The warnings that say a frame went wrong on the raster thread: a GL
/// error latched before a frame, a failed draw or pass. Other warnings (a GL stack without MSAA, an
/// offscreen driver that falls back) are the platform's, not a fault here.
const FAULTS_SEEN: [&str; 3] = ["GL error", "draw failed", "pass failed"];

/// Counts the fault warnings (`FAULTS_SEEN`).
struct FaultLog;

static FAULTS: AtomicUsize = AtomicUsize::new(0);
static LOGGER: FaultLog = FaultLog;

impl log::Log for FaultLog {
  fn enabled(&self, metadata: &log::Metadata) -> bool {
    metadata.level() <= log::Level::Warn
  }

  fn log(&self, record: &log::Record) {
    if !self.enabled(record.metadata()) {
      return;
    }
    let text = record.args().to_string();
    if FAULTS_SEEN.iter().any(|fault| text.contains(fault)) {
      FAULTS.fetch_add(1, Ordering::Relaxed);
    }
    eprintln!("[{}] {text}", record.level());
  }

  fn flush(&self) {}
}

fn scene(shade: f32) -> DisplayList {
  let mut paint = Paint::default();
  paint.set_color(Color { red: shade, green: 0.4, blue: 1.0 - shade, alpha: 1.0 });
  let mut builder = DisplayListBuilder::new(None);
  builder.draw_rect(&Rect::new(Point::new(0.0, 0.0), Size::new(W as f32, H as f32)), &paint);
  builder.build().expect("build the scene")
}

/// The figures a route's frames moved, read after a window readback (a
/// raster command, so the harvest at its top has taken the last frame's
/// spans: a headless frame waits for its own GPU work).
struct Moved {
  frame_micros: Option<u64>,
  pass_micros: Option<u64>,
  partial_presents: u64,
  wall_micros: u64,
}

fn run_route(ctx: &alloy::Context, frame: &mut u64, damage: impl Fn(u64) -> PresentDamage) -> Moved {
  // One frame first, so the route's own setup (a layer, a program) is not
  // in the figures.
  *frame += 1;
  ctx.submit(scene(0.0), PresentDamage::Full, Vec::new(), Instant::now(), *frame).expect("frame submit");
  ctx.read_window().expect("window readback");
  let before = ctx.raster_counters();
  let start = Instant::now();
  for i in 0..FRAMES {
    *frame += 1;
    let shade = (i + 1) as f32 / FRAMES as f32;
    ctx.submit(scene(shade), damage(i), Vec::new(), Instant::now(), *frame).expect("frame submit");
  }
  ctx.read_window().expect("window readback");
  let wall_micros = start.elapsed().as_micros() as u64;
  let after = ctx.raster_counters();
  // The last frame's GL error is read at the start of the frame after it.
  *frame += 1;
  ctx.submit(scene(0.0), PresentDamage::Full, Vec::new(), Instant::now(), *frame).expect("frame submit");
  ctx.read_window().expect("window readback");
  let delta = |a: Option<u64>, b: Option<u64>| a.zip(b).map(|(a, b)| a - b);
  Moved {
    frame_micros: delta(after.frame_exec_micros, before.frame_exec_micros),
    pass_micros: delta(after.pass_exec_micros, before.pass_exec_micros),
    partial_presents: after.partial_presents - before.partial_presents,
    wall_micros,
  }
}

fn check(route: &str, moved: &Moved) {
  match (moved.frame_micros, moved.pass_micros) {
    (Some(frame), Some(pass)) => {
      assert!(frame > 0, "{route}: the frames' spans reached the frame figure");
      assert!(
        frame <= moved.wall_micros,
        "{route}: frame figure grew {frame} us in {} us of wall time",
        moved.wall_micros
      );
      assert_eq!(pass, 0, "{route}: frame spans are not passes");
      println!("ok: {route}: frame figure +{frame} us in {} us of wall time, passes +0", moved.wall_micros);
    }
    _ => println!("note: {route}: no timer queries on this context; GL errors checked only"),
  }
  let faults = FAULTS.load(Ordering::Relaxed);
  assert_eq!(faults, 0, "{route}: the raster thread logged {faults} fault(s)");
  println!("ok: {route}: no fault");
}

fn main() {
  common::fail_on_panic();
  log::set_logger(&LOGGER).expect("install the fault log");
  log::set_max_level(log::LevelFilter::Warn);
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "frame spans",
    ISize::new(W as i64, H as i64),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  app.run(|ctx, _cmd_tx, _event_rx| {
    let mut frame = 0;

    let rig = run_route(&ctx, &mut frame, |_| PresentDamage::Full);
    check("rig route", &rig);

    let program = ctx.compile_fragment_program(GRADIENT, true, Some("gradient".into())).expect("compile the program");
    ctx
      .set_window_shader(Some(WindowShader {
        program,
        params: Vec::new(),
        textures: Vec::new(),
        vertex_count: alloy::COVERING_TRIANGLE_VERTICES,
        previous: false,
      }))
      .expect("set the window shader");
    let shaded = run_route(&ctx, &mut frame, |_| PresentDamage::Full);
    check("window shader route", &shaded);
    ctx.set_window_shader(None).expect("clear the window shader");

    ctx.set_patch_headless_window(HeadlessPatch::Layer);
    let patched = run_route(&ctx, &mut frame, |_| PresentDamage::Rect(PATCH));
    assert!(patched.partial_presents > 0, "the patch route drew patches (partial presents +0)");
    check("patch layer route", &patched);

    println!("frame spans: all checks passed");
  });
}

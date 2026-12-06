//! Present-fence behavior probe: does glClientWaitSync honor its timeout,
//! and do fences created around the window swap ever signal?
//!
//! Motivated by the Windows/ANGLE-D3D11 finding (fenceTimeouts ~= frames at
//! a locked 60 fps with wait 0.0ms): the raster thread's await_present_fence
//! sees TIMEOUT_EXPIRED immediately instead of blocking up to its 100ms
//! budget, so depth-2 present pacing never paces there. A healthy Linux GL
//! stack reads fenceTimeouts 0 on the same workload. This example mirrors
//! the raster thread's context setup (GLES 3.0 through ANGLE, vsync 1) and
//! measures the fence machinery in isolation. The window and the GL surface
//! come from ore, as the raster thread's do:
//!   0: fence + glFinish, then SYNC_STATUS and a zero-timeout wait (sanity)
//!   A: alloy's exact order - fence after swap, wait at depth 2 with the
//!      flush bit and a 100ms timeout; on timeout, retry once and query
//!      SYNC_STATUS to separate wait-broken from never-signals
//!   B: fence created just before the swap instead of after
//!   C: no waiting at all - poll SYNC_STATUS after each swap and report how
//!      many frames pass before each fence signals
//!   D: explicit glFlush after fence creation, wait without the flush bit
//!
//! Run: cargo run -p alloy --release --example present_fence_probe

use glow::HasContext;
use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

const FRAMES_PER_PHASE: usize = 180;
const DEPTH: usize = 2;
const WAIT_NS: i32 = 100_000_000;
// A "timeout" reported in far less than the budget is an immediate return,
// not a wait; anything under this is counted as instant.
const INSTANT_MS: f64 = 5.0;
// The probe window's size in logical points: small, the measurement does
// not depend on it.
const WINDOW_WIDTH: u32 = 640;
const WINDOW_HEIGHT: u32 = 360;

fn status_name(s: u32) -> &'static str {
  match s {
    glow::ALREADY_SIGNALED => "already-signaled",
    glow::CONDITION_SATISFIED => "condition-satisfied",
    glow::TIMEOUT_EXPIRED => "timeout-expired",
    glow::WAIT_FAILED => "wait-failed",
    _ => "unknown",
  }
}

#[derive(Default)]
struct WaitStats {
  waits: u32,
  already: u32,
  satisfied: u32,
  expired_instant: u32,
  expired_real: u32,
  failed: u32,
  ms_sum: f64,
  ms_max: f64,
}

impl WaitStats {
  fn record(&mut self, status: u32, ms: f64) {
    self.waits += 1;
    self.ms_sum += ms;
    if ms > self.ms_max {
      self.ms_max = ms;
    }
    match status {
      glow::ALREADY_SIGNALED => self.already += 1,
      glow::CONDITION_SATISFIED => self.satisfied += 1,
      glow::TIMEOUT_EXPIRED => {
        if ms < INSTANT_MS {
          self.expired_instant += 1
        } else {
          self.expired_real += 1
        }
      }
      _ => self.failed += 1,
    }
  }

  fn report(&self) {
    let avg = if self.waits == 0 { 0.0 } else { self.ms_sum / self.waits as f64 };
    println!(
      "  waits {}: already-signaled {}, satisfied {}, expired-instant {}, expired-real {}, failed {}",
      self.waits, self.already, self.satisfied, self.expired_instant, self.expired_real, self.failed
    );
    println!("  wait ms avg {avg:.3} max {:.3}", self.ms_max);
  }
}

fn draw(gl: &glow::Context, frame: usize) {
  let t = frame as f32 / FRAMES_PER_PHASE as f32;
  unsafe {
    gl.clear_color(t, 0.25, 1.0 - t, 1.0);
    gl.clear(glow::COLOR_BUFFER_BIT);
  }
}

fn swap(surface: &ore::gl_surface::GlSurface) {
  if !surface.swap() {
    println!("  warning: swap failed: {}", surface.error());
  }
}

/// Drain the window's events without waiting, once per frame.
fn drain(platform: &mut ore::platform::Platform, window: &ore::window::Window) {
  platform.wait(std::time::Duration::ZERO, window);
}

/// Phases A, B, D: present FRAMES_PER_PHASE frames with a fence per present,
/// waiting on the oldest once DEPTH are outstanding (alloy's await order:
/// wait, draw, swap, fence). Reports wait statuses, and for each timeout
/// whether an immediate retry also returns instantly and what SYNC_STATUS
/// says right after.
fn run_wait_phase(
  gl: &glow::Context,
  surface: &ore::gl_surface::GlSurface,
  platform: &mut ore::platform::Platform,
  window: &ore::window::Window,
  fence_before_swap: bool,
  flush_after_fence: bool,
  wait_flags: u32,
) {
  let mut fences: VecDeque<glow::Fence> = VecDeque::new();
  let mut stats = WaitStats::default();
  let mut retry_instant = 0u32;
  let mut retry_blocked = 0u32;
  let mut post_timeout_signaled = 0u32;
  let mut post_timeout_unsignaled = 0u32;
  let start = Instant::now();
  for frame in 0..FRAMES_PER_PHASE {
    drain(platform, window);
    while fences.len() >= DEPTH {
      let fence = fences.pop_front().expect("len checked above");
      let t = Instant::now();
      let status = unsafe { gl.client_wait_sync(fence, wait_flags, WAIT_NS) };
      let ms = t.elapsed().as_secs_f64() * 1000.0;
      stats.record(status, ms);
      if status == glow::TIMEOUT_EXPIRED {
        let t2 = Instant::now();
        let s2 = unsafe { gl.client_wait_sync(fence, wait_flags, WAIT_NS) };
        let ms2 = t2.elapsed().as_secs_f64() * 1000.0;
        if s2 == glow::TIMEOUT_EXPIRED && ms2 < INSTANT_MS {
          retry_instant += 1;
        } else {
          retry_blocked += 1;
        }
        let st = unsafe { gl.get_sync_parameter_i32(fence, glow::SYNC_STATUS) } as u32;
        if st == glow::SIGNALED {
          post_timeout_signaled += 1;
        } else {
          post_timeout_unsignaled += 1;
        }
      }
      unsafe { gl.delete_sync(fence) };
    }
    draw(gl, frame);
    if fence_before_swap {
      if let Ok(f) = unsafe { gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) } {
        fences.push_back(f);
      }
    }
    swap(surface);
    if !fence_before_swap {
      if let Ok(f) = unsafe { gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) } {
        fences.push_back(f);
      }
    }
    if flush_after_fence {
      unsafe { gl.flush() };
    }
  }
  for f in fences.drain(..) {
    unsafe { gl.delete_sync(f) };
  }
  stats.report();
  if stats.expired_instant + stats.expired_real > 0 {
    println!(
      "  after timeout: retry-instant {retry_instant}, retry-blocked-or-signaled {retry_blocked}, \
       sync-status signaled {post_timeout_signaled} / unsignaled {post_timeout_unsignaled}"
    );
  }
  println!("  frame interval avg {:.2} ms", start.elapsed().as_secs_f64() * 1000.0 / FRAMES_PER_PHASE as f64);
}

/// Phase C: never wait; create a fence after each swap and poll SYNC_STATUS
/// after every subsequent swap, recording how many frames pass before each
/// fence reports SIGNALED. Fences still pending 60 frames after their last
/// possible creation are reported as never-signaled.
fn run_poll_phase(
  gl: &glow::Context,
  surface: &ore::gl_surface::GlSurface,
  platform: &mut ore::platform::Platform,
  window: &ore::window::Window,
) {
  let create_until = FRAMES_PER_PHASE - 60;
  let mut pending: Vec<(glow::Fence, usize)> = Vec::new();
  let mut latencies: Vec<usize> = Vec::new();
  for frame in 0..FRAMES_PER_PHASE {
    drain(platform, window);
    draw(gl, frame);
    swap(surface);
    pending.retain(|(fence, born)| {
      let st = unsafe { gl.get_sync_parameter_i32(*fence, glow::SYNC_STATUS) } as u32;
      if st == glow::SIGNALED {
        latencies.push(frame - born);
        unsafe { gl.delete_sync(*fence) };
        false
      } else {
        true
      }
    });
    if frame < create_until {
      if let Ok(f) = unsafe { gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) } {
        pending.push((f, frame));
      }
    }
  }
  let never = pending.len();
  for (f, _) in pending.drain(..) {
    unsafe { gl.delete_sync(f) };
  }
  let mut histogram: BTreeMap<usize, usize> = BTreeMap::new();
  for l in &latencies {
    *histogram.entry(*l).or_default() += 1;
  }
  println!("  signaled {}; frames-until-signaled {:?}; never (60+ frames) {}", latencies.len(), histogram, never);
}

fn main() {
  // Main thread only, as the host's own init and window open are.
  let mut platform =
    ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "present-fence-probe", headless: false })
      .expect("failed to initialize the platform");
  let mut window = platform
    .open_window(ore::window::WindowConfig {
      title: "present fence probe",
      width: WINDOW_WIDTH,
      height: WINDOW_HEIGHT,
      display: ore::window::Display::Interactive,
      backbuffer_samples: 0,
    })
    .expect("window");
  // The surface comes released; this thread draws, so bind it here.
  let surface = window.create_gl_surface().expect("gl surface");
  if !surface.make_current() {
    panic!("make current failed: {}", surface.error());
  }
  if !surface.set_swap_interval() {
    println!("warning: set swap interval failed: {}", surface.error());
  }
  let gl = unsafe {
    glow::Context::from_loader_function(|name| {
      let cname = std::ffi::CString::new(name).expect("GL proc name contains null byte");
      surface.proc_address(&cname)
    })
  };
  unsafe {
    println!("vendor:   {}", gl.get_parameter_string(glow::VENDOR));
    println!("renderer: {}", gl.get_parameter_string(glow::RENDERER));
    println!("version:  {}", gl.get_parameter_string(glow::VERSION));
  }

  println!("phase 0: fence + glFinish, then status query and zero-timeout wait");
  match unsafe { gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) } {
    Ok(fence) => {
      unsafe { gl.finish() };
      let st = unsafe { gl.get_sync_parameter_i32(fence, glow::SYNC_STATUS) } as u32;
      let ws = unsafe { gl.client_wait_sync(fence, 0, 0) };
      let err = unsafe { gl.get_error() };
      println!(
        "  sync-status {}, zero-timeout wait {}, gl error {err:#x}",
        if st == glow::SIGNALED { "signaled" } else { "unsignaled" },
        status_name(ws)
      );
      unsafe { gl.delete_sync(fence) };
    }
    Err(e) => println!("  fence_sync failed: {e}"),
  }

  println!("phase A: fence after swap, wait flush-bit 100ms at depth {DEPTH} (alloy mirror)");
  run_wait_phase(&gl, &surface, &mut platform, &window, false, false, glow::SYNC_FLUSH_COMMANDS_BIT);

  println!("phase B: fence before swap, wait flush-bit 100ms at depth {DEPTH}");
  run_wait_phase(&gl, &surface, &mut platform, &window, true, false, glow::SYNC_FLUSH_COMMANDS_BIT);

  println!("phase C: no waits, poll SYNC_STATUS per frame");
  run_poll_phase(&gl, &surface, &mut platform, &window);

  println!("phase D: fence after swap + glFlush, wait 100ms without flush bit");
  run_wait_phase(&gl, &surface, &mut platform, &window, false, true, 0);

  println!("done");
}

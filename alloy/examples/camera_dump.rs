//! Diagnostic: open a camera exactly like alloy::camera does (through
//! ore::camera: SDL's default backend order, v4l2 first on Linux; the
//! uncompressed native spec nearest 640x480) and dump a few frames to /tmp
//! as PNG. The subsystem start is waited on here, so a wedged backend hangs
//! this tool - that is itself diagnostic signal.
//!
//! Run: cargo run -p alloy --example camera_dump [camera-index]

use std::time::{Duration, Instant};

use ore::camera::{Camera, PermissionState, Start};

/// The size the camera is opened at.
const SIZE: (u32, u32) = (640, 480);
/// The frames skipped first, while the exposure settles.
const WARMUP_FRAMES: u32 = 10;
/// After the warm-up, every this many frames one is saved.
const SAVE_STRIDE: u32 = 10;
/// How many frames are saved before the tool exits.
const SAVE_COUNT: u32 = 3;
/// How long the tool acquires frames before it gives up.
const CAPTURE_DEADLINE: Duration = Duration::from_secs(10);
/// The sleep between subsystem start and permission polls.
const POLL_SLEEP: Duration = Duration::from_millis(20);
/// The sleep between empty frame polls.
const FRAME_POLL_SLEEP: Duration = Duration::from_millis(5);

fn main() {
  println!("starting the camera subsystem (a hang here is itself the wedge signal)");
  loop {
    match ore::camera::start() {
      Start::Ready => break,
      Start::Starting => std::thread::sleep(POLL_SLEEP),
      Start::Failed(e) => panic!("{e}"),
    }
  }

  let cams = ore::camera::devices();
  println!("cameras:");
  for cam in &cams {
    println!("  {} = {} ({:?})", cam.id, cam.name, cam.facing);
  }
  let index: usize = std::env::args().nth(1).map(|a| a.parse().expect("index arg")).unwrap_or(0);
  let cam = cams.get(index).expect("camera index out of range");
  println!("opening camera {} ({})", cam.id, cam.name);
  let camera = Camera::open(cam.id, SIZE.0, SIZE.1).expect("open camera");

  // Wait for permission (instant on desktop v4l2).
  loop {
    match camera.permission() {
      PermissionState::Approved => break,
      PermissionState::Denied => panic!("permission denied"),
      PermissionState::Pending => std::thread::sleep(POLL_SLEEP),
    }
  }
  println!("frame period: {:?}", camera.frame_period());

  let mut saved = 0u32;
  let mut acquired = 0u32;
  let mut scratch = Vec::new();
  let deadline = Instant::now() + CAPTURE_DEADLINE;
  while saved < SAVE_COUNT && Instant::now() < deadline {
    let Some(frame) = camera.acquire() else {
      std::thread::sleep(FRAME_POLL_SLEEP);
      continue;
    };
    acquired += 1;
    // Skip the first frames (exposure warm-up), then save every stride.
    if acquired >= WARMUP_FRAMES && acquired.is_multiple_of(SAVE_STRIDE) {
      let (w, h) = (frame.width() as usize, frame.height() as usize);
      match frame.rgba(&mut scratch) {
        Ok((rows, pitch)) => {
          println!("frame {acquired}: {w}x{h} pitch={pitch} rotation={}", frame.rotation_degrees());
          let row_bytes = w * 4;
          let mut rgba = vec![0u8; row_bytes * h];
          for r in 0..h {
            rgba[r * row_bytes..(r + 1) * row_bytes].copy_from_slice(&rows[r * pitch..r * pitch + row_bytes]);
          }
          let path = format!("/tmp/sdl_cam_{saved}.png");
          image::save_buffer(&path, &rgba, w as u32, h as u32, image::ColorType::Rgba8).expect("save png");
          println!("saved {path}");
          saved += 1;
        }
        Err(e) => println!("frame {acquired}: {e}"),
      }
    }
    // The frame is released as it drops here.
  }
  println!("done: acquired {acquired} frames, saved {saved}");
}

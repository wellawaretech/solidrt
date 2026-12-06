//! GPU timer attribution self-test, observed: boots the raster thread with
//! the logger installed so the startup probe in gpu::timing is visible
//! (per-run heavy/sample shares at SOLIDRT_LOG=debug, the disable verdict at
//! info), presents one frame, and prints whether the timers survived - the
//! `raster_counters` exec fields are None exactly when the probe (or plain
//! unsupport) disarmed them.
//!
//! Run: SOLIDRT_LOG=debug cargo run -p alloy --release --example timer_attribution_probe

use alloy::renderer::prelude::*;
use alloy::renderer::{Color, DisplayListBuilder, ISize, Paint, Point, Rect, Size};

fn main() {
  alloy::install_logger();
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: false })
    .expect("Failed to initialize the platform");
  let _ = alloy::setup(platform, "timer attribution probe", ISize::new(640, 360), alloy::Mode::Run).run(
    |ctx, _cmd_tx, _event_rx| {
      let mut builder = DisplayListBuilder::new(None);
      let rect = Rect::new(Point::new(0.0, 0.0), Size::new(640.0, 360.0));
      let mut paint = Paint::default();
      paint.set_color(Color::new_srgba(0.2, 0.3, 0.5, 1.0));
      builder.draw_rect(&rect, &paint);
      let dl = builder.build().expect("build display list");
      ctx.submit(dl, alloy::PresentDamage::Full, Vec::new(), std::time::Instant::now(), 0).expect("submit frame");
      // The probe runs during raster startup; by the time a submitted frame
      // has presented it is long decided. The sleep just lets the present
      // land before sampling.
      std::thread::sleep(std::time::Duration::from_secs(1));
      let counters = ctx.raster_counters();
      match (counters.pass_exec_micros, counters.frame_exec_micros) {
        (Some(pass), Some(frame)) => {
          println!("timers armed: attribution self-test passed (pass {pass}us, frame {frame}us so far)")
        }
        _ => println!("timers absent: unsupported here, or the attribution self-test disarmed them (see log)"),
      }
    },
  );
}

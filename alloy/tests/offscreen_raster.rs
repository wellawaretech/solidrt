//! Validates offscreen display-list rasterization (stage 1 of snapshot
//! repaint boundaries): renders shapes, including a clip, into a 256x256
//! texture via Context::render_display_list_to_texture, reads the pixels back
//! and asserts colors, saves /tmp/offscreen_raster.png, then composites the
//! adopted texture into window frames for STRESS_FRAMES frames while
//! re-rasterizing it every RERASTER_EVERY frames, each re-raster read back
//! and asserted (the UI -> render thread visibility of the offscreen
//! contents under load).
//!
//! Run: cargo test -p alloy --test offscreen_raster

use alloy::renderer::prelude::*;
use alloy::renderer::{
  ClipOperation, Color, DisplayList, DisplayListBuilder, FillType, ISize, Paint, PathBuilder, Point, Rect, Size,
  TextureSampling,
};

const TEX_W: u32 = 256;
const TEX_H: u32 = 256;
// How many window frames the stress phase draws, and how often it
// re-rasterizes the texture in between: ten verified re-rasters.
const STRESS_FRAMES: u64 = 300;
const RERASTER_EVERY: u64 = 30;
// The frame pacing of the stress phase, about one refresh.
const FRAME_SLEEP_MS: u64 = 16;

fn fill(color: Color) -> Paint {
  let mut paint = Paint::default();
  paint.set_color(color);
  paint
}

// Blue background over the left 3/4 (the right strip stays undrawn to probe
// the surface clear color: snapshot content must come out transparent where
// nothing was drawn), a red rect in the top-left quadrant, a green rect drawn
// through a clip so only the bottom-right quadrant of it survives, and a
// concave L-shaped path fill in the top-right strip. The clip and the concave
// fill both exercise the renderer's stencil clip, which the offscreen FBO must
// provide an attachment for (without one, concave fills flood their bounds).
fn offscreen_content() -> DisplayList {
  let mut b = DisplayListBuilder::new(None);
  let full = Rect::new(Point::new(0.0, 0.0), Size::new(TEX_W as f32 - 64.0, TEX_H as f32));
  b.draw_rect(&full, &fill(Color::new_srgba(0.0, 0.0, 1.0, 1.0)));

  let red = Rect::new(Point::new(16.0, 16.0), Size::new(96.0, 96.0));
  b.draw_rect(&red, &fill(Color::new_srgba(1.0, 0.0, 0.0, 1.0)));

  b.save();
  let clip = Rect::new(Point::new(128.0, 128.0), Size::new(128.0, 128.0));
  b.clip_rect(&clip, ClipOperation::Intersect);
  let green = Rect::new(Point::new(64.0, 64.0), Size::new(192.0, 192.0));
  b.draw_rect(&green, &fill(Color::new_srgba(0.0, 1.0, 0.0, 1.0)));
  b.restore();

  let mut pb = PathBuilder::default();
  pb.move_to(Point::new(200.0, 16.0));
  pb.line_to(Point::new(216.0, 16.0));
  pb.line_to(Point::new(216.0, 84.0));
  pb.line_to(Point::new(248.0, 84.0));
  pb.line_to(Point::new(248.0, 100.0));
  pb.line_to(Point::new(200.0, 100.0));
  pb.close();
  let l_path = pb.build(FillType::NonZero);
  b.draw_path(&l_path, &fill(Color::new_srgba(1.0, 1.0, 0.0, 1.0)));

  b.build().expect("build offscreen display list")
}

fn expect_color(pixels: &[u8], x: u32, y: u32, expected: (u8, u8, u8, u8), what: &str) {
  let i = ((y * TEX_W + x) * 4) as usize;
  let (r, g, b, a) = (pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]);
  let close = |a: u8, e: u8| (a as i32 - e as i32).abs() <= 2;
  assert!(
    close(r, expected.0) && close(g, expected.1) && close(b, expected.2) && close(a, expected.3),
    "{what} at ({x},{y}): got ({r},{g},{b},{a}), expected {expected:?}"
  );
  println!("ok: {what} at ({x},{y}) = ({r},{g},{b},{a})");
}

// The refresh rate the headless (stepped) run reports; no check here reads
// the frame clock.
const FPS: u32 = 60;

fn main() {
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: true })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(
    platform,
    "offscreen raster",
    ISize::new(600, 400),
    alloy::Mode::Stepped(alloy::SteppedConfig { fps: FPS }),
  );
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let dl = offscreen_content();
    let texture = ctx.render_display_list_to_texture(&dl, TEX_W, TEX_H, true).expect("offscreen rasterization");

    let pixels = ctx.read_texture(&texture, TEX_W, TEX_H).expect("texture readback");
    expect_color(&pixels, 160, 40, (0, 0, 255, 255), "background (blue)");
    expect_color(&pixels, 40, 40, (255, 0, 0, 255), "red rect");
    expect_color(&pixels, 200, 200, (0, 255, 0, 255), "green rect inside clip");
    expect_color(&pixels, 120, 120, (0, 0, 255, 255), "green rect outside clip stays blue");
    expect_color(&pixels, 252, 8, (0, 0, 0, 0), "undrawn area is transparent");
    expect_color(&pixels, 208, 50, (255, 255, 0, 255), "concave L path vertical arm");
    expect_color(&pixels, 240, 92, (255, 255, 0, 255), "concave L path horizontal arm");
    expect_color(&pixels, 240, 40, (0, 0, 0, 0), "concave L path notch stays empty");

    image::save_buffer("/tmp/offscreen_raster.png", &pixels, TEX_W, TEX_H, image::ColorType::Rgba8).expect("save png");
    println!("saved /tmp/offscreen_raster.png");

    // Stress the production condition: the render thread continuously draws
    // frames while the UI thread re-rasterizes snapshots on the shared GL
    // context group. Every rasterization is readback-verified; the latest
    // texture is composited over a magenta background, so on screen the
    // texture's transparent strip must show magenta (blending) and the shapes
    // must stay intact (no garbage).
    let src = Rect::new(Point::new(0.0, 0.0), Size::new(TEX_W as f32, TEX_H as f32));
    let mut texture = texture;
    let mut frame: u64 = 0;
    let mut rasterizations: u64 = 0;
    while frame < STRESS_FRAMES {
      frame += 1;
      if frame % RERASTER_EVERY == 0 {
        texture = ctx.render_display_list_to_texture(&dl, TEX_W, TEX_H, true).expect("offscreen re-rasterization");
        let pixels = ctx.read_texture(&texture, TEX_W, TEX_H).expect("texture readback");
        expect_color(&pixels, 160, 40, (0, 0, 255, 255), "re-raster background (blue)");
        expect_color(&pixels, 240, 40, (0, 0, 0, 0), "re-raster concave notch");
        rasterizations += 1;
      }
      let mut b = DisplayListBuilder::new(None);
      let bg = Rect::new(Point::new(0.0, 0.0), Size::new(4096.0, 4096.0));
      b.draw_rect(&bg, &fill(Color::new_srgba(1.0, 0.0, 1.0, 1.0)));
      let dst = Rect::new(Point::new(20.0, 20.0), Size::new(TEX_W as f32, TEX_H as f32));
      b.draw_texture_rect(&texture, &src, &dst, TextureSampling::Linear, None);
      let window_dl = b.build().expect("build window display list");
      if ctx.submit(window_dl, alloy::PresentDamage::Full, Vec::new(), std::time::Instant::now(), frame).is_err() {
        break;
      }
      std::thread::sleep(std::time::Duration::from_millis(FRAME_SLEEP_MS));
    }
    println!("ok: {rasterizations} re-rasterizations under load, all verified");
  });
}

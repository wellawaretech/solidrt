//! Validates Context::capture_node_pixels' content extent and orientation
//! at a non-square, odd size (100x70): a distinct color in each corner makes
//! both the origin and the vertical/horizontal orientation unambiguous.
//! (Historically this also exercised the crop of a 64px tile round-up in the
//! render-target allocation; storage is exact-size now, and this example
//! guards that the readback still reads exactly the content extent.) Saves
//! /tmp/capture_crop.png, then re-uploads the pixels (the compose-a-texture
//! path the capture API no longer does for you) and shows it in the window.
//!
//! Run: cargo run -p alloy --example capture_crop

use alloy::renderer::prelude::*;
use alloy::renderer::{Color, DisplayList, DisplayListBuilder, ISize, Paint, Point, Rect, Size, TextureSampling};

const TEX_W: u32 = 100;
const TEX_H: u32 = 70;

fn fill(color: Color) -> Paint {
  let mut paint = Paint::default();
  paint.set_color(color);
  paint
}

// A 20x20 marker in each corner, distinct color per corner, over a transparent
// (undrawn) field. Distinct top-left vs bottom-left proves vertical orientation;
// top-left vs top-right proves horizontal; all four landing at their logical
// coords proves the crop reads the content region and not the padded backing.
fn corner_markers() -> DisplayList {
  let mut b = DisplayListBuilder::new(None);
  let marker = |b: &mut DisplayListBuilder, x: f32, y: f32, c: Color| {
    b.draw_rect(&Rect::new(Point::new(x, y), Size::new(20.0, 20.0)), &fill(c));
  };
  marker(&mut b, 0.0, 0.0, Color::new_srgba(1.0, 0.0, 0.0, 1.0)); // top-left    red
  marker(&mut b, 80.0, 0.0, Color::new_srgba(0.0, 1.0, 0.0, 1.0)); // top-right    green
  marker(&mut b, 0.0, 50.0, Color::new_srgba(0.0, 0.0, 1.0, 1.0)); // bottom-left  blue
  marker(&mut b, 80.0, 50.0, Color::new_srgba(1.0, 1.0, 0.0, 1.0)); // bottom-right yellow
  b.build().expect("build corner markers display list")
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

fn main() {
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: false })
    .expect("Failed to initialize the platform");
  let app = alloy::setup(platform, "capture crop", ISize::new(600, 400), alloy::Mode::Run);
  let _ = app.run(|ctx, _cmd_tx, _event_rx| {
    let dl = corner_markers();
    let pixels = ctx.capture_node_pixels(&dl, TEX_W, TEX_H).expect("capture node pixels");
    assert_eq!(pixels.len() as u32, TEX_W * TEX_H * 4, "readback must be tightly packed at content size");

    expect_color(&pixels, 10, 10, (255, 0, 0, 255), "top-left red");
    expect_color(&pixels, 90, 10, (0, 255, 0, 255), "top-right green");
    expect_color(&pixels, 10, 60, (0, 0, 255, 255), "bottom-left blue");
    expect_color(&pixels, 90, 60, (255, 255, 0, 255), "bottom-right yellow");
    expect_color(&pixels, 50, 35, (0, 0, 0, 0), "undrawn center is transparent");
    // The far-right content column (x=99) must be real content, proving the crop
    // read the full 100px width rather than a padding-shifted region.
    expect_color(&pixels, 99, 60, (255, 255, 0, 255), "far-right column is content, not padding");

    image::save_buffer("/tmp/capture_crop.png", &pixels, TEX_W, TEX_H, image::ColorType::Rgba8).expect("save png");
    println!("saved /tmp/capture_crop.png; all corners + crop verified");

    // Re-upload the captured pixels and show them on screen (magenta
    // background so the transparent field blends visibly), confirming the
    // pixels are directly usable as texture content.
    let id = ctx
      .create_texture_from_pixels(
        TEX_W,
        TEX_H,
        &pixels,
        alloy::SamplerState::default(),
        alloy::TextureFormat::Rgba8,
        None,
      )
      .expect("upload captured pixels");
    let entry = ctx.textures.get(id).expect("uploaded texture registered");
    let tex = entry.handle.as_ref().expect("captured texture is 2D");
    let src = Rect::new(Point::new(0.0, 0.0), Size::new(TEX_W as f32, TEX_H as f32));
    let mut frame = 0u64;
    loop {
      let mut b = DisplayListBuilder::new(None);
      b.draw_rect(
        &Rect::new(Point::new(0.0, 0.0), Size::new(4096.0, 4096.0)),
        &fill(Color::new_srgba(1.0, 0.0, 1.0, 1.0)),
      );
      let dst = Rect::new(Point::new(40.0, 40.0), Size::new(TEX_W as f32 * 2.0, TEX_H as f32 * 2.0));
      b.draw_texture_rect(tex, &src, &dst, TextureSampling::Linear, None);
      let window_dl = b.build().expect("build window display list");
      if ctx.submit(window_dl, alloy::PresentDamage::Full, Vec::new(), std::time::Instant::now(), frame).is_err() {
        break;
      }
      frame += 1;
      std::thread::sleep(std::time::Duration::from_millis(16));
    }
  });
}

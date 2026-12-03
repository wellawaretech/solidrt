use alloy::renderer::prelude::*;
use alloy::renderer::{Color, DisplayList, DisplayListBuilder, ISize, Paint, Point, Rect, Size, TextureSampling};
use alloy::Context;
use std::time::Duration;

fn make_pixels(size: ISize, color: u32) -> Vec<u8> {
  let bytes = color.to_be_bytes();
  let mut pixels = vec![0u8; (size.width * size.height * 4) as usize];
  for chunk in pixels.chunks_exact_mut(4) {
    chunk.copy_from_slice(&bytes);
  }
  pixels
}

fn draw(mut builder: DisplayListBuilder, ctx: &Context, t: f32) -> DisplayList {
  let size = ISize::new(256, 256);
  let src_rect = Rect::new(Point::new(0.0, 0.0), size.cast());

  const BLUE_TEX: u64 = 1;
  let entry = ctx.get_or_create_texture(BLUE_TEX, size, || make_pixels(size, 0x334D80FF)).expect("create blue texture");
  let tex = entry.handle.as_ref().expect("blue texture is 2D");
  let dst_rect = Rect::new(Point::new(10.0, 10.0), size.cast());
  builder.draw_texture_rect(tex, &src_rect, &dst_rect, TextureSampling::Linear, None);

  let rect = Rect::new(Point::new(200.0, 100.0), Size::new(200.0, 200.0));
  let mut paint = Paint::default();
  paint.set_color(Color::new_srgba(1.0, 0.0, 0.0, 1.0));
  builder.draw_rect(&rect, &paint);

  const GREEN_TEX: u64 = 2;
  let alpha = ((t.sin() * 0.5 + 0.5) * 255.0) as u8;
  let entry = ctx
    .get_or_update_texture(GREEN_TEX, size, || make_pixels(size, 0x4D8033_00 | alpha as u32))
    .expect("create green texture");
  let tex = entry.handle.as_ref().expect("green texture is 2D");
  let dst_rect = Rect::new(Point::new(280.0, 10.0), size.cast());
  builder.draw_texture_rect(tex, &src_rect, &dst_rect, TextureSampling::Linear, None);

  builder.build().expect("Failed to build display list")
}

fn main() {
  let platform = ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: "solidrt", headless: false })
    .expect("Failed to initialize the platform");
  let _ =
    alloy::setup(platform, "Alloy demo", ISize::new(1200, 800), alloy::Mode::Run).run(|ctx, _cmd_tx, _event_rx| {
      let mut t = 0.0f32;
      let mut frame = 0u64;
      loop {
        let builder = DisplayListBuilder::new(None);
        let dl = draw(builder, &ctx, t);
        if ctx.submit(dl, alloy::PresentDamage::Full, Vec::new(), std::time::Instant::now(), frame).is_err() {
          break;
        }
        frame += 1;

        t += 0.05;
        std::thread::sleep(Duration::from_millis(16));
      }
    });
}

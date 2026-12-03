// The layer atlas on the explicitly multisampled layer path, on a real GL
// context: anvil draws two faded groups ahead into regions of one atlas,
// each region under its own scissor, and an explicitly multisampled atlas
// resolves into its texture by a blit, which honours the scissor test. A
// resolve left under the last region's scissor kept that region alone, and
// every other group composited empty (ANGLE over D3D11 on Windows NVIDIA,
// which has no EXT_multisampled_render_to_texture; okf/notes/
// gpu-driver-faults.md). The extension's entry points are hidden from the
// renderer here, so a context that has it takes the explicit path too.

use crate::backend::GlBinding;
use crate::egl_headless::{HeadlessEgl, HeadlessEglBinding};
use crate::gl;
use crate::renderer::prelude::*;
use crate::renderer::{Color, DisplayListBuilder, ISize, Paint, Point, Rect, Renderer, Size, Target};
use glow::HasContext;

// The target, device pixels a side.
const SIDE: i32 = 128;
// The target's sample count: anything multisampled.
const SAMPLES: i32 = 4;
// Each group's side, and where the two groups sit: apart, so each takes
// a region of its own.
const GROUP: f32 = 32.0;
const FIRST: (f32, f32) = (8.0, 8.0);
const SECOND: (f32, f32) = (72.0, 72.0);
// The group opacity: below 1, over two overlapping rects, so the walk
// cannot fold it into the colors and draws a layer.
const FADE: f32 = 0.5;
// How far into a group the overlap starts, as a share of its side.
const OVERLAP: f32 = 0.25;
// The smallest red level a faded group's pixel shows over the black clear.
const DRAWN: u8 = 32;
// The entry points that make the layers multisample in tile memory.
const MSRTT_ENTRY_POINTS: [&str; 2] = ["glFramebufferTexture2DMultisampleEXT", "glRenderbufferStorageMultisampleEXT"];

// A faded group at `at`: two overlapping red rects under one opacity.
fn group(b: &mut DisplayListBuilder, at: (f32, f32)) {
  let mut red = Paint::default();
  red.set_color(Color::new_srgba(1.0, 0.0, 0.0, 1.0));
  let mut fade = Paint::default();
  fade.set_color(Color::new_srgba(0.0, 0.0, 0.0, FADE));
  let bounds = Rect::new(Point::new(at.0, at.1), Size::new(GROUP, GROUP));
  let inset = GROUP * OVERLAP;
  b.save_layer(&bounds, Some(&fade));
  b.draw_rect(&Rect::new(Point::new(at.0, at.1), Size::new(GROUP - inset, GROUP - inset)), &red);
  b.draw_rect(&Rect::new(Point::new(at.0 + inset, at.1 + inset), Size::new(GROUP - inset, GROUP - inset)), &red);
  b.restore();
}

// The red level at the centre of the group at `at`, read from the RGBA
// rows of the resolved target (GL rows run bottom up).
fn red_at(pixels: &[u8], at: (f32, f32)) -> u8 {
  let x = (at.0 + GROUP / 2.0) as usize;
  let y = SIDE as usize - 1 - (at.1 + GROUP / 2.0) as usize;
  pixels[(y * SIDE as usize + x) * 4]
}

#[test]
fn an_explicitly_multisampled_atlas_resolves_every_region() {
  let egl = match HeadlessEgl::new(SIDE as u32, SIDE as u32) {
    Ok(egl) => std::sync::Arc::new(egl),
    Err(e) => {
      eprintln!("skipped: no headless EGL context here ({e})");
      return;
    }
  };
  let binding = HeadlessEglBinding(egl.clone());
  assert!(binding.bind(), "GL make-current failed: {}", binding.error());
  let gl = gl::create_gl_context(&binding);
  let mut renderer = unsafe {
    Renderer::new(&mut |name| {
      if MSRTT_ENTRY_POINTS.contains(&name) {
        return std::ptr::null_mut();
      }
      let cname = std::ffi::CString::new(name).expect("GL proc name contains null byte");
      binding.proc_address(&cname) as *mut _
    })
  }
  .expect("the renderer starts");

  unsafe {
    // A multisampled target, with the depth-stencil every anvil target has.
    let color = gl.create_renderbuffer().expect("a color renderbuffer");
    gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
    gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, SAMPLES, glow::RGBA8, SIDE, SIDE);
    let depth = gl.create_renderbuffer().expect("a depth renderbuffer");
    gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
    gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, SAMPLES, glow::DEPTH24_STENCIL8, SIDE, SIDE);
    let fbo = gl.create_framebuffer().expect("a framebuffer");
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(color));
    gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::DEPTH_STENCIL_ATTACHMENT, glow::RENDERBUFFER, Some(depth));
    if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
      eprintln!("skipped: no {SAMPLES}x multisampled target on this context");
      return;
    }

    let mut b = DisplayListBuilder::new(None);
    group(&mut b, FIRST);
    group(&mut b, SECOND);
    let dl = b.build().expect("the list builds");
    let report = renderer
      .draw(Target { framebuffer: Some(fbo), size: ISize::new(SIDE as i64, SIDE as i64) }, &dl)
      .expect("the list draws");
    assert_eq!(report.layer_passes, 1, "both groups share one atlas pass");
    // The layers take the target's sample count and the same attachments
    // the target just completed with, so they are explicitly multisampled
    // here; a context that refused them would latch single-sample (warned)
    // and pass this test without the resolve it is about.

    // Resolve the target into a single-sample one and read it back.
    let resolved = gl.create_renderbuffer().expect("a resolve renderbuffer");
    gl.bind_renderbuffer(glow::RENDERBUFFER, Some(resolved));
    gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, SIDE, SIDE);
    let read = gl.create_framebuffer().expect("a resolve framebuffer");
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(read));
    gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(resolved));
    gl.disable(glow::SCISSOR_TEST);
    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
    gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(read));
    gl.blit_framebuffer(0, 0, SIDE, SIDE, 0, 0, SIDE, SIDE, glow::COLOR_BUFFER_BIT, glow::NEAREST);
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(read));
    let mut pixels = vec![0u8; (SIDE * SIDE * 4) as usize];
    gl.read_pixels(0, 0, SIDE, SIDE, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut pixels)));

    assert!(red_at(&pixels, FIRST) >= DRAWN, "the first group draws: red {}", red_at(&pixels, FIRST));
    assert!(red_at(&pixels, SECOND) >= DRAWN, "the second group draws: red {}", red_at(&pixels, SECOND));
  }
}

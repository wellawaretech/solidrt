//! Pixel readback: a renderer texture's contents, or the window backbuffer;
//! and the async texture read (`begin_read_texture`), a pixel-pack buffer
//! behind a fence that the raster thread polls (raster/jobs.rs).

use super::prev_buffer;
use super::rig::{prev_framebuffer, prev_renderbuffer, window_samples};
use crate::renderer::prelude::*;
use crate::renderer::{ISize, Texture};
use glow::HasContext;

const RGBA_BYTES: usize = 4;

/// Pack buffers the async reads keep for reuse, at most this many: an
/// internal bound (a read per frame of one texture reuses one or two).
const PACK_POOL_LIMIT: usize = 4;

/// The async reads' pack buffers, pooled by byte size. Plain names: a pool
/// dropped with its context (a loss) leaves nothing to delete.
pub(crate) struct PackPool {
  free: Vec<(usize, glow::Buffer)>,
}

impl PackPool {
  pub(crate) fn new() -> Self {
    PackPool { free: Vec::new() }
  }

  // A buffer of exactly `len` bytes: a pooled one, or a new one.
  fn take(&mut self, gl: &glow::Context, len: usize) -> Result<glow::Buffer, String> {
    if let Some(i) = self.free.iter().position(|(size, _)| *size == len) {
      return Ok(self.free.swap_remove(i).1);
    }
    unsafe {
      let buffer = gl.create_buffer().map_err(|e| format!("pack buffer: {e}"))?;
      gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(buffer));
      // STREAM_READ: written once by the GPU, read once by the CPU.
      gl.buffer_data_size(glow::PIXEL_PACK_BUFFER, len as i32, glow::STREAM_READ);
      Ok(buffer)
    }
  }

  // A buffer back to the pool, the oldest deleted past the bound. The
  // caller restores the pack binding.
  fn give(&mut self, gl: &glow::Context, len: usize, buffer: glow::Buffer) {
    self.free.push((len, buffer));
    if self.free.len() > PACK_POOL_LIMIT {
      let (_, oldest) = self.free.remove(0);
      unsafe { gl.delete_buffer(oldest) };
    }
  }
}

/// A texture read in flight (`begin_read_texture`): its pack buffer of
/// exactly `len` bytes and the fence behind the read. Plain names, like
/// the pool's.
pub(crate) struct PendingRead {
  buffer: glow::Buffer,
  len: usize,
  fence: glow::Fence,
}

/// Whether pixel-pack buffers read back correctly on this driver: not on
/// the Android emulator's VMware/Gallium translator, where they break the
/// async read (gpu-driver-faults.md, chromium 93); the async read then
/// reads inline at its command. By GL_VENDOR and GL_RENDERER, as upstream
/// matches it.
pub(crate) fn pack_readback_works(vendor: &str, renderer: &str) -> bool {
  !(vendor.starts_with("VMware") && renderer.starts_with("Gallium"))
}

/// Issue the async read of `texture`'s RGBA8 pixels (`size`): the texture
/// on a temporary framebuffer, glReadPixels into a pack buffer of exactly
/// `width * height * 4` bytes, a fence. Reads the pixels as of now: GL
/// orders the read behind every command issued before it. Nothing waits
/// here; `read_ready` polls the fence and `finish_read` maps the buffer.
pub(crate) fn begin_read_texture(
  gl: &glow::Context,
  pool: &mut PackPool,
  texture: &Texture,
  size: ISize,
) -> Result<PendingRead, String> {
  let (width, height) = (size.width as i32, size.height as i32);
  let len = width.max(0) as usize * height.max(0) as usize * RGBA_BYTES;
  unsafe {
    let prev_fbo = gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING);
    let prev_pack = gl.get_parameter_i32(glow::PIXEL_PACK_BUFFER_BINDING);
    let fbo = gl.create_framebuffer().map_err(|e| format!("glGenFramebuffers failed: {e}"))?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture.gl_name()), 0);
    let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
    let result = if status != glow::FRAMEBUFFER_COMPLETE {
      Err(format!("readback framebuffer incomplete: {status:#x}"))
    } else {
      pool.take(gl, len).and_then(|buffer| {
        gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(buffer));
        // The default pack state (alignment 4, row length 0), which nothing
        // in alloy or anvil changes: no pixel_store with a pack buffer bound
        // (gpu-driver-faults.md, chromium 216), and tight RGBA8 rows into an
        // exactly sized buffer, so no row padding reaches the drivers that
        // count it wrong (angle packLastRowSeparately*).
        gl.read_pixels(0, 0, width, height, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::BufferOffset(0));
        // A flush before the fence, so the driver cannot queue the fence
        // ahead of the read (gpu-driver-faults.md, chromium 409) ...
        gl.flush();
        match gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) {
          Ok(fence) => {
            // ... and one after it, so the fence reaches the GPU now (ours,
            // sync: ANGLE over D3D11 submits it late otherwise).
            gl.flush();
            Ok(PendingRead { buffer, len, fence })
          }
          Err(e) => {
            pool.give(gl, len, buffer);
            Err(format!("fence: {e}"))
          }
        }
      })
    };
    gl.bind_buffer(glow::PIXEL_PACK_BUFFER, prev_buffer(prev_pack));
    gl.bind_framebuffer(glow::FRAMEBUFFER, prev_framebuffer(prev_fbo));
    gl.delete_framebuffer(fbo);
    result
  }
}

/// Whether a read's fence has signalled, without waiting. A failed wait
/// counts as done: the map in `finish_read` then waits for the read itself.
pub(crate) fn read_ready(gl: &glow::Context, pending: &PendingRead) -> bool {
  let status = unsafe { gl.client_wait_sync(pending.fence, 0, 0) };
  status != glow::TIMEOUT_EXPIRED
}

/// The read's pixels, copied out of its mapped pack buffer, the buffer back
/// to the pool. The rows stay in memory order, as `read_texture_pixels`
/// returns them: top to bottom for every texture alloy produces (unlike a
/// window tap's, never reversed).
pub(crate) fn finish_read(gl: &glow::Context, pool: &mut PackPool, pending: PendingRead) -> Result<Vec<u8>, String> {
  let PendingRead { buffer, len, fence } = pending;
  unsafe {
    gl.delete_sync(fence);
    let prev = gl.get_parameter_i32(glow::PIXEL_PACK_BUFFER_BINDING);
    gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(buffer));
    let ptr = gl.map_buffer_range(glow::PIXEL_PACK_BUFFER, 0, len as i32, glow::MAP_READ_BIT);
    let result = if ptr.is_null() {
      Err("mapping the readback buffer failed".to_string())
    } else {
      let pixels = std::slice::from_raw_parts(ptr as *const u8, len).to_vec();
      gl.unmap_buffer(glow::PIXEL_PACK_BUFFER);
      Ok(pixels)
    };
    pool.give(gl, len, buffer);
    gl.bind_buffer(glow::PIXEL_PACK_BUFFER, prev_buffer(prev));
    result
  }
}

/// Read back a renderer texture's RGBA8 pixels by attaching its GL name to
/// a temporary framebuffer and calling glReadPixels. Returns memory-order rows
/// (row 0 first), which is image top-to-bottom for every texture alloy
/// produces.
pub(crate) fn read_texture_pixels(gl: &glow::Context, texture: &Texture, size: ISize) -> Result<Vec<u8>, String> {
  let tex = texture.gl_name();
  let (width, height) = (size.width as i32, size.height as i32);

  unsafe {
    let prev_fbo = gl.get_parameter_i32(glow::FRAMEBUFFER_BINDING);

    let fbo = gl.create_framebuffer().map_err(|e| format!("glGenFramebuffers failed: {e}"))?;
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
    let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);

    let result = if status != glow::FRAMEBUFFER_COMPLETE {
      Err(format!("readback framebuffer incomplete: {status:#x}"))
    } else {
      let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
      gl.read_pixels(
        0,
        0,
        width,
        height,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        glow::PixelPackData::Slice(Some(&mut pixels)),
      );
      Ok(pixels)
    };

    gl.bind_framebuffer(glow::FRAMEBUFFER, prev_framebuffer(prev_fbo));
    gl.delete_framebuffer(fbo);
    result
  }
}

/// Reorder a bottom-up RGBA8 readback (`read_window_pixels`) into top-down
/// rows, the layout every other pixel read of the crate hands out.
pub(crate) fn flip_rows(pixels: Vec<u8>, size: ISize) -> Vec<u8> {
  let row_bytes = size.width.max(0) as usize * 4;
  let rows = size.height.max(0) as usize;
  if pixels.len() != row_bytes * rows {
    return pixels;
  }
  let mut flipped = Vec::with_capacity(pixels.len());
  for y in (0..rows).rev() {
    flipped.extend_from_slice(&pixels[y * row_bytes..(y + 1) * row_bytes]);
  }
  flipped
}

/// Read back the window framebuffer's RGBA8 pixels (`window`: None is FBO
/// 0, Some the headless window target; bottom-up rows as GL stores them,
/// `flip_rows` turns them top-down). Called on the raster thread after a
/// frame's draw, which glReadPixels implicitly waits on.
pub(crate) fn read_window_pixels(gl: &glow::Context, window: Option<glow::NativeFramebuffer>, size: ISize) -> Vec<u8> {
  let (width, height) = (size.width as i32, size.height as i32);
  let mut pixels = vec![0u8; (width.max(0) as usize) * (height.max(0) as usize) * 4];
  unsafe {
    let prev_fbo = gl.get_parameter_i32(glow::READ_FRAMEBUFFER_BINDING);
    if window.is_none() && window_samples(gl) >= 2 {
      // glReadPixels cannot read a multisampled framebuffer: resolve the
      // window rect into a temporary single-sample FBO first.
      let prev_draw = gl.get_parameter_i32(glow::DRAW_FRAMEBUFFER_BINDING);
      let prev_rbo = gl.get_parameter_i32(glow::RENDERBUFFER_BINDING);
      if let (Ok(rbo), Ok(fbo)) = (gl.create_renderbuffer(), gl.create_framebuffer()) {
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(rbo));
        gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, width, height);
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(fbo));
        gl.framebuffer_renderbuffer(glow::DRAW_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(rbo));
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
        gl.blit_framebuffer(0, 0, width, height, 0, 0, width, height, glow::COLOR_BUFFER_BIT, glow::NEAREST);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
        gl.read_pixels(
          0,
          0,
          width,
          height,
          glow::RGBA,
          glow::UNSIGNED_BYTE,
          glow::PixelPackData::Slice(Some(&mut pixels)),
        );
        gl.delete_framebuffer(fbo);
        gl.delete_renderbuffer(rbo);
      }
      gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, prev_framebuffer(prev_draw));
      gl.bind_renderbuffer(glow::RENDERBUFFER, prev_renderbuffer(prev_rbo));
    } else {
      gl.bind_framebuffer(glow::READ_FRAMEBUFFER, window);
      gl.read_pixels(
        0,
        0,
        width,
        height,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        glow::PixelPackData::Slice(Some(&mut pixels)),
      );
    }
    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, prev_framebuffer(prev_fbo));
  }
  pixels
}

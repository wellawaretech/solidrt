//! The GL side of the crate, raster-thread-only: context bootstrap
//! (context), the retained offscreen rig and its capability probes (rig),
//! the display-list draw paths into textures, layers, and the window (draw),
//! pixel readback (readback), and the executors behind the `gpu` protocol
//! vocabulary - stage compile/link and programs (program), vertex buffers
//! (buffer), render targets (target), pass execution (pass), GL textures and
//! the sampler cache (texture), and pass timing (timing). Every function
//! here runs on the raster thread with the process's single GL context
//! current; the thread contract is that nothing outside this module, raster/
//! and the raster-thread bootstrap in threads.rs touches GL.

mod buffer;
mod context;
mod draw;
mod entry;
mod pass;
mod program;
mod readback;
mod rig;
mod robustness;
mod slicing;
mod staging;
mod storage;
mod tap;
mod target;
mod texture;
mod timing;

pub(crate) use buffer::{release_buffer, GpuBuffer};
pub(crate) use context::{create_gl_context, create_renderer, query_limits, WindowBinding};
pub(crate) use draw::{
  draw_in_storage, render_display_list_into_texture, render_display_list_to_layer, render_display_list_to_texture,
  render_display_list_to_window,
};
pub(crate) use entry::EntryBuffers;
pub(crate) use pass::{
  composite_program_over_window, copy_program_into_window, render_program_to_fbo, render_program_to_window,
  take_vertices, PassInput, TILE_CLEAR_FRAGMENT,
};
#[cfg(test)]
pub(crate) use program::{
  apply_header, first_directive_is_version, reads_instance_id, FLIP_Y_UNIFORM, HAS_VERSION_MESSAGE,
  NEEDS_VERSION_MESSAGE, VERTEX_SRC,
};
pub(crate) use program::{
  begin_compile_stage, check_header, compile_stage, declared_uniform_names, delete_stage, finish_compile_stage,
  release_pipeline, release_program, stage_ready, CompiledStage, PendingProgram, PendingStage, RenderPipeline,
  ShaderProgram,
};
pub(crate) use readback::{
  begin_read_texture, finish_read, flip_rows, pack_readback_works, read_ready, read_texture_pixels, read_window_pixels,
  PackPool, PendingRead,
};
pub(crate) use rig::{
  forget_window_samples, msrtt, probe_msrtt, supports_invalidate, window_fast_path, window_samples, MsrttFns,
  OffscreenRig, MSAA_SAMPLES,
};
#[cfg(test)]
pub(crate) use robustness::reset_status_entry;
pub(crate) use robustness::{ResetStatus, Robustness};
pub(crate) use slicing::take_slice_report;
#[cfg(test)]
pub(crate) use slicing::{
  Bound, Issue, RateMeter, SliceAxis, SliceGauge, SlicePlan, SLICE_MIN_WORK, SUBMISSION_BUDGET_MICROS,
};
pub(crate) use staging::UploadStaging;
pub(crate) use storage::create_layer_target;
pub(crate) use tap::TapReadback;
pub use tap::TapRect;
pub(crate) use target::{GroupDraw, RebuildRegistries, ShaderTexture};
pub(crate) use texture::{warm_compare_sampler, GpuTexture, SamplerCache};
#[cfg(test)]
pub(crate) use timing::{FrameExec, Span, SpanQueue};
pub(crate) use timing::{FrameFold, PassTimer, Timed};

use std::num::NonZeroU32;

// A previously-read GL binding (glGetIntegerv name) as a glow handle, for
// restoring state after a pass touches it: 0 maps back to "unbound".
fn prev_texture(name: i32) -> Option<glow::NativeTexture> {
  NonZeroU32::new(name as u32).map(glow::NativeTexture)
}
fn prev_framebuffer(name: i32) -> Option<glow::NativeFramebuffer> {
  NonZeroU32::new(name as u32).map(glow::NativeFramebuffer)
}
fn prev_program(name: i32) -> Option<glow::NativeProgram> {
  NonZeroU32::new(name as u32).map(glow::NativeProgram)
}
fn prev_vertex_array(name: i32) -> Option<glow::NativeVertexArray> {
  NonZeroU32::new(name as u32).map(glow::NativeVertexArray)
}
fn prev_buffer(name: i32) -> Option<glow::NativeBuffer> {
  NonZeroU32::new(name as u32).map(glow::NativeBuffer)
}
fn prev_sampler(name: i32) -> Option<glow::NativeSampler> {
  NonZeroU32::new(name as u32).map(glow::NativeSampler)
}

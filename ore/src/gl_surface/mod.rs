//! The GL side of the window: where the GL libraries come from, and the
//! GL surface the drawing thread presents through.
//!
//! The libraries (`libraries.rs`): their names on each platform and the
//! places one is looked for, which a caller that asks EGL itself loads
//! from (`egl_library_candidates`, `gles_library_candidates`); and, for a
//! host that carries its own (a single-file packed executable that holds
//! ANGLE), the preload of a library into the process (`preload_library`)
//! and the full path SDL loads it from (`set_library_path`), so SDL loads
//! exactly that file instead of opening a bare library name. Main thread,
//! before the window opens. Not on iOS: SDL loads no GL library there, and
//! ore loads ANGLE from the bundle's `Frameworks/` itself.
//!
//! The surface (`GlSurface`): a `Send` handle onto the window's GL context
//! for the one thread that draws (make current, swap, proc address), with
//! the macOS swap pacer inside its swap (`display_link`) and the probe of
//! the GPU device behind the EGL display (`DeviceProbe`). The context
//! itself is created, destroyed and recreated on the main thread by the
//! window (`crate::window::Window`), which owns it.
//!
//! Two implementations of the one contract: `surface.rs` over SDL's GL
//! calls (SDL's EGL, or its native GL), and on iOS `metal_surface.rs` over
//! ANGLE's EGL, which ore loads and drives itself on the window's Metal
//! view, since SDL's UIKit driver has no EGL. Each exports `GlSurface`,
//! the owned `Context`, `create_context`, `release_for_drawing` and
//! `discard_lost`.

mod device_loss;
#[cfg(target_os = "macos")]
mod display_link;
#[cfg(any(target_os = "ios", test))]
pub(crate) mod egl_error;
pub(crate) mod libraries;
#[cfg(target_os = "ios")]
pub(crate) mod metal_surface;
#[cfg(not(target_os = "ios"))]
mod surface;

pub use device_loss::DeviceProbe;
pub use libraries::{egl_library_candidates, gles_library_candidates, preload_library, set_library_path, GlLibrary};
#[cfg(target_os = "ios")]
pub use metal_surface::GlSurface;
#[cfg(target_os = "ios")]
pub(crate) use metal_surface::{create_context, discard_lost, release_for_drawing, Context};
#[cfg(not(target_os = "ios"))]
pub use surface::GlSurface;
#[cfg(not(target_os = "ios"))]
pub(crate) use surface::{create_context, discard_lost, release_for_drawing, Context};

/// The swap interval for window presents: 1 everywhere. The blocking swap
/// is the frame pacer on desktop and the stock EGL sync path on Android;
/// async mode (0) was measured no better on the 2017 MediaTek TV during the
/// swap-latency investigation (okf/backlog/android-surface-swap-latency.md).
const WINDOW_SWAP_INTERVAL: i32 = 1;

/// Whether a context loss takes the whole EGL display with it, so that the
/// recovery recreates the window (`Window::recreate_gl`). Where ANGLE
/// translates GL (Windows over D3D11, macOS over Metal), a device loss
/// marks the whole EGL display lost and every later EGL call fails with
/// EGL_CONTEXT_LOST until eglTerminate, which SDL issues when the last GL
/// window goes (measured, okf/done/gpu-context-loss.md). Adreno's driver
/// is the same on Android: after a KGSL fault a new context on the same
/// window is born dead (its creation already fails a GPU submission, its
/// extension list reads empty, every pass errors; measured on the SM-T500,
/// okf/backlog/splat-adreno-gpu-fault.md), so the display is terminated
/// there too; SDL's Android backend recreates its one window on the same
/// native surface. On Mesa a loss is per context, and a new context on the
/// same window recovers it.
pub const LOSS_TAKES_DISPLAY: bool = cfg!(any(target_os = "windows", target_os = "macos", target_os = "android"));

//! The GL side of the window: where the GL libraries come from, and the
//! GL surface the drawing thread presents through.
//!
//! The library path: the full path of a GL library SDL loads, for a host
//! that carries its own (a single-file packed executable that extracts
//! ANGLE into its cache), so SDL loads exactly that file instead of
//! opening a bare library name. Main thread, before the window opens. Not
//! on iOS: SDL loads no GL library there, and ore loads ANGLE from the
//! bundle's `Frameworks/` itself.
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
#[cfg(target_os = "ios")]
pub(crate) mod metal_surface;
#[cfg(not(target_os = "ios"))]
mod surface;

pub use device_loss::DeviceProbe;
#[cfg(target_os = "ios")]
pub(crate) use metal_surface::{create_context, discard_lost, release_for_drawing, Context};
#[cfg(target_os = "ios")]
pub use metal_surface::{GlSurface, EGL_FRAMEWORK_BINARY};
#[cfg(not(target_os = "ios"))]
pub use surface::GlSurface;
#[cfg(not(target_os = "ios"))]
pub(crate) use surface::{create_context, discard_lost, release_for_drawing, Context};

/// The swap interval for window presents: 1 everywhere. The blocking swap
/// is the frame pacer on desktop and the stock EGL sync path on Android;
/// async mode (0) was measured no better on the 2017 MediaTek TV during the
/// swap-latency investigation (okf/backlog/android-surface-swap-latency.md).
const WINDOW_SWAP_INTERVAL: i32 = 1;

/// A GL library SDL loads by path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlLibrary {
  /// The EGL library (SDL_HINT_EGL_LIBRARY).
  Egl,
  /// The OpenGL ES library (SDL_HINT_OPENGL_LIBRARY).
  Gles,
}

/// Name the full path SDL loads `library` from, so it loads exactly that
/// file instead of dlopen-ing a bare name. Call it before the window is
/// created: SDL reads the hint when it loads the GL library for the window.
pub fn set_library_path(library: GlLibrary, path: &std::path::Path) {
  let hint = match library {
    GlLibrary::Egl => "SDL_EGL_LIBRARY",
    GlLibrary::Gles => "SDL_OPENGL_LIBRARY",
  };
  sdl3::hint::set(hint, &path.to_string_lossy());
}

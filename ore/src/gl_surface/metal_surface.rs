//! The GL surface on iOS: the contract of `surface.rs` (a `Send` handle
//! onto the window's GL context for the thread that draws, and the
//! context's creation on the main thread), over ANGLE's EGL on its Metal
//! backend instead of SDL's GL calls. SDL's UIKit driver has no EGL (its
//! GL is EAGL, Apple's deprecated GLES), so ore makes the surface itself:
//! SDL gives the window a Metal view, the view's `CAMetalLayer` is ANGLE's
//! native window, and the display, the config, the surface and the ES 3
//! context are EGL objects ore owns.
//!
//! ANGLE's libEGL is loaded from the bundle's `Frameworks/` folder at the
//! first use and stays loaded for the process life. Nothing links it, so a
//! build needs no ANGLE.
//!
//! Thread rule: `create_context` and `discard_lost` run on the main thread
//! (the Metal view is a UIView, `crate::window::Window` owns the context);
//! every `GlSurface` method runs on the one thread that draws. The context
//! is never current on the main thread: nothing makes it current until the
//! drawing thread does.
//!
//! Pacing: `eglSwapInterval` does nothing in ANGLE's Metal backend on iOS,
//! and its swap does not wait. A `CAMetalLayer` presents on the display's
//! refresh there, and the wait happens where ANGLE takes the layer's next
//! drawable, at the first draw of the frame after: the loop cannot outrun
//! the display, and the surface has no pacer of its own
//! (okf/notes/gpu-driver-faults.md, "eglSwapInterval(1) does not block the
//! swap", ANGLE over Metal).

use std::cell::RefCell;
use std::ffi::{c_void, CStr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use khronos_egl as egl;
use sdl3::sys::metal::{SDL_MetalView, SDL_Metal_CreateView, SDL_Metal_DestroyView, SDL_Metal_GetLayer};

use super::egl_error::failure;
use super::{DeviceProbe, WINDOW_SWAP_INTERVAL};

/// ANGLE's EGL, loaded at run time.
pub(crate) type Egl = egl::DynamicInstance<egl::EGL1_5>;

/// Where ANGLE's libEGL sits, from the executable's folder: a framework in
/// the app bundle. libEGL loads libGLESv2 itself, from the framework beside
/// it. Public for alloy's own EGL queries (buffer age, the surface's sample
/// count), which must load the same library.
pub const EGL_FRAMEWORK_BINARY: &str = "Frameworks/libEGL.framework/libEGL";

// EGL_ANGLE_platform_angle and EGL_ANGLE_platform_angle_metal
// (EGL/eglext_angle.h): the platform of an ANGLE display, the attribute
// that names its backend, and the Metal backend.
const EGL_PLATFORM_ANGLE_ANGLE: egl::Enum = 0x3202;
const EGL_PLATFORM_ANGLE_TYPE_ANGLE: egl::Attrib = 0x3203;
const EGL_PLATFORM_ANGLE_TYPE_METAL_ANGLE: egl::Attrib = 0x3489;

// EGL_EXT_create_context_robustness: the context attribute that asks for
// reset notification, and the strategy that loses the context on a reset
// (see surface.rs for what goes wrong without it).
const EGL_CONTEXT_OPENGL_RESET_NOTIFICATION_STRATEGY_EXT: egl::Int = 0x3138;
const EGL_LOSE_CONTEXT_ON_RESET_EXT: egl::Int = 0x31BF;

/// The OpenGL ES major version of the context: the 3.0 the other
/// platforms ask SDL for.
const GLES_MAJOR_VERSION: egl::Int = 3;

/// Bits per color channel of the window's config, alpha included: asked
/// for explicitly, never left to the config sort
/// (okf/notes/gpu-driver-faults.md, the RGB565 window buffer). ANGLE's
/// Metal configs carry alpha in every case.
const COLOR_CHANNEL_BITS: egl::Int = 8;

/// Stencil bits of the window's config, as on the other platforms.
const STENCIL_BITS: egl::Int = 8;

// Whether EGL granted the reset-notification attribute: 0 = not asked yet,
// 1 = granted, 2 = refused (contexts are created without it from then on),
// as in surface.rs.
static RESET_NOTIFICATION: AtomicU8 = AtomicU8::new(RESET_NOTIFICATION_UNTRIED);
const RESET_NOTIFICATION_UNTRIED: u8 = 0;
const RESET_NOTIFICATION_GRANTED: u8 = 1;
const RESET_NOTIFICATION_REFUSED: u8 = 2;

/// Whether the last context was created with reset notification.
#[cfg(test)]
pub(crate) fn reset_notification_granted() -> bool {
  RESET_NOTIFICATION.load(Ordering::Relaxed) == RESET_NOTIFICATION_GRANTED
}

/// ANGLE's EGL, loaded on the first call and never unloaded: an unload
/// tears down ANGLE's state, and a later `eglInitialize` cannot recover
/// (okf/notes/gpu-driver-faults.md, "Unloading ANGLE's libraries"). The
/// error names the file it looked for.
pub(crate) fn egl() -> Result<&'static Egl, String> {
  static EGL: OnceLock<Result<Egl, String>> = OnceLock::new();
  EGL.get_or_init(load_egl).as_ref().map_err(String::clone)
}

fn load_egl() -> Result<Egl, String> {
  let path = egl_framework_binary()?;
  // SAFETY: loading ANGLE's libEGL runs its initializers, which have no
  // precondition; the file is the one the app bundle ships.
  unsafe { Egl::load_required_from_filename(&path) }.map_err(|e| {
    format!(
      "ANGLE's EGL library did not load from {} ({e}); the runtime needs ANGLE's frameworks in the app bundle",
      path.display()
    )
  })
}

fn egl_framework_binary() -> Result<PathBuf, String> {
  let executable = std::env::current_exe().map_err(|e| format!("the executable's path is unknown ({e})"))?;
  let folder = executable.parent().ok_or("the executable has no folder")?;
  Ok(folder.join(EGL_FRAMEWORK_BINARY))
}

// The message for a failed EGL call, from the error khronos-egl read.
fn egl_failure(call: &'static str) -> impl Fn(egl::Error) -> String {
  move |e| failure(call, e.native())
}

/// The part of the GL setup that needs no window: ANGLE's display on the
/// Metal backend, initialized, the window's config and the ES 3 context.
pub(crate) struct Session {
  pub(crate) display: egl::Display,
  pub(crate) config: egl::Config,
  pub(crate) context: egl::Context,
}

impl Session {
  /// Initialize the display and create the context; nothing is current
  /// afterwards. A display terminated before (`close`) initializes again:
  /// ANGLE hands out the same display for the same attributes.
  pub(crate) fn open() -> Result<Session, String> {
    let egl = egl()?;
    let display_attribs = [EGL_PLATFORM_ANGLE_TYPE_ANGLE, EGL_PLATFORM_ANGLE_TYPE_METAL_ANGLE, egl::ATTRIB_NONE];
    // SAFETY: the ANGLE platform takes the default native display, and the
    // attribute list is terminated.
    let display = unsafe { egl.get_platform_display(EGL_PLATFORM_ANGLE_ANGLE, egl::DEFAULT_DISPLAY, &display_attribs) }
      .map_err(egl_failure("eglGetPlatformDisplay"))?;
    let (major, minor) = egl.initialize(display).map_err(egl_failure("eglInitialize"))?;
    let build = || -> Result<(egl::Config, egl::Context), String> {
      egl.bind_api(egl::OPENGL_ES_API).map_err(egl_failure("eglBindAPI"))?;
      let config_attribs = [
        egl::SURFACE_TYPE,
        egl::WINDOW_BIT,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_ES3_BIT,
        egl::RED_SIZE,
        COLOR_CHANNEL_BITS,
        egl::GREEN_SIZE,
        COLOR_CHANNEL_BITS,
        egl::BLUE_SIZE,
        COLOR_CHANNEL_BITS,
        egl::ALPHA_SIZE,
        COLOR_CHANNEL_BITS,
        egl::STENCIL_SIZE,
        STENCIL_BITS,
        egl::NONE,
      ];
      let config = egl
        .choose_first_config(display, &config_attribs)
        .map_err(egl_failure("eglChooseConfig"))?
        .ok_or("no EGL config offers an ES 3.0 RGBA8 window with a stencil buffer")?;
      Ok((config, create_egl_context(egl, display, config)?))
    };
    match build() {
      Ok((config, context)) => {
        log::info!("[ore] EGL {major}.{minor} on ANGLE's Metal backend");
        Ok(Session { display, config, context })
      }
      Err(e) => {
        if let Err(e) = egl.terminate(display) {
          log::debug!("[ore] {}", failure("eglTerminate", e.native()));
        }
        Err(e)
      }
    }
  }

  /// Destroy the context and terminate the display, which ends a lost
  /// display's lost state. The context must be current on no thread.
  pub(crate) fn close(self) {
    let Ok(egl) = egl() else { return };
    if let Err(e) = egl.destroy_context(self.display, self.context) {
      log::debug!("[ore] {}", failure("eglDestroyContext", e.native()));
    }
    if let Err(e) = egl.terminate(self.display) {
      log::warn!("[ore] {}", failure("eglTerminate", e.native()));
    }
  }
}

// The ES 3 context, with reset notification where EGL grants it: the first
// creation asks, and a refusal is remembered, so every later context - the
// context-loss recovery's included - is created the way the first one
// succeeded (as surface.rs does through SDL).
fn create_egl_context(egl: &Egl, display: egl::Display, config: egl::Config) -> Result<egl::Context, String> {
  if RESET_NOTIFICATION.load(Ordering::Relaxed) != RESET_NOTIFICATION_REFUSED {
    let attribs = [
      egl::CONTEXT_MAJOR_VERSION,
      GLES_MAJOR_VERSION,
      EGL_CONTEXT_OPENGL_RESET_NOTIFICATION_STRATEGY_EXT,
      EGL_LOSE_CONTEXT_ON_RESET_EXT,
      egl::NONE,
    ];
    match egl.create_context(display, config, None, &attribs) {
      Ok(context) => {
        RESET_NOTIFICATION.store(RESET_NOTIFICATION_GRANTED, Ordering::Relaxed);
        return Ok(context);
      }
      Err(e) => {
        log::info!(
          "[ore] GL context without reset notification: EGL refused the attribute ({})",
          failure("eglCreateContext", e.native())
        );
        RESET_NOTIFICATION.store(RESET_NOTIFICATION_REFUSED, Ordering::Relaxed);
      }
    }
  }
  let attribs = [egl::CONTEXT_MAJOR_VERSION, GLES_MAJOR_VERSION, egl::NONE];
  egl
    .create_context(display, config, None, &attribs)
    .map_err(|e| format!("Failed to create GL context: {}", failure("eglCreateContext", e.native())))
}

// The window's Metal view, SDL's: a UIView whose layer is a CAMetalLayer.
// Dropping it destroys the view. Main thread only, as a UIView is.
struct MetalView(SDL_MetalView);

impl MetalView {
  fn create(window: &sdl3::video::Window) -> Result<MetalView, String> {
    // SAFETY: a live window, on the main thread; null on failure.
    let view = unsafe { SDL_Metal_CreateView(window.raw()) };
    if view.is_null() {
      return Err(format!("Failed to create the window's Metal view: {}", crate::sdl_error()));
    }
    Ok(MetalView(view))
  }

  // The view's CAMetalLayer, which the view owns.
  fn layer(&self) -> Result<*mut c_void, String> {
    // SAFETY: a live view of SDL's; null on failure.
    let layer = unsafe { SDL_Metal_GetLayer(self.0) };
    if layer.is_null() {
      return Err(format!("The window's Metal view has no layer: {}", crate::sdl_error()));
    }
    Ok(layer)
  }
}

impl Drop for MetalView {
  fn drop(&mut self) {
    // SAFETY: the view SDL_Metal_CreateView returned, destroyed once, on
    // the main thread, before its window (the Window's field order).
    unsafe { SDL_Metal_DestroyView(self.0) };
  }
}

/// The window's GL context as the window owns it: the Metal view, and the
/// EGL display, surface and context on its layer. Dropping it destroys the
/// view alone and leaves the EGL objects to the process end: at that point
/// the drawing thread is parked with the context current, and a context
/// current on a parked thread is destroyed by nobody
/// (okf/notes/gpu-driver-faults.md, "Destroying a context after it was
/// released from its thread faults"). ANGLE holds its own reference on the
/// layer. `discard_lost` is the teardown that destroys them.
pub(crate) struct Context {
  // Field order is drop order; only the view has a destructor.
  session: Session,
  surface: egl::Surface,
  view: MetalView,
}

/// The window's GL context, on a new Metal view of `window`, with reset
/// notification where EGL grants it. Current on no thread afterwards.
/// Main thread only.
pub(crate) fn create_context(window: &sdl3::video::Window) -> Result<Context, String> {
  let view = MetalView::create(window)?;
  let layer = view.layer()?;
  let session = Session::open()?;
  let egl = egl()?;
  // SAFETY: the layer is a live CAMetalLayer, the native window type of
  // ANGLE's Metal backend, which keeps its own reference on it.
  match unsafe { egl.create_window_surface(session.display, session.config, layer, None) } {
    Ok(surface) => Ok(Context { session, surface, view }),
    Err(e) => {
      session.close();
      Err(format!("Failed to create the window's GL surface: {}", failure("eglCreateWindowSurface", e.native())))
    }
  }
}

/// A surface onto `context` for the drawing thread. Nothing to release:
/// the context was never current on this thread.
pub(crate) fn release_for_drawing(_window: &sdl3::video::Window, context: &Context) -> Result<GlSurface, String> {
  Ok(GlSurface {
    egl: egl()?,
    display: context.session.display,
    surface: context.surface,
    context: context.session.context,
    last_error: RefCell::new(String::new()),
  })
}

/// Let go of a context lost to a reset, which its thread released: the
/// surface and the context are destroyed and the display terminated, with
/// or without the window. A loss under ANGLE marks the whole display lost
/// until it is terminated, and here the display is ore's own to terminate,
/// so the window stays; the next `create_context` initializes the display
/// afresh on a new Metal view. Main thread only.
pub(crate) fn discard_lost(context: Context, _with_window: bool) {
  let Context { session, surface, view } = context;
  if let Ok(egl) = egl() {
    if let Err(e) = egl.destroy_surface(session.display, surface) {
      log::debug!("[ore] {}", failure("eglDestroySurface", e.native()));
    }
  }
  session.close();
  drop(view);
}

/// A Send handle onto a window's GL context for the thread that draws:
/// make-current, swap, proc address. Non-owning: the Window owns the
/// context and the window, and outlives every use (it lives on the main
/// thread for the run; a recreate hands out a new surface after the old
/// one was released and dropped).
pub struct GlSurface {
  egl: &'static Egl,
  display: egl::Display,
  surface: egl::Surface,
  context: egl::Context,
  /// The last failed call's message, which `error()` hands out: EGL keeps
  /// an error only until it is read, and the binding reads it.
  last_error: RefCell<String>,
}

// SAFETY: the three handles are plain EGL handles any thread may pass to
// EGL; the context is current on at most one thread at a time (the
// drawing thread binds it, the main thread never does), and the Window
// that owns the EGL objects outlives the surface (see the type doc).
unsafe impl Send for GlSurface {}

impl GlSurface {
  // Keep a failed call's message for `error()`; true on success.
  fn check(&self, call: &str, result: Result<(), egl::Error>) -> bool {
    match result {
      Ok(()) => true,
      Err(e) => {
        *self.last_error.borrow_mut() = failure(call, e.native());
        false
      }
    }
  }

  /// Make the context current on the calling thread; false with the detail
  /// in `error()`. No unbind first, unlike the SDL path: nothing sits
  /// between this call and eglMakeCurrent to short-circuit it.
  pub fn make_current(&self) -> bool {
    let bound = self.egl.make_current(self.display, Some(self.surface), Some(self.surface), Some(self.context));
    self.check("eglMakeCurrent", bound)
  }

  /// Make no context current on the calling thread: the step before the
  /// main thread destroys the context (a context-loss recovery). False
  /// with the detail in `error()`.
  pub fn release(&self) -> bool {
    self.check("eglMakeCurrent", self.egl.make_current(self.display, None, None, None))
  }

  /// Present the backbuffer. False on failure, with the detail in
  /// `error()`: a lost context reads `EGL_CONTEXT_LOST` there. Call only
  /// from the thread the context is current on.
  pub fn swap(&self) -> bool {
    self.check("eglSwapBuffers", self.egl.swap_buffers(self.display, self.surface))
  }

  /// Assert WINDOW_SWAP_INTERVAL on the current binding; false with the
  /// detail in `error()`. ANGLE's Metal backend takes it and does nothing
  /// with it on iOS (see the module doc).
  pub fn set_swap_interval(&self) -> bool {
    self.check("eglSwapInterval", self.egl.swap_interval(self.display, WINDOW_SWAP_INTERVAL))
  }

  /// The GL entry point `name`, null when the GL library has none. ANGLE's
  /// eglGetProcAddress answers the GLES entry points too.
  pub fn proc_address(&self, name: &CStr) -> *const c_void {
    let Ok(name) = name.to_str() else { return std::ptr::null() };
    self.egl.get_proc_address(name).map(|f| f as *const c_void).unwrap_or(std::ptr::null())
  }

  /// The last failed call's EGL error on this surface.
  pub fn error(&self) -> String {
    let error = self.last_error.borrow();
    if error.is_empty() {
      "no EGL error".to_string()
    } else {
      error.clone()
    }
  }

  /// The device behind the EGL display: nothing to ask on this platform
  /// (device_loss.rs).
  pub fn device_probe(&self) -> DeviceProbe {
    DeviceProbe::resolve()
  }
}

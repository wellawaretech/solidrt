//! Android's display scale after a density change. SDL reads the density
//! once, at video init (SDL_androidvideo.c: `Android_ScreenDensity` into
//! the display's content scale), and never again: a later push of the
//! density from Java is stored and dropped, and SDL has no public call that
//! sets a display's content scale. So when the user changes the display
//! size under a running activity (`density` in its configChanges), the
//! activity reports the new density here, and the window's display scale
//! (`Window::display_scale`) reads it in place of SDL's from then on. The
//! pump's watch sees the scale move and reports a resize and the display
//! facts. Other platforms never report one.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use crate::platform::Waker;

// Android's baseline density: one dp is one pixel at 160 dpi (mdpi), so
// the scale is the density over it, as SDL computes it at init.
const BASELINE_DENSITY_DPI: f32 = 160.0;

// The reported scale's f32 bits; 0 while nothing was reported (0.0 is no
// scale a display has).
static REPORTED_SCALE_BITS: AtomicU32 = AtomicU32::new(0);
static WAKER: Mutex<Option<Waker>> = Mutex::new(None);

/// The pump's waker, so a report arriving while it sleeps on the SDL event
/// queue is noticed. Set once, by `Platform::init`.
pub(crate) fn set_waker(waker: Waker) {
  *WAKER.lock().expect("reported scale waker lock poisoned") = Some(waker);
}

/// The display's density in dpi (Android's `Configuration.densityDpi`), as
/// the activity reports it on a configuration change. Any thread. A
/// density of zero or less is ignored; an unchanged one wakes nothing.
pub fn set_density_dpi(dpi: i32) {
  if dpi <= 0 {
    return;
  }
  let scale = dpi as f32 / BASELINE_DENSITY_DPI;
  if REPORTED_SCALE_BITS.swap(scale.to_bits(), Ordering::Relaxed) == scale.to_bits() {
    return;
  }
  if let Some(waker) = WAKER.lock().expect("reported scale waker lock poisoned").as_ref() {
    waker.wake();
  }
}

// Receives the display density from SolidRTActivity on a configuration
// change (the user's display-size setting): SDL reads the density once, at
// start, so a new one comes from here. The env/class pointers are unused.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTActivity_nativeDisplayDensity(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  density_dpi: core::ffi::c_int,
) {
  set_density_dpi(density_dpi as i32);
}

/// The scale the platform reported, or None before any report.
pub(crate) fn reported() -> Option<f32> {
  let bits = REPORTED_SCALE_BITS.load(Ordering::Relaxed);
  (bits != 0).then(|| f32::from_bits(bits))
}

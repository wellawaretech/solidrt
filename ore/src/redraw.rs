//! Android's held redraws. SDL's SurfaceView sits beneath a window that is
//! see-through over it, so a surface without a frame shows whatever is
//! beneath the app (the launcher, during a launch). SolidRTSurface.java
//! therefore holds each redraw the platform asks of the surface - the
//! window's own draw, the splash's removal - until the engine has drawn into
//! it. The ask arrives here with a generation, the main loop decides which
//! swap answers it (see alloy's liveness.rs), and the answer goes back with
//! that generation, so a late answer to an older ask never releases a newer
//! one. Other platforms never ask.

use std::sync::{Mutex, PoisonError};

use crate::platform::Waker;

static PENDING: Mutex<Option<i32>> = Mutex::new(None);
static WAKER: Mutex<Option<Waker>> = Mutex::new(None);

/// The pump's waker, so an ask arriving while the pump waits is noticed.
/// Set once, by `Platform::init`.
pub(crate) fn set_waker(waker: Waker) {
  *WAKER.lock().unwrap_or_else(PoisonError::into_inner) = Some(waker);
}

/// The platform holds a redraw until the surface has a frame. Called on the
/// Android UI thread; at a launch this comes before the main loop exists,
/// and the loop takes it on its first iteration.
pub fn request(generation: i32) {
  *PENDING.lock().unwrap_or_else(PoisonError::into_inner) = Some(generation);
  if let Some(waker) = WAKER.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
    waker.wake();
  }
}

// Receives a held redraw from SolidRTSurface (Android UI thread): the
// platform shows the window only once the surface has a frame built after
// this ask, and the answer goes back with the generation. The env/class
// pointers are unused.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTSurface_nativeRedrawNeeded(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  generation: core::ffi::c_int,
) {
  request(generation as i32);
}

/// The ask since the last take, if any; a newer one replaces an older.
pub fn take() -> Option<i32> {
  PENDING.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// Answer the held redraw `generation`: a frame built after the ask has
/// reached the surface.
pub fn answer(generation: i32) {
  #[cfg(target_os = "android")]
  match crate::android::with_activity("redraw answer", |env, activity| {
    let class = env.get_object_class(activity)?;
    env.call_static_method(
      &class,
      jni::jni_str!("redrawPresented"),
      jni::jni_sig!("(I)V"),
      &[jni::objects::JValue::Int(generation)],
    )?;
    Ok(())
  }) {
    // No activity: nothing asked for a redraw, so nothing to answer.
    Ok(()) | Err(crate::android::ActivityError::NoActivity) => {}
    Err(crate::android::ActivityError::Failed(e)) => {
      log::warn!("[ore] {e}; the platform shows the window at its own timeout")
    }
  }
  #[cfg(not(target_os = "android"))]
  let _ = generation;
}

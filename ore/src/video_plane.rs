//! The video plane: a platform surface beneath the window that a decoder
//! renders straight into, composited by the system under the (translucent)
//! UI. On Android it is a SurfaceView beneath SDL's surface, composited by
//! SurfaceFlinger; ore owns it as the JNI seam to the activity and hands it
//! to a `video_codec::Decoder` as its target. One plane at a time. The
//! contract is the same on every target; only Android has a plane today, so
//! elsewhere `supported` is false, `create` errs, `lost` is false and
//! `vsync_ns` is None. See okf/done/android-video-punch-through.md.

#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

#[cfg(target_os = "android")]
use ndk::native_window::NativeWindow;

// Set from the activity (JNI) when the system destroyed the plane's surface
// under us - the activity went to the background. Reset at creation. A
// static rather than a field so the report has somewhere to land whatever
// thread it arrives on; there is one plane at a time.
#[cfg(target_os = "android")]
static PLANE_LOST: AtomicBool = AtomicBool::new(false);

// The latest Choreographer frame time (CLOCK_MONOTONIC ns) the plane view
// reported, one per display frame while a plane is attached: the phase of
// the display's vsync grid. 0 = no sample yet (reset at creation). A static
// for the same reason as PLANE_LOST.
#[cfg(target_os = "android")]
static PLANE_VSYNC_NS: AtomicI64 = AtomicI64::new(0);

// Whether a plane exists right now. The raster thread reads it to decide
// whether the window's buffer must carry finished GPU work (see `active`);
// a static for the same reason as PLANE_LOST, and read from the raster
// thread rather than the one that owns the plane.
#[cfg(target_os = "android")]
static PLANE_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Whether this platform has a video plane.
pub fn supported() -> bool {
  cfg!(target_os = "android")
}

// Receives "the system destroyed the video plane's surface" from
// SolidRTActivity (the activity went to the background while a plane
// existed); the plane's owner reads it (`lost`) and ends playback. Any
// thread. The env/class pointers are unused.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTActivity_nativeVideoPlaneLost(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
) {
  PLANE_LOST.store(true, Ordering::Relaxed);
}

/// Whether the platform destroyed the current plane's surface (see
/// `VideoPlane::lost`). Any thread: the decoder's worker samples it.
/// False on every platform that has no plane.
pub fn lost() -> bool {
  #[cfg(target_os = "android")]
  {
    PLANE_LOST.load(Ordering::Relaxed)
  }
  #[cfg(not(target_os = "android"))]
  {
    false
  }
}

/// Whether a video plane is presenting beneath the window. The compositor
/// commits the plane and the window together, so while this is true the
/// window's buffer must not carry unfinished GPU work into that commit -
/// it would hold the video frame sharing it
/// (okf/notes/android-video-plane-compositing.md). Any thread; false on
/// every platform that has none.
pub fn active() -> bool {
  #[cfg(target_os = "android")]
  {
    PLANE_ACTIVE.load(Ordering::Relaxed)
  }
  #[cfg(not(target_os = "android"))]
  {
    false
  }
}

// Receives one Choreographer frame time (CLOCK_MONOTONIC ns) from the video
// plane view, on the UI thread, every display frame while a plane is
// attached: the vsync phase a decoder's worker snaps its release times to
// (`vsync_ns`). The env/class pointers are unused.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTActivity_nativeVideoPlaneVsync(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  frame_time_ns: i64,
) {
  PLANE_VSYNC_NS.store(frame_time_ns, Ordering::Relaxed);
}

/// The most recent vsync time reported for the plane, on the decoder's
/// release clock (`time::monotonic_ns`); None before the first sample, and
/// on every platform that has no plane. Any thread.
pub fn vsync_ns() -> Option<i64> {
  #[cfg(target_os = "android")]
  {
    match PLANE_VSYNC_NS.load(Ordering::Relaxed) {
      0 => None,
      ns => Some(ns),
    }
  }
  #[cfg(not(target_os = "android"))]
  {
    None
  }
}

/// How the video's picture fits the window on the plane (the compositor's
/// scale, free): letterboxed inside it, or cropped to fill it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaneFit {
  Contain,
  Cover,
}

// VideoPlaneView.FIT_* on the Java side.
#[cfg(target_os = "android")]
const FIT_CONTAIN: i32 = 0;
#[cfg(target_os = "android")]
const FIT_COVER: i32 = 1;

/// A live video plane. Dropping it removes the view from the activity; a
/// `video_codec::Decoder` rendering into it holds it until its codec has
/// released the surface. Usable from any thread, creation and drop
/// included (both go through `android::with_activity`, then `with_context`,
/// which attaches the calling thread under its name once a context is
/// published, and Java's `destroyVideoPlane` posts to its UI thread), so a
/// decoder's worker may own it and drop it after its codec. On a platform
/// without a plane no value exists: `create` errs.
#[cfg(target_os = "android")]
pub struct VideoPlane {
  window: NativeWindow,
  refresh_period_ns: i64,
  // The Java view, held so teardown removes exactly this plane: a reload
  // drops the old engine after the new one opened its plane, so "remove the
  // current plane" would take the new view (seen on the tablet).
  view: jni::objects::Global<jni::objects::JObject<'static>>,
}

#[cfg(target_os = "android")]
impl VideoPlane {
  /// Create the plane sized for a `video_width` x `video_height` picture.
  /// Blocks (on any thread; `android::with_activity` attaches it to the
  /// JavaVM) until the surface exists, at most a couple of seconds. Errs
  /// when a plane already exists or the surface does not come up.
  pub fn create(video_width: u32, video_height: u32, fit: PlaneFit) -> Result<VideoPlane, String> {
    let fit_code = match fit {
      PlaneFit::Contain => FIT_CONTAIN,
      PlaneFit::Cover => FIT_COVER,
    };
    let (window, view, refresh_period_ns) = with_activity(|env, activity| {
      let view = env
        .call_method(
          activity,
          jni::jni_str!("createVideoPlane"),
          jni::jni_sig!("(III)Lcom/solidrt/app/VideoPlaneView;"),
          &[
            jni::objects::JValue::Int(video_width as i32),
            jni::objects::JValue::Int(video_height as i32),
            jni::objects::JValue::Int(fit_code),
          ],
        )?
        .l()?;
      if view.is_null() {
        return Ok(None);
      }
      let surface =
        env.call_method(&view, jni::jni_str!("surface"), jni::jni_sig!("()Landroid/view/Surface;"), &[])?.l()?;
      let refresh_period_ns =
        env.call_method(&view, jni::jni_str!("refreshPeriodNs"), jni::jni_sig!("()J"), &[])?.j()?;
      // The casts bridge the jni crate (jni-sys 0.4) and ndk-sys (jni-sys
      // 0.3), which name the same ABI types in different crates. The
      // NativeWindow holds its own reference to the surface; the local
      // Surface ref goes with the env frame.
      // SAFETY: `env` is this thread's live JNI env and `surface` a live
      // local reference to an android.view.Surface, both valid for the call.
      let window = unsafe { NativeWindow::from_surface(env.get_raw() as *mut _, surface.as_raw() as *mut _) };
      let global = env.new_global_ref(&view)?;
      Ok(window.map(|w| (w, global, refresh_period_ns)))
    })?
    .ok_or_else(|| "video plane not created (one exists already, or its surface did not come up)".to_string())?;
    PLANE_LOST.store(false, Ordering::Relaxed);
    PLANE_VSYNC_NS.store(0, Ordering::Relaxed);
    PLANE_ACTIVE.store(true, Ordering::Relaxed);
    Ok(VideoPlane { window, view, refresh_period_ns })
  }

  /// The surface a decoder is configured with (`video_codec`'s backend).
  pub(crate) fn native_window(&self) -> &NativeWindow {
    &self.window
  }

  /// The display's refresh period in ns (the vsync grid's spacing; the
  /// phase is `vsync_ns()`), None when the display did not report a rate.
  pub fn refresh_period_ns(&self) -> Option<i64> {
    (self.refresh_period_ns > 0).then_some(self.refresh_period_ns)
  }

  /// Whether the platform destroyed the surface beneath this plane (the
  /// activity was backgrounded): the decoder rendering into it must stop
  /// and the plane is finished.
  pub fn lost(&self) -> bool {
    PLANE_LOST.load(Ordering::Relaxed)
  }
}

#[cfg(not(target_os = "android"))]
pub struct VideoPlane(std::convert::Infallible);

#[cfg(not(target_os = "android"))]
impl VideoPlane {
  /// No plane on this platform: errs.
  pub fn create(_video_width: u32, _video_height: u32, _fit: PlaneFit) -> Result<VideoPlane, String> {
    Err("video plane: not on this platform".to_string())
  }

  pub fn refresh_period_ns(&self) -> Option<i64> {
    match self.0 {}
  }

  pub fn lost(&self) -> bool {
    match self.0 {}
  }
}

#[cfg(target_os = "android")]
impl Drop for VideoPlane {
  fn drop(&mut self) {
    PLANE_ACTIVE.store(false, Ordering::Relaxed);
    let result = with_activity(|env, activity| {
      env.call_method(
        activity,
        jni::jni_str!("destroyVideoPlane"),
        jni::jni_sig!("(Lcom/solidrt/app/VideoPlaneView;)V"),
        &[jni::objects::JValue::Object(self.view.as_obj())],
      )?;
      Ok(())
    });
    if let Err(e) = result {
      log::warn!("[ore] Video plane teardown: {e}");
    }
  }
}

// The plane lives in the activity's layout: no activity, no plane.
#[cfg(target_os = "android")]
fn with_activity<T>(
  f: impl FnOnce(&mut jni::Env<'_>, &jni::objects::JObject<'_>) -> Result<T, jni::errors::Error>,
) -> Result<T, String> {
  crate::android::with_activity("video plane", f).map_err(|e| match e {
    crate::android::ActivityError::NoActivity => "video plane: no activity".to_string(),
    crate::android::ActivityError::Failed(e) => e,
  })
}

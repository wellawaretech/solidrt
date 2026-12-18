//! The platform's touch tuning: the finger thresholds its own toolkit
//! measures against, in logical points (`crate::display::TouchMetrics`).
//!
//! - Android: `ViewConfiguration` of the activity, in device pixels,
//!   divided by the window's display scale: `getScaledTouchSlop` for the
//!   tap and pan slop (Android's one touch slop serves both, as it does
//!   for scrolling and scaling), `getScaledDoubleTapSlop`, and
//!   `getScaledMinimumFlingVelocity` for the swipe velocity. Android has
//!   no swipe distance: None.
//! - iOS: nothing. UIKit publishes no thresholds, and the runtime's
//!   fallback is already modelled on UIKit's points.
//! - The desktops: nothing; their toolkits publish no touch slop.

use super::Window;
use crate::display::TouchMetrics;

impl Window {
  /// The platform's touch tuning in logical points, every field None
  /// where it publishes none (the module doc has the sources). Main
  /// thread only, like every window call.
  pub fn touch_metrics(&self) -> TouchMetrics {
    #[cfg(target_os = "android")]
    {
      android_metrics(self.display_scale())
    }
    #[cfg(not(target_os = "android"))]
    {
      TouchMetrics::default()
    }
  }
}

#[cfg(target_os = "android")]
fn android_metrics(display_scale: f32) -> TouchMetrics {
  let queried = crate::android::with_activity("touch tuning", |env, activity| {
    let config = env
      .call_static_method(
        jni::jni_str!("android/view/ViewConfiguration"),
        jni::jni_str!("get"),
        jni::jni_sig!("(Landroid/content/Context;)Landroid/view/ViewConfiguration;"),
        &[jni::objects::JValue::Object(activity)],
      )?
      .l()?;
    let mut int = |name| env.call_method(&config, name, jni::jni_sig!("()I"), &[])?.i();
    Ok((
      int(jni::jni_str!("getScaledTouchSlop"))?,
      int(jni::jni_str!("getScaledDoubleTapSlop"))?,
      int(jni::jni_str!("getScaledMinimumFlingVelocity"))?,
    ))
  });
  match queried {
    Ok((touch_slop, double_tap_slop, fling_velocity)) if display_scale > 0.0 => {
      let points = |px: i32| Some(px as f32 / display_scale);
      TouchMetrics {
        tap_slop: points(touch_slop),
        pan_slop: points(touch_slop),
        double_tap_slop: points(double_tap_slop),
        swipe_min_distance: None,
        swipe_min_velocity: points(fling_velocity),
      }
    }
    Ok(_) | Err(crate::android::ActivityError::NoActivity) => TouchMetrics::default(),
    Err(crate::android::ActivityError::Failed(e)) => {
      log::warn!("[ore] {e}; using the runtime's touch tuning");
      TouchMetrics::default()
    }
  }
}

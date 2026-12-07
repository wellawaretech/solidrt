//! The device's power: whether it runs on battery, charges or has no
//! battery, and the charge left. `SDL_GetPowerInfo` needs no window and no
//! SDL_Init, but it is not thread safe, so one caller at a time holds the
//! lock. Each call reads the platform again; a change event comes with the
//! event pump.
//!
//! SDL's query registers a receiver on the activity on Android and aborts
//! without one, so Android reads the battery sticky intent through our own
//! JNI (`SolidRTContext.powerInfo` on the application context), which works
//! in a windowless process too.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerState {
  OnBattery,
  Charging,
  Charged,
  NoBattery,
  Unknown,
}

#[derive(Clone, Copy, Debug)]
pub struct PowerInfo {
  pub state: PowerState,
  /// The charge left, 0 to 100; none when the platform does not say.
  pub percent: Option<u8>,
}

// The state codes `SolidRTContext.powerInfo` answers with (its POWER_*
// constants).
const ANDROID_UNKNOWN: i32 = 0;
const ANDROID_ON_BATTERY: i32 = 1;
const ANDROID_CHARGING: i32 = 2;
const ANDROID_CHARGED: i32 = 3;
const ANDROID_NO_BATTERY: i32 = 4;

/// The state an Android `powerInfo` code names; an unknown code is
/// `Unknown`.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(crate) fn android_state(code: i32) -> PowerState {
  match code {
    ANDROID_ON_BATTERY => PowerState::OnBattery,
    ANDROID_CHARGING => PowerState::Charging,
    ANDROID_CHARGED => PowerState::Charged,
    ANDROID_NO_BATTERY => PowerState::NoBattery,
    ANDROID_UNKNOWN => PowerState::Unknown,
    _ => PowerState::Unknown,
  }
}

/// The power state and the charge left, as the platform reports them now.
#[cfg(not(target_os = "android"))]
pub fn info() -> PowerInfo {
  use std::ffi::c_int;
  use std::sync::{Mutex, PoisonError};

  use sdl3::sys::power::{SDL_GetPowerInfo, SDL_PowerState};

  static LOCK: Mutex<()> = Mutex::new(());
  let _one_caller = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
  // The seconds left are read and ignored: state and percentage only.
  let mut seconds: c_int = -1;
  let mut percent: c_int = -1;
  // SAFETY: both out-pointers point to live locals for the whole call;
  // the lock above keeps SDL's non-thread-safe query to one caller.
  let state = unsafe { SDL_GetPowerInfo(&mut seconds, &mut percent) };
  PowerInfo {
    state: match state {
      SDL_PowerState::ON_BATTERY => PowerState::OnBattery,
      SDL_PowerState::CHARGING => PowerState::Charging,
      SDL_PowerState::CHARGED => PowerState::Charged,
      SDL_PowerState::NO_BATTERY => PowerState::NoBattery,
      _ => PowerState::Unknown,
    },
    percent: u8::try_from(percent).ok(),
  }
}

/// The power state and the charge left, as the platform reports them now.
/// A JNI failure answers `Unknown` with no percent (warned once).
#[cfg(target_os = "android")]
pub fn info() -> PowerInfo {
  use std::sync::atomic::{AtomicBool, Ordering};

  // The two slots of `powerInfo`'s array.
  const STATE_SLOT: usize = 0;
  const PERCENT_SLOT: usize = 1;
  const INFO_LEN: usize = 2;
  static FAILURE_WARNED: AtomicBool = AtomicBool::new(false);

  let read = crate::android::with_context("power state", |env, context, helpers| {
    let info = env
      .call_static_method(
        helpers,
        jni::jni_str!("powerInfo"),
        jni::jni_sig!("(Landroid/content/Context;)[I"),
        &[jni::objects::JValue::Object(context)],
      )?
      .l()?;
    let info = env.cast_local::<jni::objects::JIntArray>(info)?;
    let mut out = [0; INFO_LEN];
    info.get_region(env, 0, &mut out)?;
    Ok(out)
  });
  match read {
    Ok(info) => PowerInfo { state: android_state(info[STATE_SLOT]), percent: u8::try_from(info[PERCENT_SLOT]).ok() },
    Err(e) => {
      if !FAILURE_WARNED.swap(true, Ordering::Relaxed) {
        log::warn!("[ore] {e}; reporting the power state unknown");
      }
      PowerInfo { state: PowerState::Unknown, percent: None }
    }
  }
}

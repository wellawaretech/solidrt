//! The Android arm: AlarmManager through the context helpers
//! (`SolidRTContext.wakeSet`/`wakeCancel`, `crate::android::with_context`,
//! so a windowless process arms too). The PendingIntent targets the app's
//! own wake receiver with the action `com.solidrt.app.WAKE`, the id, the
//! `at` and the data as extras, and `request_code(id)` as its request code.
//! A wake set as the alarm clock (`ScheduledWake::alarm_clock`, a
//! notification's alarm kind) is armed with `setAlarmClock` where exact
//! wakes are allowed, the status bar's alarm icon showing its time; Java
//! falls back to the exact or inexact branch on a refusal.

use jni::objects::JValue;

use super::ScheduledWake;

// What `SolidRTContext.wakeSet` returns.
const ARMED_EXACT: i32 = 0;
const ARMED_INEXACT: i32 = 1;
const FAILED: i32 = 2;

/// Arm `wake`: exact when it asks for it and the platform allows it, as
/// the alarm clock when it is one and asks for exact (an alarm clock is
/// always exact, so a wake armed inexact is never one).
pub(super) fn arm(wake: &ScheduledWake) -> Result<bool, String> {
  let armed = crate::android::with_context("wake set", |env, context, helpers| {
    let id = env.new_string(wake.id.as_str())?;
    let data = env.new_string(wake.data.as_str())?;
    env
      .call_static_method(
        helpers,
        jni::jni_str!("wakeSet"),
        jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;JLjava/lang/String;ZZ)I"),
        &[
          JValue::Object(context),
          JValue::Object(&id),
          JValue::Long(wake.at),
          JValue::Object(&data),
          JValue::Bool(wake.exact),
          JValue::Bool(wake.alarm_clock && wake.exact),
        ],
      )?
      .i()
  })?;
  match armed {
    ARMED_EXACT => Ok(true),
    ARMED_INEXACT => Ok(false),
    FAILED => Err("AlarmManager refused the wake".to_string()),
    other => Err(format!("wakeSet answered an unknown result {other}")),
  }
}

/// Cancel `wake`'s PendingIntent.
pub(super) fn disarm(wake: &ScheduledWake) {
  let cancelled = crate::android::with_context("wake cancel", |env, context, helpers| {
    let id = env.new_string(wake.id.as_str())?;
    env
      .call_static_method(
        helpers,
        jni::jni_str!("wakeCancel"),
        jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
        &[JValue::Object(context), JValue::Object(&id)],
      )?
      .v()
  });
  if let Err(e) = cancelled {
    log::warn!("[ore] {e}; wake \"{}\" may still fire", wake.id);
  }
}

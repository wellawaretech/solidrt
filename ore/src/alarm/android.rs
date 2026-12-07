//! The Android arm: AlarmManager through the context helpers
//! (`SolidRTContext.alarmSet`/`alarmCancel`, `crate::android::with_context`,
//! so a windowless process arms too). The PendingIntent targets the app's
//! own alarm receiver with the action `com.solidrt.app.ALARM`, the id, the
//! `at` and the data as extras, and `request_code(id)` as its request code.

use jni::objects::JValue;

use super::Alarm;

// What `SolidRTContext.alarmSet` returns.
const ARMED_EXACT: i32 = 0;
const ARMED_INEXACT: i32 = 1;
const FAILED: i32 = 2;

/// Arm `alarm`: exact when it asks for it and the platform allows it.
pub(super) fn arm(alarm: &Alarm) -> Result<bool, String> {
  let armed = crate::android::with_context("alarm set", |env, context, helpers| {
    let id = env.new_string(alarm.id.as_str())?;
    let data = env.new_string(alarm.data.as_str())?;
    env
      .call_static_method(
        helpers,
        jni::jni_str!("alarmSet"),
        jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;JLjava/lang/String;Z)I"),
        &[
          JValue::Object(context),
          JValue::Object(&id),
          JValue::Long(alarm.at),
          JValue::Object(&data),
          JValue::Bool(alarm.exact),
        ],
      )?
      .i()
  })?;
  match armed {
    ARMED_EXACT => Ok(true),
    ARMED_INEXACT => Ok(false),
    FAILED => Err("AlarmManager refused the alarm".to_string()),
    other => Err(format!("alarmSet answered an unknown result {other}")),
  }
}

/// Cancel `alarm`'s PendingIntent.
pub(super) fn disarm(alarm: &Alarm) {
  let cancelled = crate::android::with_context("alarm cancel", |env, context, helpers| {
    let id = env.new_string(alarm.id.as_str())?;
    env
      .call_static_method(
        helpers,
        jni::jni_str!("alarmCancel"),
        jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
        &[JValue::Object(context), JValue::Object(&id)],
      )?
      .v()
  });
  if let Err(e) = cancelled {
    log::warn!("[ore] {e}; alarm \"{}\" may still fire", alarm.id);
  }
}

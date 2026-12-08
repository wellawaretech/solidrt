//! The Android arm: NotificationManager through the context helpers
//! (`SolidRTContext.notifyPost`/`notifyCancel`, bodies in
//! `SolidRTNotify`, `crate::android::with_context`, so a windowless process
//! posts too: a timed notification is due in the wake receiver's process).
//! The channel follows the kind and the sound as asked (a degraded alarm
//! keeps the alarm channel and its sound); the full-screen presentation
//! and the alarm category follow the kind presented. The taps arrive
//! through the wake receiver and the activity, through the host
//! (`super::tapped`), never through this arm.

use jni::objects::{JObjectArray, JString, JValue};

use super::{Kind, Notification, NotifyError, Sound};

// What SolidRTNotify.post answers (POSTED, NOT_ALLOWED, FAILED there).
const POSTED: i32 = 0;
const NOT_ALLOWED: i32 = 1;
const FAILED: i32 = 2;

// The numbers SolidRTNotify reads the kind and the sound by (its KIND_*
// and SOUND_* constants).
const KIND_NOTIFICATION: i32 = 0;
const KIND_ALARM: i32 = 1;
const SOUND_DEFAULT: i32 = 0;
const SOUND_ALARM: i32 = 1;
const SOUND_NONE: i32 = 2;

fn kind_number(kind: Kind) -> i32 {
  match kind {
    Kind::Notification => KIND_NOTIFICATION,
    Kind::Alarm => KIND_ALARM,
  }
}

fn sound_number(sound: Sound) -> i32 {
  match sound {
    Sound::Default => SOUND_DEFAULT,
    Sound::Alarm => SOUND_ALARM,
    Sound::None => SOUND_NONE,
  }
}

/// A Java `String[]` of `strings`, in order.
fn java_string_array<'local, 's>(
  env: &mut jni::Env<'local>,
  strings: impl ExactSizeIterator<Item = &'s str>,
) -> Result<JObjectArray<'local, JString<'local>>, jni::errors::Error> {
  let empty = env.new_string("")?;
  let array = JObjectArray::<JString>::new(env, strings.len(), &empty)?;
  for (i, s) in strings.enumerate() {
    let element = env.new_string(s)?;
    array.set_element(env, i, &element)?;
  }
  Ok(array)
}

/// Show `notification` as the platform presents `kind` now (see the
/// module doc). `NotAllowed` when the person turned notifications off for
/// the app (Android would drop the post silently).
pub(super) fn post(notification: &Notification, kind: Kind) -> Result<(), NotifyError> {
  let posted = crate::android::with_context("notification post", |env, context, helpers| {
    let id = env.new_string(notification.id.as_str())?;
    let title = env.new_string(notification.title.as_str())?;
    let body = env.new_string(notification.body.as_str())?;
    let actions = &notification.actions;
    let ids = java_string_array(env, actions.iter().map(|action| action.id.as_str()))?;
    let labels = java_string_array(env, actions.iter().map(|action| action.label.as_str()))?;
    let opens = env.new_boolean_array(actions.len())?;
    let flags: Vec<bool> = actions.iter().map(|action| action.opens).collect();
    opens.set_region(env, 0, &flags)?;
    env
      .call_static_method(
        helpers,
        jni::jni_str!("notifyPost"),
        jni::jni_sig!(
          "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;IIZ[Ljava/lang/String;[Ljava/lang/String;[Z)I"
        ),
        &[
          JValue::Object(context),
          JValue::Object(&id),
          JValue::Object(&title),
          JValue::Object(&body),
          JValue::Int(sound_number(notification.sound)),
          JValue::Int(kind_number(notification.kind)),
          JValue::Bool(kind == Kind::Alarm),
          JValue::Object(&ids),
          JValue::Object(&labels),
          JValue::Object(&opens),
        ],
      )?
      .i()
  });
  match posted.map_err(NotifyError::Failed)? {
    POSTED => Ok(()),
    NOT_ALLOWED => Err(NotifyError::NotAllowed),
    FAILED => Err(NotifyError::Failed("NotificationManager refused the notification".to_string())),
    other => Err(NotifyError::Failed(format!("notifyPost answered an unknown result {other}"))),
  }
}

/// Take the notification `id` down, if shown; a failure is logged.
pub(super) fn cancel(id: &str) {
  let cancelled = crate::android::with_context("notification cancel", |env, context, helpers| {
    let jid = env.new_string(id)?;
    env
      .call_static_method(
        helpers,
        jni::jni_str!("notifyCancel"),
        jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
        &[JValue::Object(context), JValue::Object(&jid)],
      )?
      .v()
  });
  if let Err(e) = cancelled {
    log::warn!("[ore] {e}; notification \"{id}\" may still show");
  }
}

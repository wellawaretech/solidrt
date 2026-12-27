//! The on-screen keyboard's settings on Android: the `InputType` number of a
//! text session, and the restart that hands it to a keyboard that already
//! shows. SDL passes a session's settings on only when it shows the keyboard,
//! so a session that moves from one field to the next kept the first one's:
//! a password typed with autocorrect on, and learned.

use crate::text_input::{TextCapitalization, TextInputOptions, TextInputType};

// android.text.InputType, whose numbers are a stable part of the platform.
const CLASS_TEXT: i32 = 0x1;
const CLASS_NUMBER: i32 = 0x2;
const TEXT_CAP_CHARACTERS: i32 = 0x1000;
const TEXT_CAP_WORDS: i32 = 0x2000;
const TEXT_CAP_SENTENCES: i32 = 0x4000;
const TEXT_AUTO_CORRECT: i32 = 0x8000;
const TEXT_AUTO_COMPLETE: i32 = 0x1_0000;
const TEXT_MULTI_LINE: i32 = 0x2_0000;
const TEXT_NO_SUGGESTIONS: i32 = 0x8_0000;
const TEXT_EMAIL_ADDRESS: i32 = 0x20;
const TEXT_PERSON_NAME: i32 = 0x60;
const TEXT_PASSWORD: i32 = 0x80;
const TEXT_VISIBLE_PASSWORD: i32 = 0x90;
const NUMBER_PASSWORD: i32 = 0x10;

/// The `InputType` of a session, with SDL's mapping and its defaults for the
/// knobs left unset: sentences for plain text, words for a name, correction
/// on, multiple lines. Two things differ from SDL. The text flags go on the
/// text class only: the number class does not define them. And with correction
/// off the keyboard is asked to suggest nothing, which the missing correction
/// flags do not say. Some keyboards still suggest for a plain text type; for a
/// password's variation they do not.
pub(crate) fn input_type(options: &TextInputOptions) -> i32 {
  let kind = options.input_type.unwrap_or(TextInputType::Text);
  let class = match kind {
    TextInputType::Text | TextInputType::Username => CLASS_TEXT,
    TextInputType::Name => CLASS_TEXT | TEXT_PERSON_NAME,
    TextInputType::Email => CLASS_TEXT | TEXT_EMAIL_ADDRESS,
    TextInputType::PasswordHidden => CLASS_TEXT | TEXT_PASSWORD,
    TextInputType::PasswordVisible => CLASS_TEXT | TEXT_VISIBLE_PASSWORD,
    TextInputType::Number | TextInputType::NumberPasswordVisible => return CLASS_NUMBER,
    TextInputType::NumberPasswordHidden => return CLASS_NUMBER | NUMBER_PASSWORD,
  };
  let capitalize = options.capitalize.unwrap_or(match kind {
    TextInputType::Text => TextCapitalization::Sentences,
    TextInputType::Name => TextCapitalization::Words,
    _ => TextCapitalization::None,
  });
  let capitals = match capitalize {
    TextCapitalization::None => 0,
    TextCapitalization::Sentences => TEXT_CAP_SENTENCES,
    TextCapitalization::Words => TEXT_CAP_WORDS,
    TextCapitalization::Letters => TEXT_CAP_CHARACTERS,
  };
  let correct =
    if options.autocorrect.unwrap_or(true) { TEXT_AUTO_CORRECT | TEXT_AUTO_COMPLETE } else { TEXT_NO_SUGGESTIONS };
  let lines = if options.multiline.unwrap_or(true) { TEXT_MULTI_LINE } else { 0 };
  class | capitals | correct | lines
}

/// Show the keyboard with `input_type`, in place of the settings it has.
#[cfg(target_os = "android")]
pub(super) fn restart(input_type: i32) {
  match crate::android::with_activity("text input restart", |env, activity| {
    let class = env.get_object_class(activity)?;
    env.call_static_method(
      &class,
      jni::jni_str!("restartTextInput"),
      jni::jni_sig!("(I)V"),
      &[jni::objects::JValue::Int(input_type)],
    )?;
    Ok(())
  }) {
    // No activity: no window, so no keyboard either.
    Ok(()) | Err(crate::android::ActivityError::NoActivity) => {}
    Err(crate::android::ActivityError::Failed(e)) => {
      log::warn!("[ore] {e}; the keyboard keeps the settings of the field before")
    }
  }
}

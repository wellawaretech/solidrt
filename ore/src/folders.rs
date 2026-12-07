//! The per-user locations: the app's preference directory and the user's
//! home. SDL's filesystem functions are safe on any thread and need no
//! SDL_Init, so headless callers (forge, flux without a window) use them
//! too. On Android the pref path comes from the application context, so a
//! windowless process has it too.

use std::path::PathBuf;

/// The OS-designated per-user directory for `org`'s `app`, where an app
/// writes its own data; SDL creates it when it is missing. The error is
/// SDL's text when the platform has no writable location.
#[cfg(not(target_os = "android"))]
pub fn pref_dir(org: &str, app: &str) -> Result<PathBuf, String> {
  sdl3::filesystem::get_pref_path(org, app).map_err(|e| e.to_string())
}

/// The app's internal files dir with a trailing separator, as SDL builds
/// its pref path on Android (`SDL_SYS_GetPrefPath`: the internal storage
/// path plus "/"; `org` and `app` ignored as SDL ignores them), read
/// through the application context (`SolidRTContext.filesDir`): SDL's own
/// read goes through the activity and fails without one. Err when no
/// Android context is published or the dir cannot be read.
#[cfg(target_os = "android")]
pub fn pref_dir(_org: &str, _app: &str) -> Result<PathBuf, String> {
  let dir = crate::android::with_context("files dir", |env, context, helpers| {
    let dir = env
      .call_static_method(
        helpers,
        jni::jni_str!("filesDir"),
        jni::jni_sig!("(Landroid/content/Context;)Ljava/lang/String;"),
        &[jni::objects::JValue::Object(context)],
      )?
      .l()?;
    if dir.is_null() {
      return Ok(None);
    }
    let dir = env.cast_local::<jni::objects::JString>(dir)?;
    let owned = dir.mutf8_chars(env)?.to_str().into_owned();
    Ok(Some(owned))
  })?;
  let dir = dir.ok_or_else(|| "the app's files dir cannot be read".to_string())?;
  Ok(PathBuf::from(format!("{dir}/")))
}

/// The current user's home directory, or `None` when the environment does not
/// name one (HOME on unix, USERPROFILE on Windows).
pub fn home_dir() -> Option<String> {
  let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
  std::env::var(var).ok().filter(|v| !v.is_empty())
}

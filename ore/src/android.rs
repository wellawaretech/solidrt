//! The JNI way into Android, and the facts only Android has. Published once
//! per process in ndk-context: the JavaVM and the *application* context
//! (never the activity: a windowless process has none, and ndk-context
//! takes one publish). Two ways in: `init_context` on the activity path
//! (from SDL, after SDLActivity ran `SDL.setupJNI()`), `publish_raw` on the
//! windowless path (from the receiver's JNI call, after
//! `SolidRTWindowless` ran `SDL.setupJNI()` itself). JNI-using
//! dependencies (a network monitor on its own threads) read the context
//! there too.
//!
//! A facility reaches Java through one of two calls, from whatever thread
//! it is called on (the thread is attached to the VM for its lifetime):
//! `with_context` for what needs any `Context` (content providers, haptics,
//! the permission bits, the pref path, the battery), with the static
//! helpers of `com.solidrt.app.SolidRTContext`; `with_activity` for what
//! needs the activity (dialogs, the share sheet, the video plane, a
//! permission prompt), which answers `ActivityError::NoActivity` in a
//! windowless process, and each facility maps that to its own
//! `Unavailable`.

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::OnceLock;

use jni::objects::{JClass, JObject, JObjectArray, JString, JValue};

/// The class of the context helpers, loaded through the app's class loader
/// (a native thread's `FindClass` uses the system class loader and cannot
/// see app classes).
const HELPERS_CLASS: &str = "com.solidrt.app.SolidRTContext";

/// What a publish left beside ndk-context: the helper class
/// `SolidRTContext` as a raw global reference, kept for the process (never
/// deleted), so any thread can call its static methods.
struct Published {
  helpers: usize,
}

/// The one publish of the process, by whichever path came first: `None`
/// when that publish failed (logged), and nothing is published then.
static PUBLISHED: OnceLock<Option<Published>> = OnceLock::new();

/// Activity path: publish the JavaVM and the activity's application
/// context in ndk-context, once, and load `SolidRTContext` through the
/// activity's class loader. Later calls answer what the first one did; a
/// process the windowless path published answers true without asking SDL.
/// Both come from SDL, which holds them from the moment the activity loaded
/// the native side, before `SDL_Init`. False (logged) when SDL has no JNI
/// env or no activity: nothing is published then, and every facility here
/// reports no Android context. Called by `Platform::init`, and by the first
/// facility call.
pub fn init_context() -> bool {
  PUBLISHED
    .get_or_init(|| match publish_from_sdl() {
      Ok(published) => Some(published),
      Err(e) => {
        log::error!("[ore] Android context not published: {e}");
        None
      }
    })
    .is_some()
}

/// Windowless path: publish the receiver's application context and
/// `SolidRTContext.class`, as the raw JNI pointers an embedder's `Java_*`
/// export received (the env, a `Context`, a `Class`). Promotes both to
/// global references kept for the process. Once: a second call answers
/// what the first publish (of either path) did.
pub fn publish_raw(env: *mut c_void, context: *mut c_void, helpers: *mut c_void) -> bool {
  PUBLISHED
    .get_or_init(|| match publish_from_raw(env, context, helpers) {
      Ok(published) => Some(published),
      Err(e) => {
        log::error!("[ore] Android context not published: {e}");
        None
      }
    })
    .is_some()
}

fn publish_from_sdl() -> Result<Published, String> {
  use sdl3::sys::system::{SDL_GetAndroidActivity, SDL_GetAndroidJNIEnv};
  // SAFETY: both calls take no arguments; SDL attaches the calling thread
  // to the VM and returns null when it has no env or no activity.
  let env_ptr = unsafe { SDL_GetAndroidJNIEnv() } as *mut jni::sys::JNIEnv;
  if env_ptr.is_null() {
    return Err("SDL has no JNI env".to_string());
  }
  // SAFETY: as above; the result is a local reference owned by this call.
  let activity_ptr = unsafe { SDL_GetAndroidActivity() } as jni::sys::jobject;
  if activity_ptr.is_null() {
    return Err("SDL has no activity".to_string());
  }
  with_raw_env(env_ptr, |env| {
    // SAFETY: `activity_ptr` is the non-null local reference SDL handed
    // out for this thread, wrapped once and deleted below.
    let activity = unsafe { JObject::from_raw(env, activity_ptr) };
    // SDL's thread never returns to Java, so its local references are only
    // freed by hand: the ones made here go with their own frame.
    let published = env.with_local_frame(PUBLISH_LOCAL_REFS, |env| {
      let application = env
        .call_method(
          &activity,
          jni::jni_str!("getApplicationContext"),
          jni::jni_sig!("()Landroid/content/Context;"),
          &[],
        )?
        .l()?;
      let loader = env
        .call_method(&activity, jni::jni_str!("getClassLoader"), jni::jni_sig!("()Ljava/lang/ClassLoader;"), &[])?
        .l()?;
      let name = env.new_string(HELPERS_CLASS)?;
      let helpers = env
        .call_method(
          &loader,
          jni::jni_str!("loadClass"),
          jni::jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),
          &[JValue::Object(&name)],
        )?
        .l()?;
      publish(env, &application, &helpers)
    });
    env.delete_local_ref(activity);
    published
  })
}

/// The local references the activity path's publish makes in its frame (the
/// application context, the class loader, the class name, the class).
const PUBLISH_LOCAL_REFS: usize = 4;

fn publish_from_raw(env: *mut c_void, context: *mut c_void, helpers: *mut c_void) -> Result<Published, String> {
  if env.is_null() || context.is_null() || helpers.is_null() {
    return Err("the windowless entry passed a null env, context or class".to_string());
  }
  with_raw_env(env as *mut jni::sys::JNIEnv, |env| {
    // SAFETY: both are the non-null local references the embedder's native
    // method received, valid for that call on this env; neither is deleted
    // here (the native method's frame owns them).
    let context = unsafe { JObject::from_raw(env, context as jni::sys::jobject) };
    // SAFETY: as above.
    let helpers = unsafe { JObject::from_raw(env, helpers as jni::sys::jobject) };
    publish(env, &context, &helpers)
  })
}

// Promote the context and the helper class to global references kept for
// the life of the process (`into_raw`, never deleted: other threads read
// them at any time) and publish the context with the VM in ndk-context.
fn publish(
  env: &mut jni::Env<'_>,
  context: &JObject<'_>,
  helpers: &JObject<'_>,
) -> Result<Published, jni::errors::Error> {
  let vm = env.get_java_vm()?;
  let context = env.new_global_ref(context)?.into_raw();
  let helpers = env.new_global_ref(helpers)?.into_raw();
  // SAFETY: the VM and the global reference live as long as the process,
  // and the `OnceLock` in `PUBLISHED` makes this the only publish
  // (ndk-context asserts on a second one).
  unsafe {
    ndk_context::initialize_android_context(vm.get_raw() as *mut c_void, context as *mut c_void);
  }
  Ok(Published { helpers: helpers as usize })
}

// Run `f` on a raw env a native method (or SDL) handed this thread.
pub(crate) fn with_raw_env<T>(
  env: *mut jni::sys::JNIEnv,
  f: impl FnOnce(&mut jni::Env<'_>) -> Result<T, jni::errors::Error>,
) -> Result<T, String> {
  // SAFETY: `env` is the non-null JNI env of this thread, checked by every
  // caller.
  let mut unowned = unsafe { jni::EnvUnowned::from_raw(env) };
  match unowned.with_env(f).into_outcome() {
    jni::Outcome::Ok(value) => Ok(value),
    jni::Outcome::Err(e) => Err(e.to_string()),
    jni::Outcome::Panic(payload) => std::panic::resume_unwind(payload),
  }
}

/// Why a call that needs the activity did not run.
#[derive(Debug)]
pub(crate) enum ActivityError {
  /// No activity to reach: a windowless process, or one whose activity
  /// has not started. A facility answers its own `Unavailable`.
  NoActivity,
  /// A JNI failure, a Java exception, or no Android context at all.
  Failed(String),
}

impl std::fmt::Display for ActivityError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      ActivityError::NoActivity => f.write_str("no Android activity"),
      ActivityError::Failed(message) => f.write_str(message),
    }
  }
}

/// Run `f` with a JNI env on this thread, the application context and the
/// helper class `SolidRTContext`. Any thread; one not attached to the VM
/// yet is attached for its lifetime under its own name (`attach_named`),
/// which is what names a thread that did not keep its name at its start
/// (`threads::keep_name`) when this call is its first attach. That holds
/// once a context is published: a first call in a process with nothing
/// published yet publishes on the activity path (`init_context`), where
/// SDL's `SDL_GetAndroidJNIEnv` attaches the calling thread first, without
/// a name. A JNI failure or a Java exception comes back as the error,
/// prefixed with `what`; so does a process with nothing published. Local
/// references `f` makes are freed when it returns (the call runs in a JNI
/// frame of its own), so it hands back plain values or global references
/// only.
pub(crate) fn with_context<T>(
  what: &str,
  f: impl FnOnce(&mut jni::Env<'_>, &JObject<'_>, &JClass<'_>) -> Result<T, jni::errors::Error>,
) -> Result<T, String> {
  if !init_context() {
    return Err(format!("no Android context for the {what}"));
  }
  let Some(Some(published)) = PUBLISHED.get() else {
    return Err(format!("no Android context for the {what}"));
  };
  let context = ndk_context::android_context();
  attach_named(&published_vm(context), Some(jni::DEFAULT_LOCAL_FRAME_CAPACITY), |env| {
    // SAFETY: the context is a global reference kept for the process; this
    // wrapper does not own it and never deletes it.
    let application = unsafe { JObject::from_raw(env, context.context().cast()) };
    // SAFETY: the helper class is a global reference kept for the process,
    // never deleted.
    let helpers = unsafe { JClass::from_raw(env, published.helpers as jni::sys::jclass) };
    f(env, &application, &helpers)
  })
  .map_err(|e: jni::errors::Error| format!("{what} JNI call failed: {e}"))
}

/// The Android half of `threads::keep_name`: attach the calling thread to
/// the published JavaVM for its life under its own name (`os_thread_name`).
/// With no JavaVM published (none yet, or the publish failed) it does
/// nothing, and does not publish: on the activity path a publish asks SDL
/// for this thread's env, and SDL attaches the thread without a name to
/// answer. A thread attached already keeps the name its first attach gave
/// it. A thread with no name at all is left as it is, not attached: an
/// attach without a name is what ART renames a thread for. Each such
/// thread is named by its first attach, whoever makes it; when that is
/// ore's (a facility call on it), the attach passes the name the thread
/// has by then. A refused attach is logged at debug; the thread runs on
/// either way.
pub(crate) fn keep_thread_name() {
  let Some(Some(_)) = PUBLISHED.get() else {
    log::debug!("[ore] no JavaVM published: this thread takes the name of its first attach");
    return;
  };
  let vm = published_vm(ndk_context::android_context());
  if let Ok(true) = vm.is_thread_attached() {
    return;
  }
  let Some(name) = os_thread_name() else {
    log::debug!("[ore] the thread has no name to keep: it takes the name of its first attach");
    return;
  };
  let attached = attach_as(&vm, Some(&name), None, |_| Ok::<(), jni::errors::Error>(()));
  if let Err(e) = attached {
    log::debug!("[ore] the thread could not attach to the JavaVM under its name: {e}");
  }
}

/// The JavaVM ndk-context holds, from its published context.
fn published_vm(context: ndk_context::AndroidContext) -> jni::JavaVM {
  // SAFETY: ndk-context holds the process's JavaVM, valid for the life of
  // the process once published.
  unsafe { jni::JavaVM::from_raw(context.vm().cast()) }
}

/// Attach the calling thread to `vm` and run `f` with its env, in a JNI
/// frame of `frame` local references when one is given. A thread not
/// attached yet is attached for the rest of its life (jni's permanent
/// attach, which detaches it when the thread ends) under its own name
/// (`os_thread_name`); a thread already attached keeps the name its first
/// attach gave it. Every attach ore asks the VM for goes through
/// `attach_as`, by way of this or of `keep_thread_name`; the activity
/// path's publish takes the env SDL hands out instead.
fn attach_named<T>(
  vm: &jni::JavaVM,
  frame: Option<usize>,
  f: impl FnOnce(&mut jni::Env<'_>) -> Result<T, jni::errors::Error>,
) -> Result<T, jni::errors::Error> {
  // jni builds the attach config before it knows whether the thread is
  // attached, so the name (a prctl and an allocation) is read only after a
  // GetEnv (`is_thread_attached`, no system call) says the thread is not
  // attached yet. A thread already attached takes the config without a
  // name, which nothing reads.
  let name = match vm.is_thread_attached() {
    Ok(true) => None,
    Ok(false) | Err(_) => os_thread_name(),
  };
  attach_as(vm, name.as_ref(), frame, f)
}

/// Attach the calling thread to `vm` as `attach_named` does, under `name`
/// when it is not attached yet (`None`: an attach without a name, which ART
/// renames the thread for), and run `f` with its env.
fn attach_as<T>(
  vm: &jni::JavaVM,
  name: Option<&jni::strings::JNIString>,
  frame: Option<usize>,
  f: impl FnOnce(&mut jni::Env<'_>) -> Result<T, jni::errors::Error>,
) -> Result<T, jni::errors::Error> {
  let config = || match name {
    Some(name) => jni::AttachConfig::new().thread_name(name.borrowed()),
    None => jni::AttachConfig::new(),
  };
  vm.attach_current_thread_with_config(config, frame, f)
}

/// The bytes of the kernel's thread name buffer, its NUL included
/// (`TASK_COMM_LEN`).
const THREAD_NAME_BYTES: usize = 16;

/// The calling thread's name as the kernel holds it (`PR_GET_NAME`): what
/// an attach to the VM passes as its name. ART names an attached thread
/// after its attach arguments and renames the native thread to match, so
/// an attach without a name turns `sol-ui` into `Thread-N` in `top -H`,
/// simpleperf and `/proc/<pid>/task/*/comm`. The name passed is
/// `threads::kernel_name_prefix` of those bytes: it ends at the first
/// invalid byte (a Rust thread name the kernel's 15-byte limit cut inside a
/// multi-byte character, as an `isolate:<id>` with the app's id can be) and
/// before the first character above U+FFFF, so the attach's modified UTF-8
/// does not grow it. None when that prefix is empty (an empty name, or one
/// that starts with an invalid byte or such a character) or `PR_GET_NAME`
/// is refused.
fn os_thread_name() -> Option<jni::strings::JNIString> {
  let mut buffer = [0 as libc::c_char; THREAD_NAME_BYTES];
  // SAFETY: PR_GET_NAME writes at most THREAD_NAME_BYTES bytes, the name
  // and its NUL, into the buffer it is given.
  let status = unsafe { libc::prctl(libc::PR_GET_NAME, buffer.as_mut_ptr()) };
  if status != 0 {
    return None;
  }
  // The kernel ends the name with a NUL inside the buffer; the last byte
  // stays the NUL it was zeroed to either way.
  buffer[THREAD_NAME_BYTES - 1] = 0;
  // SAFETY: the buffer is NUL-terminated within its length (above).
  let bytes = unsafe { std::ffi::CStr::from_ptr(buffer.as_ptr()) }.to_bytes();
  crate::threads::kernel_name_prefix(bytes).map(jni::strings::JNIString::from)
}

/// Run `f` with the current activity, read from SDL
/// (`SDL_GetAndroidActivity`, a local reference deleted after `f`), which
/// is null in a windowless process: `NoActivity`, which a facility answers
/// with its own `Unavailable`. Needs a published context, so SDL's JNI is
/// set up by then (before `SDL.setupJNI()` the SDL call aborts the
/// process). SDL clears its activity only at the next `onCreate`, so
/// between a finished activity and the next one this hands out the
/// finished activity (a known limit, not fixed here).
pub(crate) fn with_activity<T>(
  what: &str,
  f: impl FnOnce(&mut jni::Env<'_>, &JObject<'_>) -> Result<T, jni::errors::Error>,
) -> Result<T, ActivityError> {
  with_activity_and_helpers(what, |env, activity, _| f(env, activity))
}

/// `with_activity`, with the helper class `SolidRTContext` too, for a
/// static helper that takes the activity.
pub(crate) fn with_activity_and_helpers<T>(
  what: &str,
  f: impl FnOnce(&mut jni::Env<'_>, &JObject<'_>, &JClass<'_>) -> Result<T, jni::errors::Error>,
) -> Result<T, ActivityError> {
  let outcome = with_context(what, |env, _, helpers| {
    // SAFETY: no arguments; SDL's JNI is set up (a context is published),
    // and the result is a local reference in this call's frame or null.
    let raw = unsafe { sdl3::sys::system::SDL_GetAndroidActivity() } as jni::sys::jobject;
    if raw.is_null() {
      return Ok(None);
    }
    // SAFETY: the non-null local reference SDL made on this thread, in the
    // frame the attach pushed; wrapped once and deleted below.
    let activity = unsafe { JObject::from_raw(env, raw) };
    let result = f(env, &activity, helpers);
    env.delete_local_ref(activity);
    result.map(Some)
  });
  match outcome {
    Ok(Some(value)) => Ok(value),
    Ok(None) => Err(ActivityError::NoActivity),
    Err(e) => Err(ActivityError::Failed(e)),
  }
}

/// A Java `String[]` of `strings`, in order.
pub(crate) fn java_string_array<'local, 's>(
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

/// The strings of a Java `String[]`, in order.
pub(crate) fn java_strings(
  env: &mut jni::Env<'_>,
  array: &JObjectArray<'_, JString<'_>>,
) -> Result<Vec<String>, jni::errors::Error> {
  let len = array.len(env)?;
  let mut out = Vec::with_capacity(len);
  for i in 0..len {
    let element = array.get_element(env, i)?;
    out.push(element.mutf8_chars(env)?.to_str().into_owned());
  }
  Ok(out)
}

/// A Java string an embedder's `Java_*` export received, as the raw env
/// and `jstring`; empty for a null string or a JNI failure (logged).
pub fn java_string_raw(env: *mut c_void, s: *mut c_void) -> String {
  if env.is_null() || s.is_null() {
    return String::new();
  }
  let read = with_raw_env(env as *mut jni::sys::JNIEnv, |env| {
    // SAFETY: the non-null `jstring` the native method received, valid for
    // that call on this env.
    let string = unsafe { JString::from_raw(env, s as jni::sys::jstring) };
    let owned = string.mutf8_chars(env)?.to_str().into_owned();
    Ok(owned)
  });
  read.unwrap_or_else(|e| {
    log::warn!("[ore] a Java string could not be read: {e}");
    String::new()
  })
}

/// Two parallel `String[]` an embedder's `Java_*` export received (keys
/// and values), as pairs in order; empty for a null array or a JNI failure
/// (logged). A longer array's tail is dropped.
pub fn java_string_pairs_raw(env: *mut c_void, keys: *mut c_void, values: *mut c_void) -> Vec<(String, String)> {
  if env.is_null() || keys.is_null() || values.is_null() {
    return Vec::new();
  }
  let read = with_raw_env(env as *mut jni::sys::JNIEnv, |env| {
    // SAFETY: the non-null `String[]` local references the native method
    // received, valid for that call on this env.
    let keys = unsafe { JObjectArray::<JString>::from_raw(env, keys as jni::sys::jobjectArray) };
    // SAFETY: as above.
    let values = unsafe { JObjectArray::<JString>::from_raw(env, values as jni::sys::jobjectArray) };
    Ok(java_strings(env, &keys)?.into_iter().zip(java_strings(env, &values)?).collect())
  });
  read.unwrap_or_else(|e| {
    log::warn!("[ore] a Java string array could not be read: {e}");
    Vec::new()
  })
}

/// Android's own answer to "does this device have a touchscreen"
/// (PackageManager.hasSystemFeature). SDL's touch-device enumeration
/// over-reports on TV boxes whose virtual input drivers claim pointer
/// sources (measured: a Philips TPM171E lists a touch device while the
/// platform declares no android.hardware.touchscreen feature), so a touch
/// fact gates on the platform feature too. Cached: hardware features
/// cannot change at runtime. Errors default to true so a JNI hiccup can
/// only ever fail toward the touch-device default, never strip a real
/// touchscreen of its policy.
pub fn has_touchscreen_feature() -> bool {
  static FEATURE: OnceLock<bool> = OnceLock::new();
  *FEATURE.get_or_init(|| {
    let queried = with_context("touchscreen feature query", |env, context, _| {
      let pm = env
        .call_method(
          context,
          jni::jni_str!("getPackageManager"),
          jni::jni_sig!("()Landroid/content/pm/PackageManager;"),
          &[],
        )?
        .l()?;
      let feature = env.new_string("android.hardware.touchscreen")?;
      env
        .call_method(
          &pm,
          jni::jni_str!("hasSystemFeature"),
          jni::jni_sig!("(Ljava/lang/String;)Z"),
          &[JValue::Object(&feature)],
        )?
        .z()
    });
    queried.unwrap_or_else(|e| {
      log::warn!("[ore] {e}; assuming touch");
      true
    })
  })
}

/// Locate a stored (uncompressed) asset inside this app's own APK: the APK's
/// absolute path (`ApplicationInfo.sourceDir`) plus the asset's byte offset
/// and length within it. A host uses this to read a payload packed into the
/// APK in place (ranged reads against the APK, no extraction). The file
/// descriptor Android opens to report the offset is closed again here;
/// readers reopen the APK by path. None (with a warning) when the asset is
/// absent or compressed - the caller treats that as "no payload".
pub fn packed_asset_location(name: &str) -> Option<(PathBuf, u64, u64)> {
  let asset_name = std::ffi::CString::new(name).ok()?;
  let located = with_context("packed asset lookup", |env, context, _| {
    let info = env
      .call_method(
        context,
        jni::jni_str!("getApplicationInfo"),
        jni::jni_sig!("()Landroid/content/pm/ApplicationInfo;"),
        &[],
      )?
      .l()?;
    let source_dir = env.get_field(&info, jni::jni_str!("sourceDir"), jni::jni_sig!("Ljava/lang/String;"))?.l()?;
    let apk = env.cast_local::<JString>(source_dir)?.try_to_string(env)?;
    let assets = env
      .call_method(context, jni::jni_str!("getAssets"), jni::jni_sig!("()Landroid/content/res/AssetManager;"), &[])?
      .l()?;
    // The casts bridge the jni crate (jni-sys 0.4) and ndk-sys (jni-sys
    // 0.3), which name the same ABI types in different crates.
    // SAFETY: the env is this thread's and `assets` a live local reference
    // to the Java AssetManager. The AAssetManager it returns is owned by
    // that Java object, which the application context keeps for the life
    // of the process; no ownership transfers here.
    let manager = unsafe { ndk_sys::AAssetManager_fromJava(env.get_raw() as *mut _, assets.as_raw() as *mut _) };
    let Some(manager) = std::ptr::NonNull::new(manager) else { return Ok(None) };
    // SAFETY: non-null, and valid for the life of the process (see above).
    let manager = unsafe { ndk::asset::AssetManager::from_ptr(manager) };
    let Some(asset) = manager.open(&asset_name) else { return Ok(None) };
    // Fails for a compressed asset, which has no contiguous bytes to point
    // at - a packer stores the payload uncompressed for this reason.
    let fd = match asset.open_file_descriptor() {
      Ok(fd) => fd,
      Err(e) => {
        log::warn!("[ore] Asset {name} has no readable file range (stored uncompressed?): {e}");
        return Ok(None);
      }
    };
    Ok(Some((PathBuf::from(apk), fd.offset as u64, fd.size as u64)))
  });
  located.unwrap_or_else(|e| {
    log::warn!("[ore] {e}");
    None
  })
}

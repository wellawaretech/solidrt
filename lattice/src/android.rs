//! The Android host: what the platform's two ways into the process run.
//! The activity path is `main`, what a cdylib's `SDL_main` runs; the
//! windowless path is `windowless`, what `SolidRTWindowless.nativeRun`
//! runs, with the receiver's `nativeDeliver` and the activity's yield
//! (`nativeStop`, `nativeStopEnded`) beside it. `android_entry!`
//! (entry.rs) expands to the two exports that need the program; the three
//! that do not are here. Compiled for Android only: the one platform gate
//! is on this module's declaration.

/// The Android entry, what a cdylib's `SDL_main` runs (see `android_entry!`):
/// the go dev client boots the player (no app source) and auto-dials a dev
/// server when the launch intent carries one.
#[cfg(feature = "go")]
pub fn main(argc: i32, argv: *mut *mut i8, program: crate::Program) -> i32 {
  let args = android_args(argc, argv);
  let dev_server = dev_server_arg(&args);
  let launch = launch_arg(&args);
  let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("build tokio runtime");
  // Android resolves its own sandboxed root; no flags, no packed identity.
  // No app argument channel either: the activity is launched by intent, not
  // from a command line.
  let storage = crate::storage::StorageSpec { data_root: None, client: None, app_id: None };
  crate::start(
    &rt,
    None,
    None,
    launch,
    None,
    // The app is the whole screen: no size applies on Android.
    crate::entry::DEFAULT_WINDOW_SIZE,
    false,
    dev_server,
    crate::manifest::AppFonts::default(),
    Vec::new(),
    storage,
    Vec::new(),
    program,
  );
  0
}

// Where `sol pack --apk` stores the payload in the APK, relative to assets/.
#[cfg(not(feature = "go"))]
const PACKED_PAYLOAD_ASSET: &str = "app.solapp";

/// The Android entry, what a cdylib's `SDL_main` runs (see `android_entry!`):
/// the production runtime boots the .solapp packed into the APK (`sol pack
/// --apk`), read in place at its offset inside the APK - no dev server, no
/// player, no extraction. A runner APK without a payload is a packaging
/// error, so there is no fallback screen; the failure line lands in logcat
/// via SDL's stderr redirect when it does at all - primarily this exit code
/// is for the packager's bring-up.
#[cfg(not(feature = "go"))]
pub fn main(argc: i32, argv: *mut *mut i8, program: crate::Program) -> i32 {
  let launch = launch_arg(&android_args(argc, argv));
  let Some((apk, offset, len)) = ore::android::packed_asset_location(PACKED_PAYLOAD_ASSET) else {
    eprintln!("[sol] no {PACKED_PAYLOAD_ASSET} asset in this APK; nothing to run");
    return 1;
  };
  let Some(payload) =
    forge::trailer::read_at(apk, offset, len, crate::payload::EMBED_MAGIC).and_then(crate::payload::load)
  else {
    eprintln!("[sol] {PACKED_PAYLOAD_ASSET} is not a SolidRT app pack; nothing to run");
    return 1;
  };
  forge::fs::set_assets_base(Some(payload.base));
  let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("build tokio runtime");
  // Storage anchors into the app's data sandbox under the Android-resolved
  // root, keyed by the packed identity like every packed distribution. No
  // argument channel: the activity is launched by intent.
  let storage = crate::storage::StorageSpec { data_root: None, client: None, app_id: Some(payload.app_id) };
  crate::start(
    &rt,
    Some(payload.app),
    payload.background,
    launch,
    payload.display_name,
    // The app is the whole screen: the manifest's windowSize does nothing
    // on Android.
    crate::entry::DEFAULT_WINDOW_SIZE,
    false,
    None,
    payload.fonts,
    payload.excluded_capabilities,
    storage,
    Vec::new(),
    program,
  );
  0
}

/// The Android windowless entry, what `SolidRTWindowless.nativeRun` runs
/// (see `android_entry!`) on its own thread, after `SDL.setupJNI()`: the
/// receiver's application context and `SolidRTContext.class` published
/// for ore, the schedule of wakes opened and told what the trigger means
/// (`wake::wake_from_trigger`: a fire recorded, a repeat re-armed, the
/// scheduled wakes re-armed at a boot), then the packed payload's background entry
/// run for the wake (`reason`, the intent's action; `keys` and `values`,
/// its extras) within `deadline_ms`. The schedule work comes before the
/// "no background entry" exit, so an app without one still re-arms. The
/// exit code of the run (`WindowlessOutcome`); 2 when the APK has no
/// payload, the app no background entry, or the trigger nothing to run.
#[cfg(not(feature = "go"))]
#[allow(clippy::too_many_arguments)]
pub fn windowless(
  env: *mut core::ffi::c_void,
  context: *mut core::ffi::c_void,
  helpers: *mut core::ffi::c_void,
  reason: *mut core::ffi::c_void,
  keys: *mut core::ffi::c_void,
  values: *mut core::ffi::c_void,
  deadline_ms: i64,
  program: crate::Program,
) -> i32 {
  use crate::windowless_host::WindowlessOutcome;
  crate::prelude();
  if !ore::android::publish_raw(env, context, helpers) {
    return WindowlessOutcome::Failed.exit_code();
  }
  let reason = ore::android::java_string_raw(env, reason);
  let data = ore::android::java_string_pairs_raw(env, keys, values);
  let Some((apk, offset, len)) = ore::android::packed_asset_location(PACKED_PAYLOAD_ASSET) else {
    log::error!("[sol] no {PACKED_PAYLOAD_ASSET} asset in this APK; nothing to run for wake \"{reason}\"");
    return NO_BACKGROUND_EXIT;
  };
  let Some(payload) =
    forge::trailer::read_at(apk, offset, len, crate::payload::EMBED_MAGIC).and_then(crate::payload::load)
  else {
    log::error!("[sol] {PACKED_PAYLOAD_ASSET} is not a SolidRT app pack; nothing to run for wake \"{reason}\"");
    return NO_BACKGROUND_EXIT;
  };
  open_schedule();
  let Some(wake) = wake_for_run(reason.clone(), data) else {
    // The receiver's deliver answered this trigger already; reached only
    // when a run took the fires in between.
    log::info!("[sol] wake \"{reason}\" has nothing to run");
    return NO_BACKGROUND_EXIT;
  };
  let Some(entry) = payload.background else {
    log::info!("[sol] No background entry in this app; nothing to run for {wake}");
    // The fires wait for the window's next start.
    ore::wake::requeue(wake.fires);
    return NO_BACKGROUND_EXIT;
  };
  forge::fs::set_assets_base(Some(payload.base));
  let storage = crate::storage::StorageSpec { data_root: None, client: None, app_id: Some(payload.app_id) };
  let run = crate::windowless_host::WindowlessRun {
    entry,
    wake,
    deadline: std::time::Duration::from_millis(u64::try_from(deadline_ms).unwrap_or(0)),
    excluded_capabilities: payload.excluded_capabilities,
    args: Vec::new(),
    // A broadcast during this run is refused and redelivered once it ends
    // (SolidRTWindowless): its fires ride the next run, not this engine.
    own_platform: false,
  };
  crate::windowless_host::run(run, storage, program).exit_code()
}

/// The dev client's windowless entry: the player has no windowless host
/// (no installed app is selected for a wake), so the wake is logged and
/// nothing runs.
#[cfg(feature = "go")]
#[allow(clippy::too_many_arguments)]
pub fn windowless(
  env: *mut core::ffi::c_void,
  context: *mut core::ffi::c_void,
  helpers: *mut core::ffi::c_void,
  reason: *mut core::ffi::c_void,
  _keys: *mut core::ffi::c_void,
  _values: *mut core::ffi::c_void,
  _deadline_ms: i64,
  _program: crate::Program,
) -> i32 {
  crate::prelude();
  ore::android::publish_raw(env, context, helpers);
  log::info!(
    "[sol] the player has no windowless host; nothing to run for wake \"{}\"",
    ore::android::java_string_raw(env, reason)
  );
  NO_BACKGROUND_EXIT
}

// The C argv SDL hands SDL_main, populated from the activity's
// getArguments(): the launch fact from SolidRTActivity, plus the go client's
// dev-server address.
fn android_args(argc: i32, argv: *mut *mut i8) -> Vec<String> {
  if argv.is_null() || argc <= 0 {
    return Vec::new();
  }
  (0..argc as isize)
    .filter_map(|i| {
      let ptr = unsafe { *argv.offset(i) };
      if ptr.is_null() {
        return None;
      }
      // c_char is u8 on Android ARM, i8 elsewhere; cast so this builds on both.
      unsafe { std::ffi::CStr::from_ptr(ptr as *const std::ffi::c_char) }.to_str().ok().map(str::to_owned)
    })
    .collect()
}

// The launch facts SolidRTActivity.getArguments() passes: `--restored` (the
// activity was recreated from saved state), `--link <link>` (the intent's
// data) and a notification tap's wake (`--wake <action>` and its
// `--wake-data key=value` pairs, the windowless flags' spelling, read by
// their parser); see Launch. A wake flag that does not parse is logged and
// the launch goes on without the wake.
fn launch_arg(args: &[String]) -> crate::Launch {
  let restored = args.iter().any(|arg| arg == "--restored");
  let mut link = None;
  let mut wake = crate::entry::WindowlessFlags::new();
  let mut wake_broken = false;
  let mut it = args.iter().cloned();
  while let Some(arg) = it.next() {
    if arg == "--link" {
      link = it.next();
    } else if arg == "--wake" || arg == "--wake-data" {
      if let Err(e) = wake.take(&arg, &mut it) {
        log::warn!("[sol] The launch wake is dropped: {e}");
        wake_broken = true;
      }
    }
  }
  let wake = wake.reason.filter(|_| !wake_broken).map(|reason| (reason, wake.data));
  crate::Launch { restored, link, wake }
}

// `--dev-server <addr>`: the dev server the go client should auto-dial; None
// when launched without it (e.g. tapping the app icon).
#[cfg(feature = "go")]
fn dev_server_arg(args: &[String]) -> Option<String> {
  let mut it = args.iter();
  while let Some(arg) = it.next() {
    if arg == "--dev-server" {
      return it.next().cloned();
    }
  }
  None
}

/// The exit code of a windowless start with no background entry to run.
const NO_BACKGROUND_EXIT: i32 = crate::entry::USAGE_EXIT;

/// Open the wake schedule before storage is anchored: the receiver's path,
/// which must record a fire before it knows whether a run follows (or
/// which app the APK packs). Quiet (`ore::wake::open_quiet`): the trigger
/// that follows takes every waiting fire into its own wake. Android's pref
/// dir is the files dir whatever the app (`ore::folders::pref_dir` ignores
/// it), the dir `storage::enter` opens later for a packed app and the
/// player alike, so that open finds the schedule already open.
fn open_schedule() {
  if let Some(dir) = crate::storage::pref_dir("") {
    crate::storage::open_schedule_in(&dir, ore::wake::open_quiet);
  }
}

/// The wake of a windowless run whose trigger `nativeDeliver` already told
/// ore (`wake::wake_from_trigger`): the same, except a tap, which was
/// pushed there and is only drained here (a second push would be a second
/// tap).
#[cfg(not(feature = "go"))]
fn wake_for_run(reason: String, data: Vec<(String, String)>) -> Option<crate::wake::Wake> {
  match crate::wake::classify(&reason, &data) {
    crate::wake::Trigger::Notify { .. } => crate::wake::scheduled_waiting(),
    _ => crate::wake::wake_from_trigger(reason, data),
  }
}

// What nativeDeliver answers (SolidRTWindowless, the DELIVERED_* constants
// there): a GUI host took the wake; the trigger needed no run; no host took
// it, and the receiver runs the windowless host.
const DELIVERED_GUI: i32 = 0;
const DELIVERED_HANDLED: i32 = 1;
const DELIVERED_NONE: i32 = 2;

// The windowless entry (SolidRTWindowless.deliver, from the receiver): the
// application context and SolidRTContext.class published for ore (a
// receiver may come first in its process), the schedule of wakes opened and
// told what the trigger means (a scheduled fire recorded and its repeat
// re-armed, the scheduled wakes re-armed at a boot), all before the run is decided,
// so a refused broadcast loses no fire. Then the wake goes to the GUI host
// when one holds the process (the background entry runs under the live
// platform and the GUI's engine is notified): DELIVERED_GUI. A trigger
// that leaves no windowless run to start (a boot with no fire waiting, a
// tap the schedule's sink delivered already): DELIVERED_HANDLED.
// No GUI host: DELIVERED_NONE, the fires wait in ore, and the receiver
// starts the windowless host (nativeRun, the android_entry! macro's).
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTWindowless_nativeDeliver(
  env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  context: *mut core::ffi::c_void,
  helpers: *mut core::ffi::c_void,
  reason: *mut core::ffi::c_void,
  keys: *mut core::ffi::c_void,
  values: *mut core::ffi::c_void,
) -> i32 {
  ore::android::publish_raw(env, context, helpers);
  open_schedule();
  let reason = ore::android::java_string_raw(env, reason);
  let data = ore::android::java_string_pairs_raw(env, keys, values);
  let delivery = match crate::wake::wake_from_trigger(reason, data) {
    None => crate::wake::Delivery::Handled,
    Some(wake) => crate::wake::deliver(wake),
  };
  match delivery {
    crate::wake::Delivery::Handled => DELIVERED_HANDLED,
    crate::wake::Delivery::NoHost => DELIVERED_NONE,
    _ => DELIVERED_GUI,
  }
}

// The activity's yield (SolidRTWindowless.yieldToActivity, before SDL's own
// setup in onCreate): stop the windowless run, if one is going.
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTWindowless_nativeStop(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
) {
  crate::wake::request_windowless_stop();
}

// The activity that yielded went away without the GUI host taking the
// platform (SolidRTWindowless.releaseFromActivity, from onDestroy, or from
// onCreate when SDL does not run main): the windowless runs may run again.
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTWindowless_nativeStopEnded(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
) {
  crate::wake::release_windowless_stop();
}

// --- End Android entry point ------------------------------

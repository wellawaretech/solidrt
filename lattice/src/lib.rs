mod cadence;
#[cfg(feature = "go")]
mod clipboard;
mod entry;
pub mod fonts;
mod frame;
#[cfg_attr(not(feature = "go"), allow(dead_code))]
mod frame_history;
// The packed-payload pieces (gl_libs, links): nothing in the go client, and
// links nothing on Android either (the activity is singleInstance).
#[cfg(any(feature = "go", feature = "test"))]
mod dialog;
#[cfg_attr(feature = "go", allow(dead_code))]
mod gl_libs;
#[cfg(feature = "go")]
mod go;
#[cfg(any(feature = "go", feature = "test"))]
mod haptics;
#[cfg(any(feature = "go", feature = "test"))]
mod input_plan;
mod manifest;
mod overlay;
mod paced_clock;
#[cfg(not(feature = "go"))]
mod payload;
mod plugins;
mod policy;
#[cfg(feature = "go")]
mod render_host;
mod runtime;
#[cfg(any(feature = "go", feature = "test"))]
mod settle;
#[cfg(any(feature = "go", feature = "test"))]
mod share;
mod stats;
#[cfg(any(feature = "go", feature = "test"))]
mod stats_query;
#[cfg(any(feature = "go", feature = "test"))]
mod stepped;
mod storage;
#[cfg(feature = "test")]
mod test_host;
mod wake;
mod windowless_host;
#[cfg(feature = "go")]
use render_host::RenderRun;
#[cfg(feature = "test")]
use test_host::TestRun;

#[cfg(test)]
mod tests;

pub use entry::{main, Modules, Program};
use fonts::merge_fonts;
pub use fonts::Fonts;
// What a custom runtime writes its modules against (`flux::gui::frame`,
// `flux::rquickjs`, `flux::alloy`), through the one dependency it names.
#[cfg(target_os = "android")]
pub use entry::{android_main, android_windowless};
pub use flux;

#[cfg_attr(not(feature = "go"), allow(dead_code))]
enum EngineCmd {
  // Return to the player; only the dev session sends this.
  #[cfg(feature = "go")]
  Stop,
  // End the engine loop: ui_thread returns, the event receiver drops, alloy's
  // run loop winds down on its next send and `run` returns to main. The
  // graceful process end, used where the platform wants the run loop to
  // return rather than a process exit (Android: SDL_main returning lets
  // SDLActivity finish the activity itself).
  Quit,
  // `app_id` names the app a dev push belongs to (from its installed
  // manifest); the runtime re-anchors into that app's data sandbox before the
  // reload applies. None for pushes without a manifest (bytecode one-shots,
  // the BSOD trigger), which keep the current sandbox. `args` is the app's
  // argument vector for this start (the dev session's configured args; empty
  // for a player launch), exposed as flux:process argv.
  Reload {
    code: String,
    app_id: Option<String>,
    args: Vec<String>,
  },
}

// What leaving the current app means, decided by host context (see
// okf/done/exit-to-launcher.md), behind the two sol:app verbs.
//
// exit() ends the app instance: with the player hosting an app (or the
// BSOD), Stop returns to the player, dropping the dev connection on the way
// (see DevExitHandle); at the player root, and always in player-less runtime
// builds, the client quits - process exit on desktop, on Android the
// activity finishes so the next launch starts fresh. In a render it ends the
// run instead: the frame budget is only an upper bound, and there is no
// player to return to.
//
// background() leaves the app without ending it: under the player it is
// the same return to the player (leaving a hosted app means the player);
// otherwise the OS takes the client to the background - moveTaskToBack on
// Android, which is what the system does for back at the root since
// Android 12 and core's default action for an unprevented `back` there; a
// minimized window on desktop; nothing on iOS, which has no such API
// (ore's minimize says so, and alloy logs it). The suspend hook runs on
// the way on Android, through the event watch, and no quit hook does: the
// app is not ending.
#[derive(Clone)]
struct ExitPolicy {
  // A render's stop flag: exit() ends the run after the frame it is in, the
  // frames so far kept (see render_host.rs); None outside a render.
  render_stop: Option<Arc<AtomicBool>>,
  #[cfg(feature = "go")]
  player_active: Arc<std::sync::atomic::AtomicBool>,
  engine_tx: tokio::sync::mpsc::UnboundedSender<EngineCmd>,
  alloy_cmd_tx: std::sync::mpsc::Sender<alloy::AlloyCommand>,
  #[cfg(feature = "go")]
  dev: Option<go::DevExitHandle>,
}

impl ExitPolicy {
  fn background(&self) {
    if self.render_stop.is_some() {
      // A render has no background to go to; ending the run is the only
      // honest reading.
      self.exit();
      return;
    }
    #[cfg(feature = "go")]
    if !self.player_active.load(Ordering::Relaxed) {
      if let Some(dev) = &self.dev {
        dev.disconnect();
      }
      let _ = self.engine_tx.send(EngineCmd::Stop);
      return;
    }
    let _ = self.alloy_cmd_tx.send(alloy::AlloyCommand::Background);
  }

  fn exit(&self) {
    if let Some(stop) = &self.render_stop {
      // The render host ends the run in order (the writer finishes, the
      // engine loop quits, alloy stops the raster thread).
      stop.store(true, Ordering::Relaxed);
      return;
    }
    #[cfg(feature = "go")]
    if !self.player_active.load(Ordering::Relaxed) {
      if let Some(dev) = &self.dev {
        dev.disconnect();
      }
      // A failed send means the engine loop is already shutting down; there
      // is nothing left to stop.
      let _ = self.engine_tx.send(EngineCmd::Stop);
      return;
    }
    if cfg!(target_os = "android") {
      // Finish the activity the way the platform does it: SDL_main returns
      // and SDLActivity calls finish() (its SDLMain runnable), so the next
      // launch starts a fresh process instead of resuming this one. A
      // failed send means the engine loop is already gone.
      let _ = self.engine_tx.send(EngineCmd::Quit);
    } else {
      // Desktop and iOS: the process ends (on iOS the user sees the home
      // screen; Apple discourages apps that exit themselves, which is the
      // app's call). Nothing may be in a GL call when the exit unloads the
      // driver.
      alloy::stop_raster();
      std::process::exit(0);
    }
  }
}

// How long the runner waits for the app's lifecycle hooks (see run_hook)
// before letting the platform proceed without them.
//
// Quit: bounded by the platform's close budget. On Android,
// SDLActivity.onDestroy joins the SDL thread for 1000 ms and then continues
// regardless, so the hook plus the process end must fit inside that. Desktop
// has no hard budget; the bound is what a closing window may keep the
// process alive for.
#[cfg(target_os = "android")]
const QUIT_HOOK_DEADLINE: std::time::Duration = std::time::Duration::from_millis(700);
#[cfg(not(target_os = "android"))]
const QUIT_HOOK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(2);
// Suspend: bounded by what the suspend hold buys (see ore::lifecycle::SuspendHold).
// iOS grants a background task about 30 s; Android keeps a backgrounded
// process running anyway. A finishing Android activity gets onDestroy's
// Quit within this window, and the quit hook waits for the suspend work
// still in flight under its own, tighter, deadline. A constant, not the
// platform's budget: iOS reports the budget only once the app is in the
// background, and the hold is taken earlier, at resign-active. The budget's
// end is a fact the hold reports as it happens (`SuspendHold::expired`),
// which run_hook logs. 10 s sits inside the iOS budget with room for the
// system to grant far less, and is also our own cap on how long an app may
// keep the process alive after the user left.
const SUSPEND_HOOK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);
// How often the gate advances JS virtual time while a hook is pending. The
// timers are frame-driven (the frame verb advances them on every tick), and
// a suspended platform produces no ticks (Android blocks the pump while
// paused), so a handler's setTimeout would never fire; the gate pumps time
// itself at about a frame's cadence meanwhile.
const HOOK_TIMER_PUMP: std::time::Duration = std::time::Duration::from_millis(16);

// The lifecycle gate: tell the app (`suspend` or `quit` on the event bus,
// carrying a `done()` the JS side calls once its handlers' promises settled)
// and wait for the answer up to `deadline`, keeping JS timers marching
// meanwhile. Both platform-initiated ends go through here; the app-initiated
// exit() runs the same JS dispatch on its own before calling the native
// verb. Returns whether the app finished in time; on expiry the platform
// proceeds anyway and the miss is logged, since fighting the platform there
// gets the app killed outright. No engine means nothing to ask. Runs as its
// own task beside the events task, never inside it: the events task is what
// forwards frame signals and later events, and a hook that stalled it would
// stall the app it is waiting for. `budget`: the suspend hold, whose
// platform budget ending with the hook still running is logged once (the
// process is frozen moments later; the wait goes on, there is nothing else
// to do).
async fn run_hook(
  exec: Option<ExecHandle>,
  name: &'static str,
  deadline: std::time::Duration,
  budget: Option<&ore::lifecycle::SuspendHold>,
) -> bool {
  let Some(exec) = exec else {
    return true;
  };
  let (done_tx, mut done_rx) = tokio::sync::oneshot::channel::<()>();
  flux::gui::events::emit_hook(
    &exec,
    name,
    Box::new(move || {
      let _ = done_tx.send(());
    }),
  );
  let mut budget_noted = false;
  let wait = async {
    loop {
      tokio::select! {
        // A closed channel means the engine went away with the hook
        // unanswered; that is as final as an answer.
        _ = &mut done_rx => break,
        _ = tokio::time::sleep(HOOK_TIMER_PUMP) => {
          exec.exec(|ctx| flux::advance_virtual_time_to_now(&ctx));
          if let Some(hold) = budget.filter(|h| !budget_noted && h.expired()) {
            log::warn!(
              "[sol] {name}: the platform's background budget ended with the {name} handler still running (after {} ms)",
              hold.age().as_millis()
            );
            budget_noted = true;
          }
        }
      }
    }
  };
  match tokio::time::timeout(deadline, wait).await {
    Ok(()) => true,
    Err(_) => {
      log::warn!("[sol] {name} handler did not finish within {} ms", deadline.as_millis());
      false
    }
  }
}

use alloy::renderer::ISize;
#[cfg(feature = "go")]
use alloy::rendertree::FontPayload;
use alloy::rendertree::{PlatformContext, RenderTree};
use alloy::{AlloyEvent, InputState};
use flux::{ExecHandle, FluxEngine};
use runtime::UiRuntime;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

// Receives the soft-keyboard (IME) inset height in pixels from
// SolidRTActivity.nativeKeyboardInset (Android UI thread) and stores it in
// ore for the pump to pick up. The export lives in the cdylib so the symbol
// lands in libmain.so; the env/class pointers are unused.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTActivity_nativeKeyboardInset(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  px: core::ffi::c_int,
) {
  ore::window::set_keyboard_inset_px(px as i32);
}

// Receives hardware-keyboard presence from SolidRTActivity (initial device
// scan plus input-device hotplug). SDL's Android backend never registers
// keyboards, so this is the only source of the fact there.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTActivity_nativeHardwareKeyboard(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  present: u8,
) {
  ore::window::set_hardware_keyboard(present != 0);
}

// Receives the display density from SolidRTActivity on a configuration
// change (the user's display-size setting): SDL reads the density once, at
// start, so ore takes a new one from here (ore's window/reported_scale.rs).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTActivity_nativeDisplayDensity(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  density_dpi: core::ffi::c_int,
) {
  ore::window::set_density_dpi(density_dpi as i32);
}

// Receives "the system destroyed the video plane's surface" from
// SolidRTActivity (the activity went to the background while a plane
// existed); the plane's owner reads it and ends playback.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTActivity_nativeVideoPlaneLost(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
) {
  ore::video_plane::set_lost();
}

// Receives a file dialog's answer from SolidRTActivity (the activity's
// result, on the Android UI thread): the picked document URIs with their
// display names, both empty on a cancel. The arrays are forwarded opaque;
// ore reads them with its JNI binding.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTActivity_nativeDialogResult(
  env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  id: i64,
  uris: *mut core::ffi::c_void,
  names: *mut core::ffi::c_void,
) {
  ore::dialog::android_result_raw(env, id, uris, names);
}

// Receives a share sheet's outcome from SolidRTActivity (on the Android UI
// thread): whether share `id` went out (a target picked, or one of the
// sheet's own actions) or the sheet closed without one.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTActivity_nativeShareResult(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  id: i64,
  shared: u8,
) {
  ore::share::android_result(id, shared != 0);
}

// Receives one Choreographer frame time from the video plane view (every
// display frame while a plane is attached): the vsync phase the decoder
// worker snaps its release times to.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTActivity_nativeVideoPlaneVsync(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  frame_time_ns: i64,
) {
  ore::video_plane::set_vsync_ns(frame_time_ns);
}

// Receives one finger sample from SolidRTSurface (Android UI thread): the
// touch path that carries each sample's own time, which SDL's does not
// (see ore's touch.rs).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTSurface_nativeTouch(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  pointer_id: core::ffi::c_int,
  action: core::ffi::c_int,
  x: f32,
  y: f32,
  time_ns: i64,
) {
  ore::touch::push(pointer_id as i32, action as i32, x, y, time_ns);
}

// Receives a held redraw from SolidRTSurface (Android UI thread): the
// platform shows the window only once the surface has a frame built after
// this ask; ore answers with the generation (see ore's redraw.rs).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTSurface_nativeRedrawNeeded(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
  generation: core::ffi::c_int,
) {
  ore::redraw::request(generation as i32);
}

// What nativeDeliver answers (SolidRTWindowless, the DELIVERED_* constants
// there): a GUI host took the wake; the trigger needed no run; no host took
// it, and the receiver runs the windowless host.
#[cfg(target_os = "android")]
const DELIVERED_GUI: i32 = 0;
#[cfg(target_os = "android")]
const DELIVERED_HANDLED: i32 = 1;
#[cfg(target_os = "android")]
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
#[cfg(target_os = "android")]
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
  storage::open_schedule();
  let reason = ore::android::java_string_raw(env, reason);
  let data = ore::android::java_string_pairs_raw(env, keys, values);
  let delivery = match wake::wake_from_trigger(reason, data) {
    None => wake::Delivery::Handled,
    Some(wake) => wake::deliver(wake),
  };
  match delivery {
    wake::Delivery::Handled => DELIVERED_HANDLED,
    wake::Delivery::NoHost => DELIVERED_NONE,
    _ => DELIVERED_GUI,
  }
}

// The activity's yield (SolidRTWindowless.yieldToActivity, before SDL's own
// setup in onCreate): stop the windowless run, if one is going.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTWindowless_nativeStop(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
) {
  wake::request_windowless_stop();
}

// The activity that yielded went away without the GUI host taking the
// platform (SolidRTWindowless.releaseFromActivity, from onDestroy, or from
// onCreate when SDL does not run main): the windowless runs may run again.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn Java_com_solidrt_app_SolidRTWindowless_nativeStopEnded(
  _env: *mut core::ffi::c_void,
  _class: *mut core::ffi::c_void,
) {
  wake::release_windowless_stop();
}

// --- End Android entry point ------------------------------

pub const VERSION: &str = match option_env!("SOLIDRT_VERSION") {
  Some(v) => v,
  None => "0.0.0-dev",
};

/// Build profile reported to the dev server (list_clients), so "is this a
/// debug binary" is checkable without inspecting the file. The make passes
/// the profile it built (runtime.mk: debug, release, release-opt, ci); a
/// bare cargo build reports by its assertions.
#[cfg_attr(not(feature = "go"), allow(dead_code))]
pub(crate) const PROFILE: &str = match option_env!("SOLIDRT_PROFILE") {
  Some(profile) => profile,
  None => {
    if cfg!(debug_assertions) {
      "debug"
    } else {
      "release"
    }
  }
};

/// The Wayland app id (X11 class) every window carries. A compositor tiles an
/// ordinary resizable window and a client cannot ask to float, so a user's
/// window rule matches this stable id to float the window instead of the
/// executable name, which differs per binary.
const APP_ID: &str = "solidrt";

/// QuickJS call-stack soft limit of every engine lattice runs: the engine's
/// cap (`flux::MAX_JS_STACK_SIZE`, the largest limit rquickjs passes to
/// QuickJS), held below the UI thread's native stack reservation by flux's
/// `NATIVE_STACK_HEADROOM`.
/// The window's engine runs on alloy's UI thread, so with the headroom deep
/// recursion throws a clean "Maximum call stack size exceeded" instead of
/// overflowing the native stack. A thread lattice spawns for an engine of its
/// own is sized for it (`flux::engine_thread`).
const JS_STACK_SIZE: usize = {
  let room = alloy::UI_THREAD_STACK_SIZE - flux::NATIVE_STACK_HEADROOM;
  if flux::MAX_JS_STACK_SIZE < room {
    flux::MAX_JS_STACK_SIZE
  } else {
    room
  }
};

/// The app to run: either JS source (dev/default) or precompiled bytecode (packed binary).
#[derive(Clone)]
pub(crate) enum AppSource {
  Text(String),
  #[cfg_attr(feature = "go", allow(dead_code))]
  Bytecode(Vec<u8>),
}

/// What to run, threaded from `start` into the UI thread (kept distinct from the
/// runtime plumbing it travels with: the tokio handle, alloy context, channels).
/// The launch facts, reported to the app and never interpreted by the
/// runtime. `restored`: the system recreated the app from a session it ended
/// on its own (a suspended app reclaimed in the background) rather than
/// launching it anew; only Android reports it (SolidRTActivity's
/// savedInstanceState). Launches are always fresh on desktop and iOS: iOS
/// has no such signal (state restoration is opt-in and SDL does not
/// implement it), and a marker of our own could not tell a system reclaim
/// from the user's swipe-kill, after which restoring the session would be
/// the wrong answer. Behind
/// `env.launch`. `link`: the link the process was started with (an Android
/// VIEW intent's data, the runner's `--link`), raw; behind `env.launchLink`.
/// A link arriving while the app runs is an event instead (AlloyEvent::Link).
/// `wake`: the trigger the process was started for, its reason and data
/// (an Android notification tap's intent: the action and its extras), which
/// the GUI host delivers as a wake (`wake::wake_from_trigger`) once it
/// registered its background entry; a tap while the app runs reaches the
/// receiver's path instead (`nativeDeliver`).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct Launch {
  pub restored: bool,
  pub link: Option<String>,
  pub wake: Option<(String, Vec<(String, String)>)>,
}

// What a test run is started with; nothing in a build without test mode.
#[cfg(feature = "test")]
type TestSetup = test_host::TestRun;
#[cfg(not(feature = "test"))]
type TestSetup = std::convert::Infallible;
// The render host's shared state; nothing in a build without the dev client.
#[cfg(feature = "go")]
type RenderSetup = render_host::RenderHost;
#[cfg(not(feature = "go"))]
type RenderSetup = std::convert::Infallible;

struct RunOptions {
  app: Option<AppSource>,
  launch: Launch,
  // The packed app's display name (its manifest's), what the OS shows for
  // the app where the runtime registers its scheme (ore::link); None for a
  // dev run and for the player, which register nothing.
  display_name: Option<String>,
  // The frame rate of a headless (stepped) run, whose time is frame / fps;
  // None on a display.
  stepped_fps: Option<u32>,
  // The window size the run was started with (`--size`, or the default):
  // what a headless window is between the sizes a test sets.
  window_size: (u32, u32),
  // The window's geometry as alloy reads it before its loop starts
  // (`App::window_geometry`): what the first engine on a display is seeded
  // with, ahead of alloy's own first resize (see the engine build in
  // ui_thread).
  first_geometry: alloy::WindowGeometry,
  // The display's touch tuning and density as alloy reads them before its
  // loop starts, replayed into engines beside the geometry.
  first_display_facts: alloy::DisplayFacts,
  stats: bool,
  // Dev-server address to auto-connect on launch (go client only; see plugins::dev).
  dev_server: Option<String>,
  // The app's own fonts (a packed payload's, a `--assets` manifest's; none
  // for bare source), registered over the program's set (see merge_fonts).
  fonts: manifest::AppFonts,
  // The build capabilities the startup app's project declared it does not
  // use (a packed payload's manifest, a `--assets` manifest's; none for
  // bare source), left out of its engines (see Manifest::excluded_capabilities).
  excluded_capabilities: Vec<&'static str>,
  // Data-root resolution inputs (see storage::resolve).
  storage: storage::StorageSpec,
  // The app's argument vector (everything after the source path or a bare
  // `--` on the runner command line), exposed as flux:process argv. Process-
  // level: a reload or player-launched app sees the same vector.
  args: Vec<String>,
  // `--strict`: the capture's error tally (see ErrorTally); None otherwise.
  errors: Option<Arc<ErrorTally>>,
  // Test mode (test_host.rs): the run's options, and where its outcome goes
  // (false once the file failed to load or a test failed).
  test: Option<TestSetup>,
  test_passed: Arc<AtomicBool>,
  // The render host (render_host.rs), on a stepped run that renders.
  render: Option<RenderSetup>,
  // The app's background entry (a packed payload's, a `--assets`
  // manifest's): what a wake runs in an engine of its own while this host
  // holds the process (wake.rs); None when the app has none.
  background: Option<AppSource>,
  // The program (entry.rs): its modules, registered on every engine, and
  // the screens the runtime boots on its own.
  program: Program,
}

/// What `--strict` gates a capture on: the error-level lines the engine
/// logged - console.error (which carries the renderer's contained errors)
/// and every uncaught error (flux logs them at that level, logger.rs
/// report_error) - counted, with the first kept for the exit message
/// (okf/done/render-as-a-verification-gate.md).
#[derive(Default)]
pub(crate) struct ErrorTally {
  count: AtomicUsize,
  first: Mutex<Option<String>>,
}

impl ErrorTally {
  fn note(&self, msg: &str) {
    if self.count.fetch_add(1, Ordering::Relaxed) == 0 {
      // The first line only: a message may carry its stack trace below it.
      let line = msg.lines().next().unwrap_or(msg).to_string();
      *self.first.lock().expect("error tally lock poisoned") = Some(line);
    }
  }
}

/// Wrap an engine logger so error-level lines also reach the tally
/// (`--strict`); without one the logger passes through untouched.
fn counting_errors(
  tally: Option<Arc<ErrorTally>>,
  inner: impl Fn(flux::LogLevel, flux::LogKind, &str) + Send + Sync + 'static,
) -> impl Fn(flux::LogLevel, flux::LogKind, &str) + Send + Sync + 'static {
  move |level, kind, msg| {
    if let (Some(tally), flux::LogLevel::Error) = (&tally, level) {
      tally.note(msg);
    }
    inner(level, kind, msg)
  }
}

// How long the loop waits, between engines, for what the finished engine's
// teardown left in flight (its video workers releasing their codecs and the
// plane's surface) before it builds the next engine anyway, with a warning.
// The slowest release seen is a plane player's on the TV, 250 to 700 ms
// (okf/done/engine-swap-sequential-plugin-ownership.md).
const ENGINE_TEARDOWN_DEADLINE: std::time::Duration = std::time::Duration::from_millis(1500);

/// Between engines, once the finished engine's teardown is complete: every
/// destroy it deferred is reclaimed (nothing paints between engines, so the
/// reclaim runs against no references), so the next engine starts from the
/// registry the finished one found. Returns the registry count, the
/// caller's baseline for the leftover check: the gui plugins release what
/// they opened in their drops, so growth across a handover is a plugin
/// whose drop did not, never something to clean up after here.
fn reclaim_engine_textures(atx: &alloy::Context) -> usize {
  atx.reclaim_destroyed(&HashSet::new());
  atx.textures.len()
}

// Point the assets mount (see forge::fs) at the app's current installed
// version, so reads under assets/ resolve into the immutable version dir while
// the app runs; an app with nothing installed clears it (assets then come over
// the dev proxy or plain cwd). Re-run on every named reload: a fresh install
// of the same app moves the current version dir.
#[cfg(feature = "go")]
fn mount_assets(app_id: &str) {
  forge::fs::set_assets_base(go::store::current_version_dir(app_id).map(forge::fs::AssetsBase::Dir));
}

// Register the font set for `app_id`: the program's fonts plus the
// current installed version's manifest fonts, replacing whatever the previous
// app registered. Rebuilt from scratch on every app switch so fonts are
// per-app like the assets mount and the data sandbox - nothing accumulates
// across apps, and no alias is ever registered twice into one context.
#[cfg(feature = "go")]
fn apply_app_fonts(app_id: &str, platform: &PlatformContext, base_fonts: &[FontPayload]) {
  reset_fonts(platform, merge_fonts(base_fonts, go::store::app_fonts(app_id)));
}

// Replace the platform's font set and re-warm what the runtime draws outside
// the tree (the stats HUD): a reset voids every warm-up of the text atlas.
#[cfg(feature = "go")]
fn reset_fonts(platform: &PlatformContext, fonts: Vec<FontPayload>) {
  platform.reset_fonts(fonts);
  overlay::warm(platform);
}

/// The text atlas side cap, 16 MiB of R8; holds several thousand cells at
/// 16 px; raised only by measurement (okf/plans/text-atlas-cap.md). The
/// device's texture limit only lowers it; at the cap the atlas evicts what
/// nobody drew lately.
pub const TEXT_ATLAS_MAX_SIDE: u32 = 4096;

// The paint ceiling lattice chooses for the window's platform state, where
// alloy carries out none until told: the text atlas side cap
// (TEXT_ATLAS_MAX_SIDE), engine self-protection and not an app's concern.
// The snapshot raster budget is a runtime policy the app may override:
// policy::RuntimePolicies sets it.
fn apply_paint_policy(platform: &PlatformContext) {
  platform.text_atlas().set_side_cap(TEXT_ATLAS_MAX_SIDE);
}

// The mechanics of anchoring, separated from storage resolution so tests can
// exercise deleted-cwd recovery without the process-wide storage global.
// Ok(true) means the cwd moved; Ok(false) that it already pointed at a live
// `data_dir`. A cwd whose inode was unlinked makes current_dir() itself fail,
// so that path re-anchors rather than erroring; canonicalize keeps the
// comparison honest when the storage tree sits behind a symlink.
fn anchor_dir(data_dir: &std::path::Path) -> Result<bool, String> {
  if let Ok(cwd) = std::env::current_dir() {
    if data_dir.canonicalize().is_ok_and(|dir| dir == cwd) {
      return Ok(false);
    }
  }
  std::fs::create_dir_all(data_dir).map_err(|e| format!("cannot create {}: {e}", data_dir.display()))?;
  std::env::set_current_dir(data_dir).map_err(|e| format!("cannot enter {}: {e}", data_dir.display()))?;
  Ok(true)
}

// Anchor the process into `app_id`'s data sandbox (see storage: the cwd is
// the app's persistent data dir). The sandbox can vanish while the client
// runs - the player removes an app or wipes its cache once it stopped -
// stranding the cwd on an unlinked inode where every relative open fails, so
// anchoring is re-checked before every engine spin instead of done once.
// Quiet when the cwd is already right; without writable storage the cwd is
// left alone (startup warned once).
fn ensure_anchored(app_id: &str) {
  let Some(store) = storage::get() else { return };
  let data_dir = store.app_dir(app_id).join("data");
  match anchor_dir(&data_dir) {
    Ok(true) => log::info!("[sol] working directory set to {}", data_dir.display()),
    Ok(false) => {}
    Err(e) => log::warn!("[sol] could not anchor working directory: {e}"),
  }
}

// Back to the startup app: its claim replaces the stopped app's (the
// player's "default" home holds none), so another client may take the
// stopped app from here.
#[cfg(feature = "go")]
fn release_to_default(default_app_id: &str) {
  if let Err(e) = storage::claim_app(default_app_id) {
    log::error!("[sol] {e}");
  }
}

// Re-anchor into `app_id`'s data sandbox and record it as the app the process
// should be anchored to. `current` is intent, not observed state: if the
// anchor fails here, the loop-top ensure_anchored retries every engine spin
// until it holds.
fn anchor_app(app_id: &str, current: &mut Option<String>) {
  ensure_anchored(app_id);
  *current = Some(app_id.to_string());
}

// Who answers the app's own scheme in this host, for flux:link's
// registerProtocolHandler: a packed app owns its scheme (its app id; ore
// decides what registering means per platform); the dev client is no scheme
// handler, so app code that registers at startup runs unchanged under the
// player; a dev run of the runner has no app identity to register.
fn own_scheme(app_id: Option<&str>, display_name: Option<&str>) -> ore::link::OwnScheme {
  #[cfg(feature = "go")]
  {
    let _ = (app_id, display_name);
    ore::link::OwnScheme::NotHandler
  }
  #[cfg(not(feature = "go"))]
  match app_id {
    Some(app_id) => {
      ore::link::OwnScheme::Own { scheme: app_id.to_string(), display_name: display_name.unwrap_or(app_id).to_string() }
    }
    None => ore::link::OwnScheme::Unknown,
  }
}

// The launch link for the next run identified by `run_id`: the location its
// previous run reported, when the last reported location was that app's
// (see the reload re-entry state in the engine loop).
fn reentry_link(last_location: &Option<(Option<String>, String)>, run_id: &Option<String>) -> Option<String> {
  last_location.as_ref().filter(|(id, _)| id == run_id).map(|(_, location)| location.clone())
}

/// Closes the UI thread's mixer device (`flux::gui::close_audio`) when
/// `ui_thread` returns: its streams must go before SDL quits, which a drop
/// at thread exit would not guarantee.
struct CloseAudio;

impl Drop for CloseAudio {
  fn drop(&mut self) {
    flux::gui::close_audio();
  }
}

fn ui_thread(
  handle: tokio::runtime::Handle,
  atx: Arc<alloy::Context>,
  alloy_cmd_tx: std::sync::mpsc::Sender<alloy::AlloyCommand>,
  event_rx: std::sync::mpsc::Receiver<alloy::Arrival>,
  resampler: alloy::resample::SharedResampler,
  user_input_muted: Arc<AtomicBool>,
  opts: RunOptions,
) {
  // Declared first, so it drops last of the locals: after every engine,
  // before the parameters whose drop lets the main thread quit SDL.
  let _close_audio = CloseAudio;
  let RunOptions {
    app,
    launch,
    display_name,
    stepped_fps,
    window_size,
    first_geometry,
    first_display_facts,
    stats,
    dev_server,
    fonts,
    excluded_capabilities,
    storage: storage_spec,
    args,
    errors,
    test,
    test_passed,
    render,
    background,
    program,
  } = opts;
  #[cfg(feature = "go")]
  let player = program.player;
  let Program { modules, bsod, fonts: base_fonts, .. } = program;
  // Shared with the background engines a wake runs under this host
  // (wake.rs), which register the same modules.
  let modules = Arc::new(Mutex::new(modules));
  #[cfg(not(feature = "test"))]
  let _ = (&test, &test_passed);
  #[cfg(not(feature = "go"))]
  let _ = &render;
  // Only the go dev client consumes the launch dev-server address.
  #[cfg(not(feature = "go"))]
  let _ = dev_server;
  // Resolve the client storage tree, claim the app (a client started on an
  // app, a render, claims it like a push does) and anchor the process to
  // the app's data sandbox before any app code runs (see storage::enter).
  // The dev server is a separate process and unaffected.
  // The test and render hosts keep scheduled wakes in their engines: the tree's
  // schedule is not theirs to open (or its timer to fire into them).
  if let Err(e) = storage::enter(&storage_spec, test.is_none() && render.is_none()) {
    log::error!("[sol] {e}");
    std::process::exit(1);
  }
  // The startup app id: the anchor before any named reload, and what Stop
  // re-anchors to so the player never squats in a stopped app's sandbox
  // (removing that app must not fight the cwd, and the loop-top guard must
  // not resurrect its data dir).
  let default_app_id = storage_spec.app_id.clone().unwrap_or_else(|| "default".to_string());
  // The app the process should be anchored to (whose data/ is the cwd). This
  // is intent, not observed state: the loop-top ensure_anchored re-checks it
  // every engine spin, so a sandbox deleted while the client runs (player
  // app remove / cache wipe) is rebuilt before the next app run. A dev push
  // naming a different app re-anchors (see anchor_app).
  let mut current_app_id: Option<String> = Some(default_app_id.clone());
  // The build capabilities the running app's project declared it does not
  // use, left out of each engine built for it. The dev client reads them
  // from the installed version's manifest on every app switch (like its
  // fonts); the player declares nothing.
  #[cfg_attr(not(feature = "go"), allow(unused_mut))]
  let mut app_excluded = excluded_capabilities;
  // What a wake runs while this host holds the process.
  wake::set_gui_background(background.map(|entry| wake::Background {
    entry,
    excluded_capabilities: app_excluded.clone(),
    modules: modules.clone(),
  }));
  // The launch's own trigger (a notification tap that started the app):
  // this host holds the lease and registered its entry, so the wake runs
  // the background entry and reaches the window's engine once its entry's
  // top level ran (`wake::gui_engine_ready`). A tap the schedule's sink
  // already delivered leaves nothing to deliver here.
  if let Some((reason, data)) = launch.wake.clone() {
    if let Some(wake) = wake::wake_from_trigger(reason, data) {
      wake::deliver(wake);
    }
  }

  // The program's fonts, with the app's own over them. The dev client keeps
  // the program's so app switches rebuild the set from scratch (see
  // apply_app_fonts); embedded font bytes are borrowed Cows, so a clone of
  // the set copies no font data.
  let base_fonts = base_fonts.into_payloads();
  let platform = Arc::new(PlatformContext::new(merge_fonts(&base_fonts, fonts)));
  #[cfg(not(feature = "go"))]
  drop(base_fonts);
  overlay::warm(&platform);
  // Hand alloy's loop the demand gate's latch so it can self-schedule the
  // repaints its surface lifecycle requires (expose, resize settling,
  // return to visibility); the rebind+repaint policy lives in alloy's
  // liveness.rs.
  alloy_cmd_tx.send(alloy::AlloyCommand::SetFrameRequestLatch(platform.frame_request_handle())).ok();
  // The JS thread's busy flag: the flux engine sets it around each closure
  // it runs (every engine built below gets it), and alloy's idle-tick gate
  // reads it so no Tick is emitted while a frame is being built (see
  // AlloyCommand::SetUiBusyFlag).
  let ui_busy = Arc::new(AtomicBool::new(false));
  alloy_cmd_tx.send(alloy::AlloyCommand::SetUiBusyFlag(ui_busy.clone())).ok();
  // The runtime policies' layers (policy.rs), shared by the input-device
  // arm, the engine loop and every engine's sol:app. The measurement
  // overrides go in for the process's whole life, ahead of the first
  // defaults (InputDevices) and every app's choice. No event here: no
  // engine exists yet, and every engine build emits the policies in force.
  let policies = Arc::new(Mutex::new(policy::RuntimePolicies::new(alloy_cmd_tx.clone(), platform.clone())));
  {
    let mut policies = policies.lock().expect("runtime policies lock poisoned");
    if let Some(hold) = cadence::env_override() {
      policies.cadence.set_override(hold);
    }
    if let Some(mode) = policy::frame_pacing_env_override() {
      policies.set_frame_pacing_env(mode);
    }
  }
  platform.set_stats_enabled(stats);
  apply_paint_policy(&platform);
  let input_state = Arc::new(InputState::new());
  // The go client's boot rule: no app source means the player, always,
  // online or offline. Launched with a dev-server address, the player dials
  // it (sol:dev launchAddress) and the server's latched push provides the app;
  // installed apps are launched from the player's list, never auto-booted.
  #[cfg(feature = "go")]
  let mut current_app = app.unwrap_or_else(|| AppSource::Text(player.to_string()));
  #[cfg(not(feature = "go"))]
  let mut current_app = app.expect("runtime builds must provide an app source");
  // The running app's argument vector (flux:process argv), per app start:
  // the process tail for the app the process was started for, a push's args
  // for a dev reload, empty for the player and its launches.
  let mut current_args = args;
  let mut showing_bsod = false;

  // Bridge the synchronous Alloy event channel onto an async one: a blocking
  // recv on a dedicated thread forwards each event, so the event loop can await
  // events instead of polling on a timer.
  let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel::<runtime::Arrived>();
  // Raw wall origin behind the paced clock: the frame verb feeds ticks from
  // it, the sender below notes every event's arrival on it, and the
  // schedule-time timer reading samples it (see set_virtual_now_source).
  let wall_start = tokio::time::Instant::now();
  let ev_tx = runtime::EventSender::new(ev_tx, wall_start);
  // The dev connection's input-injection sender: synthetic downs/ups enter
  // the same batch loop as real SDL input (hit testing, focus, input
  // state); synthetic moves feed the resampler at the send site, following
  // the producer-side rule (see alloy's resample.rs).
  #[cfg(feature = "go")]
  let input_inject_tx = ev_tx.clone();
  // A stepped host's frame signals enter the same loop (see stepped.rs).
  #[cfg(any(feature = "go", feature = "test"))]
  let step_tx = ev_tx.clone();
  // A packed desktop app answers links for the second instance the OS starts
  // with one (ore::link's hand-off): each arrives as an OS-routed link does,
  // and the window is raised. Not the dev client, which is no scheme
  // handler, and not Android, where the activity is singleInstance.
  #[cfg(all(not(feature = "go"), not(target_os = "android")))]
  if let (Some(app_id), Some(store)) = (&storage_spec.app_id, storage::get()) {
    let events = ev_tx.clone();
    let commands = alloy_cmd_tx.clone();
    ore::link::listen(app_id, store.client_dir.clone(), &handle, move |link| {
      let _ = events.send(alloy::AlloyEvent::Link { link });
      let _ = commands.send(alloy::AlloyCommand::RaiseWindow);
    });
  }
  std::thread::spawn(move || {
    while let Ok(alloy::Arrival { event, at }) = event_rx.recv() {
      if ev_tx.send_at(event, at).is_err() {
        break;
      }
    }
  });

  handle.block_on(async {
    let local = tokio::task::LocalSet::new();
    let current_exec: Rc<RefCell<Option<ExecHandle>>> = Rc::new(RefCell::new(None));
    let current_exec_events = current_exec.clone();
    // The lifecycle gate's view of the engine (see run_hook).
    let current_exec_hooks = current_exec.clone();
    // Whether the quit hook is running: a second Quit is dropped.
    let quitting = std::rc::Rc::new(std::cell::Cell::new(false));
    // The last delivered visibility and window geometry, replayed into
    // every engine built (see the engine build below). The window facts
    // reach a fresh engine through alloy's EmitInitEvents, which the main
    // loop answers on its next turn, and that answer runs in this thread's
    // event task, behind the engine's build: the entry module evaluates
    // first, while closures queued on the engine between its build and the
    // evaluation drain ahead of it (flux's engine run). So the replays are
    // queued there. The window's size, on a display and while visible:
    // without it the app's first render reads a 0x0 window (seeded with
    // alloy's read before its loop, then the last delivered resize). Visibility: on Android the
    // main loop sits in the blocked pump while the app is hidden, so an
    // engine built then (a dev push, a player navigation) would read the
    // default `visible` until the return. The launch fact is replayed
    // beside them the same way.
    let window_visible = std::rc::Rc::new(std::cell::Cell::new(true));
    let window_visible_build = window_visible.clone();
    let window_geometry = std::rc::Rc::new(std::cell::Cell::new(first_geometry));
    let window_geometry_build = window_geometry.clone();
    // The display facts (the touch tuning, the density), replayed the same
    // way so the app's first render reads them, not the fallbacks.
    let display_facts = std::rc::Rc::new(std::cell::Cell::new(first_display_facts));
    let display_facts_build = display_facts.clone();
    // The back watchdog's probe handle and its engine-change guard: bumped on
    // every engine build so a watchdog armed against a dead app never fires
    // into its successor.
    let current_exec_probe = current_exec.clone();
    let engine_generation = Arc::new(AtomicU64::new(0));
    let engine_generation_events = engine_generation.clone();

    let platform_events = platform.clone();
    let input_state_events = input_state.clone();
    // Virtual present counter the stepped clock derives time from (frame/fps),
    // published by the frame verb. Unused in run mode.
    let stepped_frame = Arc::new(AtomicU64::new(0));
    // Run-mode pacing for the animation timestamps (see paced_clock). None on
    // a stepped run, which uses the deterministic frame/fps clock.
    let paced_clock = match stepped_fps {
      Some(rfps) if rfps > 0 => None,
      _ => Some(paced_clock::PacedClock::new()),
    };
    // Dev-tool pause/step/scale state, shared with the dev connection (which
    // is the only writer); permanently scale 1 in builds without one.
    let clock_control = runtime::ClockControl::new();
    // flux::Timeline is the frame timeline the rAF/render timestamps march
    // on - frame-stepped, pausable by the dev clock control - for native
    // consumers (video sync). The virtual timers march on it only when
    // stepped; in run mode they take the paced clock's wall-anchored timer
    // reading (see the install below). Injected into each engine; persists
    // across reloads for continuous time. performance.now() is deliberately
    // NOT on it: that is real elapsed time, for measuring work; Date.now()
    // is calendar time.
    // The rate of that clock: fixed for a render, a test's to set before
    // its first frame (see stepped::Stepper).
    let frame_rate = Arc::new(AtomicU32::new(stepped_fps.unwrap_or(0)));
    let timeline = match stepped_fps {
      // Stepped: derive time from the present counter (frame/fps) so the
      // frame timeline is deterministic and renders reproducible.
      Some(rfps) if rfps > 0 => {
        let stepped_frame = stepped_frame.clone();
        let frame_rate = frame_rate.clone();
        flux::Timeline::new(move || {
          stepped_frame.load(Ordering::Relaxed) as f64 * 1000.0 / frame_rate.load(Ordering::Relaxed) as f64
        })
      }
      // Run mode: the paced frame clock (see paced_clock; the frame verb ticks
      // it, correcting toward wall time at normal speed).
      _ => {
        let paced = paced_clock.clone().expect("run mode has a paced clock");
        flux::Timeline::new(move || paced.now_ms())
      }
    };
    let mut ui_runtime = runtime::FluxRuntime::new(
      current_exec_events,
      stepped_frame.clone(),
      paced_clock.clone(),
      clock_control.clone(),
      wall_start,
      timeline.clone(),
      platform.clone(),
      resampler.clone(),
      input_state.clone(),
    );

    // Live input capture (see `--capture` in dev-server.ts): set from the
    // dev server's `welcome`/`capture` messages (see go::DevSession::start
    // below). Captured events are forwarded to the dev server over the
    // outbound channel, not written locally -- the server decides what to do
    // with them.
    let capture_enabled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let capture_enabled_events = capture_enabled.clone();
    // One outbound text channel to the dev server: capture events, forwarded
    // log lines, and query replies. The connection task drains it into the
    // websocket while connected.
    let (outbound_tx, outbound_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let capture_tx = outbound_tx.clone();
    // True while a dev-server connection is up; gates log forwarding so an
    // offline app never queues log lines (see go::dev_logger).
    let dev_connected = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // True while a pushed version installs; the overlay badge says so.
    let dev_installing = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // Whether the overlay draws the dev-session badge (MUTED, INSTALLING):
    // on by default, the server's `badge` setting turns it off (POST
    // /stats?badge=false), so a measurement under a mute sees no badge.
    let dev_badge = Arc::new(std::sync::atomic::AtomicBool::new(true));
    // One wasm engine for the process: every app engine runs modules on it,
    // and the store precompiles pushed modules with it, so an install fills
    // exactly the cache slots the app will read.
    #[cfg(feature = "wasm")]
    let wasm_engine = match forge::wasm::WasmEngine::new() {
      Ok(engine) => Some(engine),
      Err(e) => {
        log::warn!("[sol] wasm engine unavailable, flux:wasm will throw: {e}");
        None
      }
    };
    // Latest stats figures, published by the draw loop every frame; the dev
    // connection answers stats queries from here without touching this thread.
    let stats_snapshot = Arc::new(std::sync::Mutex::new(stats::StatsSnapshot::default()));
    // Per-frame history behind the stats query's window summary; written by
    // the draw loop once per rebuild. Outlives engines so a reload keeps the
    // recent frames.
    let frame_history = Arc::new(std::sync::Mutex::new(frame_history::FrameHistory::new()));
    // Send-safe copy of the live engine's exec handle, refreshed on each engine
    // build; the dev connection uses it to snapshot the render tree on the JS
    // thread for tree queries.
    let query_exec: Arc<std::sync::Mutex<Option<ExecHandle>>> = Arc::new(std::sync::Mutex::new(None));
    // Where the app says it is (reportLocation in sol:dev); process-level so
    // it outlives the engine that reported it, see the reload re-entry below.
    let location_slot = plugins::dev::LocationSlot::default();
    // The runtime policies the app's core reports (reportRuntimePolicies in
    // sol:dev), for the dev listing; per engine, cleared at each build.
    let policies_slot = plugins::dev::PoliciesSlot::default();
    // Reload re-entry. A run is identified by the app it belongs to: a
    // push's app_id (None for a push without a manifest), the default id for
    // the player. When a run ends having reported a location, the location
    // is kept with that identity, and the next run of the same identity
    // starts with it as its launch link, so a dev rebuild comes back to the
    // screen it left; a build failure's BSOD in between reports nothing and
    // so keeps what the app said. A different app (a player launch, the
    // player after a stop) starts from its own beginning. The process launch
    // link goes to the first run only.
    let mut run_id: Option<String> = Some(default_app_id.clone());
    let mut last_location: Option<(Option<String>, String)> = None;
    let mut next_link: Option<String> = launch.link.clone();
    #[cfg(not(feature = "go"))]
    let _ = (capture_enabled, outbound_rx, &dev_connected, &outbound_tx, &clock_control);

    // Pacing policy sender for the event loop below (see the InputDevices
    // arm); the original stays with this thread for later commands.
    let policies_events = policies.clone();
    let current_exec_policies = current_exec.clone();
    local.spawn_local(async move {
      loop {
        // One batch per cycle: block for the first event, then drain whatever
        // else is queued, with one coalescing rule: frame signals
        // (FrameRendered / Tick) collapse to the newest one, dispatched
        // after the batch's input. A frame signal triggers a full paint +
        // present on this thread; when presents stall (driver throttling,
        // an occluded window) the signals pile up in the unbounded queue,
        // and each stale one replays another paint into the saturated
        // swapchain - the loop falls arbitrarily far behind, re-animating
        // old hover states and starving input and dev queries. Only the
        // newest signal matters; the dropped ones are exactly the catch-up
        // frames a browser skips too - but their refresh counts are not
        // dropped: the delivered signal carries the sum, so the app
        // timeline still advances by every refresh the display went
        // through (see runtime::coalesce_frame_signals). A stepped host
        // asks for one frame at a time (no Ticks), so its frames never see
        // a collapse. Pointer moves never appear here: their producers
        // consume them into the resampler (see alloy's resample.rs) and the
        // frame verb samples one position per pointer per signal, so a
        // stalled drain replays no stale positions either.
        let Some(first) = ev_rx.recv().await else {
          log::info!("[sol] event task ended: every event sender is gone");
          break;
        };
        let mut events: Vec<runtime::Arrived> = Vec::new();
        let mut frame_signal: Option<runtime::Arrived> = None;
        let mut incoming = Some(first);
        loop {
          let arrived = match incoming.take() {
            Some(arrived) => arrived,
            None => match ev_rx.try_recv() {
              Ok(arrived) => arrived,
              Err(_) => break,
            },
          };
          match arrived.event {
            signal @ (AlloyEvent::FrameRendered { .. } | AlloyEvent::Tick { .. }) => {
              let event = match frame_signal.take() {
                Some(older) => runtime::coalesce_frame_signals(older.event, signal),
                None => signal,
              };
              frame_signal = Some(runtime::Arrived { event, raw_ms: arrived.raw_ms });
            }
            event => events.push(runtime::Arrived { event, raw_ms: arrived.raw_ms }),
          }
        }
        let batch = events.into_iter().chain(frame_signal);
        for runtime::Arrived { event, raw_ms } in batch {
          if capture_enabled_events.load(Ordering::Relaxed) {
            if let Some(script_event) = alloy::ScriptEvent::from_alloy_event(&event) {
              let kind = if script_event.down { "keydown" } else { "keyup" };
              // W3C key values include printables like `"` and `\`; escape them
              // so the hand-built JSON line stays valid.
              let key = script_event.key.replace('\\', "\\\\").replace('"', "\\\"");
              let _ = capture_tx.send(format!(r#"{{"type":"capture","kind":"{kind}","key":"{key}"}}"#));
            }
          }
          // Runner bookkeeping: device and window facts that outlive any single
          // engine (the pointer positions hover refresh reads, the platform's
          // window geometry, fps). Everything engine-facing happens behind the
          // UiRuntime verbs below.
          match &event {
            AlloyEvent::Quit => {
              // The platform is ending the app: run the quit hook (which
              // waits for any suspend work still in flight on the JS side),
              // then end the process as before. Beside this task, not in it
              // (see run_hook): frames keep ticking until the exit.
              // Once: Android sends its queued Quit beside the lifecycle
              // watch's TERMINATING, so a second Quit finds the first's
              // hook already running.
              if quitting.replace(true) {
                log::debug!("[sol] quit (repeated)");
                continue;
              }
              log::info!("[sol] quit");
              let exec = current_exec_hooks.borrow().clone();
              tokio::task::spawn_local(async move {
                run_hook(exec, "quit", QUIT_HOOK_DEADLINE, None).await;
                alloy::stop_raster();
                std::process::exit(0)
              });
              continue;
            }
            AlloyEvent::Key { modifiers, .. } => {
              input_state_events.set_modifiers(*modifiers);
            }
            AlloyEvent::Resize { size, safe_area, display_scale } => {
              let geometry = alloy::WindowGeometry { size: *size, safe_area: *safe_area, display_scale: *display_scale };
              note_window(&platform_events, geometry);
              // A display's only: a stepped run is not replayed (see the
              // engine build).
              if stepped_fps.is_none() {
                window_geometry.set(geometry);
              }
            }
            AlloyEvent::TouchMetrics { metrics } => {
              display_facts.set(alloy::DisplayFacts { touch_metrics: *metrics, ..display_facts.get() });
            }
            AlloyEvent::DisplayDensity { points_per_mm } => {
              display_facts.set(alloy::DisplayFacts { points_per_mm: *points_per_mm, ..display_facts.get() });
            }
            // Move positions are recorded by the frame verb from the
            // resampler's samples; only the arrival-dispatched events pass
            // through here, the resampler's flush ahead of an up among
            // them.
            AlloyEvent::PointerMove { pointer_id, pointer_type, x, y, modifiers, .. }
            | AlloyEvent::PointerDown { pointer_id, pointer_type, x, y, modifiers, .. } => {
              input_state_events.set_pointer_pos((*pointer_type, *pointer_id), *x, *y);
              input_state_events.set_modifiers(*modifiers);
            }
            AlloyEvent::PointerUp { pointer_id, pointer_type, x, y, modifiers, .. }
            | AlloyEvent::PointerCancel { pointer_id, pointer_type, x, y, modifiers } => {
              input_state_events.set_pointer_pos((*pointer_type, *pointer_id), *x, *y);
              input_state_events.set_modifiers(*modifiers);
              // Touch pointers end at release or cancel; mouse pointers persist.
              if *pointer_type == ore::input::PointerType::Touch {
                input_state_events.remove_pointer((*pointer_type, *pointer_id));
              }
            }
            AlloyEvent::Wheel { modifiers, .. } => input_state_events.set_modifiers(*modifiers),
            AlloyEvent::FrameRendered { fps, .. } | AlloyEvent::Tick { fps, .. } => {
              platform_events.set_fps(*fps);
            }
            // The defaults of the frame-pacing and cadence-hold policies
            // from the input-modality facts, re-evaluated on hotplug
            // (policy::default_frame_pacing, cadence::default_for). Only a
            // change of a value in force reaches alloy, and only a change of
            // a value or its source re-sends the runtimePolicies event; an
            // app's choice stays in force over a moved default.
            AlloyEvent::InputDevices { keyboard, mouse, touch, screen_keyboard } => {
              let pacing = policy::default_frame_pacing(*touch);
              let hold = cadence::default_for(*mouse);
              log::info!(
                "[sol] input devices: keyboard={keyboard} mouse={mouse} touch={touch} screen_keyboard={screen_keyboard} -> pacing default {pacing:?}, cadence hold default {hold:?}"
              );
              let (changed, snapshot) = {
                let mut policies = policies_events.lock().expect("runtime policies lock poisoned");
                let changed = policies.set_frame_pacing_default(*touch) | policies.cadence.set_default(hold);
                (changed, policies.snapshot())
              };
              if changed.any() {
                if let Some(exec) = current_exec_policies.borrow().as_ref() {
                  plugins::app::emit_runtime_policies(exec, snapshot);
                }
              }
            }
            _ => {}
          }
          match event {
            // FrameRendered reports the frame native just finished drawing. JS
            // uses the "render" event to compute the NEXT frame's state, so
            // shift the field by +1. The JS-side bootstrap owns frame 0;
            // without the shift, a render re-runs frame 0 at tick 0 and
            // duplicates a PNG.
            AlloyEvent::FrameRendered { frame, refreshes, present_at, reference, grid, .. } => {
              ui_runtime.frame(frame + 1, refreshes, runtime::FrameTimes { present_at, reference, grid })
            }
            // Tick's frame is already the next present index (one past the
            // last FrameRendered), so no +1 here.
            AlloyEvent::Tick { frame, refreshes, present_at, reference, grid, .. } => {
              ui_runtime.frame(frame, refreshes, runtime::FrameTimes { present_at, reference, grid })
            }
            // The back intent dispatches to JS like any window event, backed
            // by a liveness watchdog: the emit just queued runs synchronously
            // on the JS executor, so a probe queued behind it proves the
            // engine processed the dispatch (a handler prevented it, or
            // exit() already ran). No probe by the deadline means the engine
            // is wedged - and a blocked JS thread also blocks EngineCmd
            // handling here, so returning to the player is impossible; quit
            // the process so the user is never trapped. Skipped when the
            // engine changed meanwhile: that request belonged to an app that
            // is already gone.
            AlloyEvent::Back => {
              ui_runtime.event(&AlloyEvent::Back, raw_ms);
              let alive = Arc::new(std::sync::atomic::AtomicBool::new(false));
              if let Some(exec) = current_exec_probe.borrow().as_ref() {
                let probe = alive.clone();
                exec.exec(move |_| probe.store(true, Ordering::Relaxed));
              }
              let generation = engine_generation_events.load(Ordering::Relaxed);
              let generations = engine_generation_events.clone();
              tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                if !alive.load(Ordering::Relaxed) && generations.load(Ordering::Relaxed) == generation {
                  log::warn!("[sol] app did not respond to back; exiting");
                  alloy::stop_raster();
                  std::process::exit(1);
                }
              });
            }
            // Surface liveness (rebind + repaint on expose, resize, return to
            // visibility) is alloy's: its loop handles it before these events
            // arrive here (see alloy's liveness.rs and the
            // SetFrameRequestLatch registration above).
            //
            // Exposed carries no app-level meaning; not forwarded.
            AlloyEvent::Exposed => {}
            AlloyEvent::Visibility { visible } => {
              // Rare lifecycle transitions; logged so device traces show
              // whether and when the platform reported them (the resume
              // repaint pipeline depends on it).
              log::info!("[sol] visibility: {}", if visible { "visible" } else { "hidden" });
              window_visible.set(visible);
              // Forward to the engine as the sticky `visibility` event.
              // Same-state repeats are normal here (app + window paths, plus
              // the Android background watch); core's env signal dedupes.
              ui_runtime.event(&AlloyEvent::Visibility { visible }, raw_ms);
            }
            AlloyEvent::Suspend { hold } => {
              log::info!("[sol] suspend");
              // The hook runs beside this task, not in it: events keep
              // flowing (the Quit that follows a finishing Android activity
              // must get through), and the hold releases when the hook
              // answers or times out. Same LocalSet as the engine, so the
              // JS side progresses meanwhile.
              let exec = current_exec_hooks.borrow().clone();
              tokio::task::spawn_local(async move {
                let began = std::time::Instant::now();
                if run_hook(exec, "suspend", SUSPEND_HOOK_DEADLINE, Some(&hold)).await {
                  log::info!("[sol] suspend handler finished in {} ms; hold released", began.elapsed().as_millis());
                }
                drop(hold);
              });
            }
            event => ui_runtime.event(&event, raw_ms),
          }
        }
      }
    });

    #[cfg_attr(not(feature = "go"), allow(unused_variables))]
    let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<EngineCmd>();
    // True while the current engine runs the player itself (set at each
    // engine build); exit() at the player root quits instead of Stop-ing.
    #[cfg(feature = "go")]
    let player_active = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // The dev-server client: connection supervisor, recents, proxy state and the
    // sol.dev surface. None on a stepped run (and entirely absent without the
    // `go` feature). This is the runtime's only seam to the dev client.
    #[cfg(feature = "go")]
    let dev_session = go::DevSession::start(
      &handle,
      cmd_tx.clone(),
      stepped_fps,
      &local,
      current_exec.clone(),
      platform.stats_handles(),
      capture_enabled,
      dev_connected.clone(),
      dev_installing.clone(),
      dev_badge.clone(),
      wasm_engine.clone(),
      clock_control.clone(),
      input_inject_tx,
      alloy_cmd_tx.clone(),
      resampler.clone(),
      user_input_muted.clone(),
      outbound_rx,
      go::QueryHandles {
        stats: stats_snapshot.clone(),
        history: frame_history.clone(),
        exec: query_exec.clone(),
        outbound_tx: outbound_tx.clone(),
        location: location_slot.clone(),
        policies: policies_slot.clone(),
        modules: modules.lock().expect("modules lock poisoned").capabilities(),
      },
      dev_server,
    );
    #[cfg(feature = "go")]
    let render_stop = render.as_ref().map(|host| host.stop.clone());
    #[cfg(not(feature = "go"))]
    let render_stop: Option<Arc<AtomicBool>> = None;
    let exit_policy = ExitPolicy {
      render_stop,
      #[cfg(feature = "go")]
      player_active: player_active.clone(),
      engine_tx: cmd_tx.clone(),
      alloy_cmd_tx: alloy_cmd_tx.clone(),
      #[cfg(feature = "go")]
      dev: dev_session.as_ref().map(|d| d.exit_handle()),
    };

    if storage::get().is_none() {
      log::warn!("No fetch cache dir; fetch caching disabled");
    }

    // The registry count each engine started from: growth across a
    // handover is textures the previous app left alive, which the dev log
    // reports (reclaim_engine_textures).
    let mut texture_baseline: Option<usize> = None;
    // The previous engine's teardown handle (flux::gui::Teardown): what its
    // plugins' drops left in flight, awaited before the next engine exists.
    let mut teardown: Option<flux::gui::Teardown> = None;

    // Test mode: the file's run (which engine comes next, the records).
    #[cfg(feature = "test")]
    let mut test_run = test.map(|test| {
      // What a failed test's record says about the app (test_host.rs).
      let failures = test.failures;
      let details: flux::test::DetailsHook =
        Arc::new(move |ctx, name| test_host::failure_details(ctx, name, failures.as_deref()));
      flux::test::FileRun::new(flux::test::RunOptions { details: Some(details), ..test.options })
    });
    // The stepper a stepped host's engines step frames through (stepped.rs).
    #[cfg(any(feature = "go", feature = "test"))]
    let stepper = stepped::Stepper::new(
      step_tx,
      stepped_frame.clone(),
      frame_rate.clone(),
      resampler.clone(),
      alloy_cmd_tx.clone(),
      window_size,
    );
    #[cfg(not(any(feature = "go", feature = "test")))]
    let _ = (&frame_rate, window_size);
    #[cfg(feature = "go")]
    if let Some(host) = &render {
      stepper.reset(host.fps);
    }

    loop {
      // Re-anchor before anything in this spin touches the sandbox: the data
      // dir may have been deleted since the last spin, and a reload naming
      // the SAME app would otherwise keep the stranded cwd forever.
      if let Some(app_id) = &current_app_id {
        ensure_anchored(app_id);
      }
      // Fetch disk cache: per app, so cached assets are browsable and
      // clearable per app (and die with it on remove). Resolved per engine:
      // the anchored app changes across reloads.
      let fetch_cache_dir = storage::get()
        .map(|store| store.cache_dir(current_app_id.as_deref().unwrap_or("default")));
      // A test engine starts at frame 0 and time 0: before anything below
      // reads the timeline (the virtual timers are seeded from it).
      #[cfg(feature = "test")]
      if test_run.is_some() {
        stepper.reset(stepped::DEFAULT_FPS);
        if let (Some(store), Some(app_id)) = (storage::get(), &current_app_id) {
          test_host::empty_sandbox(store, app_id);
        }
        // The damage debug switch is the context's and outlives an engine:
        // a test that set it and was torn down before its own reset would
        // otherwise leave every later test rendering in full. The headless
        // patch switch the same: on, it would take every later test's
        // window off the whole redraw its readers count on.
        atx.set_force_full_renders(false);
        atx.set_patch_headless_window(alloy::HeadlessPatch::Off);
      }
      let render_tree = RenderTree::new();
      let platform = platform.clone();
      let atx = atx.clone();
      // The swap is sequential: the previous engine was dropped at the end
      // of its spin, each gui plugin's drop releasing what its app opened
      // (capture sessions, voices, the spatial scene, the render tree's
      // textures, the video players), and what those drops could only start
      // (a video worker stopping its codec and releasing the plane's
      // surface, 250 to 700 ms on a TV) is awaited here, bounded, before
      // anything of the next engine exists. Nothing overlaps: a plane open
      // in the new engine finds no plane and none being released
      // (okf/done/engine-swap-sequential-plugin-ownership.md).
      if let Some(previous) = teardown.take() {
        let left = local.run_until(previous.wait(ENGINE_TEARDOWN_DEADLINE)).await;
        if left > 0 {
          log::warn!(
            "[sol] engine teardown: {left} worker(s) still releasing after {} ms; building the next engine anyway",
            ENGINE_TEARDOWN_DEADLINE.as_millis()
          );
        }
      }
      let engine_teardown = flux::gui::Teardown::default();
      teardown = Some(engine_teardown.clone());
      let registered = reclaim_engine_textures(&atx);
      if let Some(before) = texture_baseline {
        if registered > before {
          log::warn!("[sol] reload left {} textures from the previous app alive ({registered} registered)", registered - before);
        }
      }
      texture_baseline = Some(registered);
      let input_state = input_state.clone();

      let draw_platform = platform.clone();
      let draw_atx = atx.clone();
      let builder = FluxEngine::builder()
        .stack_size(JS_STACK_SIZE)
        .user_agent(format!("SolidRT/{VERSION}"))
        // Isolate modules are manifest assets under isolates/ (see
        // okf/done/isolates-and-ports.md), resolved through the assets mount.
        .isolate_resolver(flux::resolve_isolate_from_assets)
        .busy_flag(ui_busy.clone());
      let builder = match &fetch_cache_dir {
        Some(dir) => builder.cache_dir(dir.clone()),
        None => builder,
      };
      #[cfg(feature = "wasm")]
      let builder = match &wasm_engine {
        Some(engine) => builder.wasm_engine(engine.clone()),
        None => builder,
      };
      // The go client's logger also forwards lines to a connected dev server;
      // other builds log locally only.
      #[cfg(feature = "go")]
      let builder =
        builder.logger(counting_errors(errors.clone(), go::dev_logger(outbound_tx.clone(), dev_connected.clone())));
      #[cfg(not(feature = "go"))]
      let builder = builder.logger(counting_errors(errors.clone(), |level, _, msg| match level {
        flux::LogLevel::Debug => log::debug!("{msg}"),
        flux::LogLevel::Log => log::info!("{msg}"),
        flux::LogLevel::Warn => log::warn!("{msg}"),
        flux::LogLevel::Error => log::error!("{msg}"),
      }));
      // flux owns the gui plugin set, its registration order and the frame
      // protocol the draw bridge (`sol:render`) draws through; lattice only
      // supplies the host instances they bind.
      let builder = flux::gui::install(
        builder,
        flux::gui::GuiHost {
          platform: platform.clone(),
          alloy: atx.clone(),
          render_tree,
          alloy_cmd_tx: alloy_cmd_tx.clone(),
          teardown: engine_teardown,
        },
      );
      let draw_stats = stats_snapshot.clone();
      let draw_history = frame_history.clone();
      let draw_installing = dev_installing.clone();
      let draw_badge = dev_badge.clone();
      let draw_muted = user_input_muted.clone();
      // The engine's first frame, reported to the dev server as `ready`
      // (go/connection.rs): it holds the queries it got since the push
      // until then. Only while a server is connected, so an offline app
      // never queues it (the channel is drained by the connection task).
      let ready_tx = outbound_tx.clone();
      let ready_connected = dev_connected.clone();
      let on_first_frame: Box<dyn Fn() + Send + Sync> = Box::new(move || {
        if ready_connected.load(std::sync::atomic::Ordering::Relaxed) {
          let _ = ready_tx.send(serde_json::json!({"type": "ready"}).to_string());
        }
      });
      let builder = builder
        .plugin(move |ctx| {
          plugins::draw::store_state(
            &ctx,
            draw_platform,
            draw_atx,
            input_state,
            draw_stats,
            draw_history,
            draw_installing,
            draw_badge,
            draw_muted,
            Some(on_first_frame),
          )
        })
        .module("sol:render", plugins::draw::SolRenderModule)
        .module("sol:events", plugins::events::SolEventsModule)
        .module("sol:dev", plugins::dev::SolDevModule)
        .module("sol:apps", plugins::apps::SolAppsModule)
        .module("sol:app", plugins::app::SolAppModule)
        .userdata(timeline.clone())
        .userdata(location_slot.clone())
        .userdata(policies_slot.clone())
        .userdata(flux::ProcessArgs(current_args.clone()));
      // Timers join a frame-stepped timeline (see flux virtual time): the
      // frame verb advances them once per frame signal, so a dev-clock pause
      // freezes setTimeout/setInterval too, and a stepped host replays
      // them deterministically. In run mode that is the paced clock's
      // wall-anchored timer reading, NOT the smoothed animation reading rAF
      // gets - deadlines must not lag the wall clock under slow frames (see
      // paced_clock). Seeded with the current reading so a reload does not
      // replay the timeline from zero.
      let builder = {
        let seed = match &paced_clock {
          Some(pc) => pc.timer_now_ms(),
          None => timeline.now_ms(),
        };
        builder.plugin(move |ctx| flux::install_virtual_time(&ctx, seed))
      };
      // Run mode: anchor schedule-time deadlines to a fresh timer-timeline
      // reading, so a timer registered mid-frame measures its delay from
      // registration rather than from the previous advance (which is up to
      // one frame stale and would fire it that much early). A stepped run
      // keeps last-advance anchoring: a deterministic run must not read a
      // live clock.
      let builder = match &paced_clock {
        Some(pc) => {
          let pc = pc.clone();
          builder.plugin(move |ctx| {
            let pc = pc.clone();
            flux::set_virtual_now_source(&ctx, move || pc.timer_live_ms(wall_start.elapsed().as_secs_f64() * 1000.0))
          })
        }
        None => builder,
      };
      // The running app's own surface (exit(), background()), in every
      // build: the production runtime leaves too, it just never has a
      // player to return to. And who answers its scheme, for flux:link's
      // registerProtocolHandler.
      let builder = {
        let exit_policy_exit = exit_policy.clone();
        let exit_policy_background = exit_policy.clone();
        let policies_hold = policies.clone();
        let policies_pacing = policies.clone();
        let policies_budget = policies.clone();
        let policies_reset = policies.clone();
        let own = own_scheme(storage_spec.app_id.as_deref(), display_name.as_deref());
        builder.plugin(move |ctx| {
          plugins::app::install(
            &ctx,
            plugins::app::AppControl::new(plugins::app::AppControlInner {
              exit: Box::new(move || exit_policy_exit.exit()),
              background: Box::new(move || exit_policy_background.background()),
              set_cadence_hold: Box::new(move |policy| {
                let mut policies = policies_hold.lock().expect("runtime policies lock poisoned");
                policies.cadence.set_app(policy).any().then(|| policies.snapshot())
              }),
              reset_cadence_hold: Box::new(move || {
                policies_reset.lock().expect("runtime policies lock poisoned").cadence.reset()
              }),
              set_frame_pacing: Box::new(move |mode| {
                let mut policies = policies_pacing.lock().expect("runtime policies lock poisoned");
                policies.set_frame_pacing_app(mode).any().then(|| policies.snapshot())
              }),
              set_snapshot_raster_budget: Box::new(move |budget| {
                let mut policies = policies_budget.lock().expect("runtime policies lock poisoned");
                policies.set_snapshot_raster_budget_app(budget).any().then(|| policies.snapshot())
              }),
            }),
          );
          flux::link::set_own_scheme(&ctx, own);
        })
      };
      // The runtime's own modules: after the built-ins and the app surface,
      // so a module's init finds the gui state, before the hosts' stepping
      // setup below, so a test or render engine carries them too.
      let builder = modules.lock().expect("modules lock poisoned").install(builder);
      // What the app's project declared it does not use leaves
      // Flux.capabilities, and the module calls behind it refuse.
      let builder = {
        let excluded = app_excluded.clone();
        builder.plugin(move |ctx| {
          for name in &excluded {
            flux::exclude_capability(&ctx, name);
          }
        })
      };
      // The player's app-management surface over the version store; the
      // launch closure feeds the same reload path a dev push uses.
      #[cfg(feature = "go")]
      let builder = {
        let apps_tx = cmd_tx.clone();
        builder.plugin(move |ctx| go::control::install_apps_control(ctx, apps_tx))
      };
      // Install the dev-server control surface and (when enabled) the proxy.
      #[cfg(feature = "go")]
      let builder = match &dev_session {
        Some(dev) => dev.augment_builder(builder),
        None => builder,
      };
      #[cfg(feature = "test")]
      let builder = builder.module("sol:test", plugins::test::SolTestModule);
      // A test engine: the session's log sink, cap and seed, the stepper,
      // and the wall taken out (see test_host.rs).
      #[cfg(feature = "test")]
      let session = test_run.as_ref().map(|run| run.session());
      #[cfg(feature = "test")]
      let builder = match &session {
        Some(session) => session
          .install(builder)
          .userdata(stepper.clone())
          .plugin(|ctx| stepped_engine(&ctx))
          // A test's dialogs are answered by the harness, never shown.
          .plugin(|ctx| flux::dialog::set_answers_only(&ctx))
          // A test reads every permission granted on every machine, until
          // it sets one (`setPermission`).
          .plugin(|ctx| {
            for permission in ore::permission::Permission::ALL {
              flux::permission::set_override(&ctx, *permission, ore::permission::PermissionState::Granted);
            }
          }),
        None => builder,
      };
      // A render engine: the stepper, the wall taken out and Math.random
      // seeded, so two renders of one app write the same frames.
      #[cfg(feature = "go")]
      let builder = match &render {
        Some(host) => {
          let seed = host.seed;
          builder.userdata(stepper.clone()).plugin(move |ctx| {
            stepped_engine(&ctx);
            if let Err(e) = flux::seed_random(&ctx, seed) {
              log::error!("[sol] render: failed to seed Math.random: {e}");
            }
          })
        }
        None => builder,
      };
      let engine = builder.build();
      *current_exec.borrow_mut() = Some(engine.exec_handle());
      // The launch fact is process-level, replayed into every engine (a dev
      // reload runs in the same process and the answer has not changed); the
      // launch link is per run (see next_link). A new run starts with no
      // reported location.
      flux::gui::events::emit_launch(&engine.exec_handle(), launch.restored);
      flux::gui::events::emit_launch_link(&engine.exec_handle(), next_link.clone());
      // The current visibility, so an engine built while the app is hidden
      // starts hidden, and on a display the window's geometry, so the app's
      // first render reads the real window (see window_visible). Native
      // layout takes the same geometry, so the first frame agrees with JS.
      // Not on a stepped run: its hosts wait on alloy's own resize before
      // the first frame (it is also when alloy publishes the run's surface
      // size to the raster thread), and a test sets its own window after
      // the build, which a replayed base size would have the first frame
      // laid out at. Not while hidden either: the size is what core's
      // first frame starts on, and a frame while hidden can block this
      // thread until the return (a whole text atlas upload after an app
      // switch is a blocking GPU call, and the GPU gate is closed while the
      // app is in the background, see alloy's gpu_gate.rs); the size comes
      // with alloy's own resize, as it did before the replay.
      let visible = window_visible_build.get();
      flux::gui::events::forward(&engine.exec_handle(), &AlloyEvent::Visibility { visible }, 0.0);
      if stepped_fps.is_none() && visible {
        let geometry = window_geometry_build.get();
        note_window(&platform, geometry);
        flux::gui::events::forward(&engine.exec_handle(), &geometry.resize_event(), 0.0);
      }
      // The display facts on a display, hidden or not (they start no
      // frame); a stepped run has none, and a test names its own.
      if stepped_fps.is_none() {
        for e in display_facts_build.get().events() {
          flux::gui::events::forward(&engine.exec_handle(), &e, 0.0);
        }
      }
      location_slot.set(None);
      policies_slot.set(None);
      engine_generation.fetch_add(1, Ordering::Relaxed);
      #[cfg(feature = "go")]
      player_active.store(
        matches!(&current_app, AppSource::Text(src) if src.as_str() == player),
        Ordering::Relaxed,
      );
      *query_exec.lock().expect("query exec lock poisoned") = Some(engine.exec_handle());
      // A new app starts clean: every runtime policy at the runtime's
      // default (the cadence hold unheld), the text rendering included. The
      // previous app's choices and the hold it learned were its own. The
      // policies in force go to the new engine's sticky cache here, on
      // every build, so a late reader in core always finds them.
      let snapshot = {
        let mut policies = policies.lock().expect("runtime policies lock poisoned");
        policies.clear_app();
        policies.cadence.reset();
        policies.snapshot()
      };
      platform.set_text_rendering(alloy::rendertree::text::glyphs::TextRendering::default());
      plugins::app::emit_runtime_policies(&engine.exec_handle(), snapshot);
      alloy_cmd_tx.send(alloy::AlloyCommand::EmitInitEvents).ok();
      // The window icon and title follow the app like the sandbox and fonts
      // do: the installed manifest's icon and displayName, or the client's
      // own mark and name for the player (its default_app_id has no store
      // entry). An app's explicit `title` window prop still wins: it applies
      // later, during render. Old manifests without displayName title as
      // their id.
      #[cfg(feature = "go")]
      {
        let app_id = current_app_id.as_deref().unwrap_or(&default_app_id);
        go::icon::apply_app_icon(app_id, &alloy_cmd_tx);
        let title = if app_id == default_app_id {
          "SolidRT".to_string()
        } else {
          go::store::app_display_name(app_id).unwrap_or_else(|| app_id.to_string())
        };
        alloy_cmd_tx.send(alloy::AlloyCommand::SetTitle(title)).ok();
      }
      // Replay the current connection state into this engine so a reload (e.g.
      // a server stop returning to the player) keeps the right indicator.
      #[cfg(feature = "go")]
      if let Some(dev) = &dev_session {
        dev.replay_state(&engine.exec_handle());
      }

      // Test mode drives the engine through its session in place of a plain
      // evaluation: the listing, or one test's result, then the next engine.
      #[cfg(feature = "test")]
      if let (Some(run), Some(session)) = (test_run.as_mut(), session) {
        // A test engine takes wakes from its build: the test's own `wake()`
        // runs once the file's top level has.
        wake::set_gui_engine(engine.exec_handle());
        wake::replay_pending(&engine.exec_handle());
        let code = match &current_app {
          AppSource::Text(source) => flux::ModuleCode::Source(source.clone()),
          AppSource::Bytecode(bytes) => flux::ModuleCode::Bytecode(bytes.clone()),
        };
        let over = local.run_until(run.drive(session, engine, code, |record| println!("{}", record.line()))).await;
        // The engine is gone: a wake's notification waits for the next.
        wake::clear_gui_engine();
        if !run.passed() {
          test_passed.store(false, Ordering::Relaxed);
        }
        if over {
          break;
        }
        continue;
      }

      log::info!("[sol] flux engine start");
      // Until the entry's top level has run, a wake is held for this engine,
      // and its log says so (wake.rs, gui_engine_starting).
      wake::gui_engine_starting(engine.exec_handle());
      let mut next_app: Option<AppSource> = None;
      let mut next_app_id: Option<String> = None;
      let mut next_run_id: Option<String> = None;
      let mut quit = false;
      // A render evaluates the entry as a module whose end it hears of: the
      // driver starts once the top level has run (render_host.rs), and a
      // failed load fails the render; either way the loop quits when the
      // host is done.
      #[cfg(feature = "go")]
      let render_eval = render.as_ref().map(|host| {
        let code = match &current_app {
          AppSource::Text(source) => flux::ModuleCode::Source(source.clone()),
          AppSource::Bytecode(bytes) => flux::ModuleCode::Bytecode(bytes.clone()),
        };
        let started = host.clone();
        let failed = host.clone();
        let quit_on_done = cmd_tx.clone();
        let quit_on_failure = cmd_tx.clone();
        let ready_exec = engine.exec_handle();
        let on_ready = move |ctx: flux::rquickjs::Ctx<'_>, _ns: flux::rquickjs::Object<'_>| {
          wake::gui_engine_ready(&ctx, ready_exec);
          started.start(&ctx, move || drop(quit_on_done.send(EngineCmd::Quit)));
        };
        let on_failed = move |_: flux::rquickjs::Ctx<'_>| {
          *failed.outcome.lock().expect("render outcome lock poisoned") =
            Some(Err("the app failed to load; see the error above".to_string()));
          drop(quit_on_failure.send(EngineCmd::Quit));
        };
        (code, on_ready, on_failed)
      });
      local
        .run_until(async {
          tokio::select! {
            _ = async {
              #[cfg(feature = "go")]
              if let Some((code, on_ready, on_failed)) = render_eval {
                return engine.eval_module_or(flux::ENTRY_MODULE.to_string(), code, on_ready, on_failed).await;
              }
              // The entry's end is where the engine starts taking wakes: a
              // wake (and its scheduled fires) that came before reaches the
              // top-level subscribers then (wake.rs, gui_engine_ready).
              let code = match &current_app {
                AppSource::Text(source) => flux::ModuleCode::Source(source.clone()),
                AppSource::Bytecode(bytes) => flux::ModuleCode::Bytecode(bytes.clone()),
              };
              let ready_exec = engine.exec_handle();
              let on_ready = move |ctx: flux::rquickjs::Ctx<'_>, _ns: flux::rquickjs::Object<'_>| {
                wake::gui_engine_ready(&ctx, ready_exec);
              };
              engine.eval_module_or(flux::ENTRY_MODULE.to_string(), code, on_ready, |_| {}).await
            } => {}
            Some(cmd) = cmd_rx.recv() => {
              match cmd {
                EngineCmd::Reload { code, app_id, args } => {
                  next_app = Some(AppSource::Text(code));
                  next_run_id = app_id.clone();
                  next_app_id = app_id;
                  current_args = args;
                }
                #[cfg(feature = "go")]
                EngineCmd::Stop => {
                  next_app = Some(AppSource::Text(player.to_string()));
                  next_run_id = Some(default_app_id.clone());
                  current_args = Vec::new();
                  // Back to the player: release the stopped app's sandbox
                  // by re-anchoring to the startup default, so the player
                  // can remove the app without the cwd (or the loop-top
                  // guard) holding its data dir alive. Its fonts go with it -
                  // the player runs on the base set alone.
                  current_app_id = Some(default_app_id.clone());
                  release_to_default(&default_app_id);
                  reset_fonts(&platform, base_fonts.clone());
                  app_excluded = Vec::new();
                }
                EngineCmd::Quit => quit = true,
              }
            }
          }
        })
        .await;
      // The engine is gone (it ended, or a reload replaces it): a wake's
      // notification waits for the next build.
      wake::clear_gui_engine();
      if let Some(location) = location_slot.get() {
        last_location = Some((run_id.clone(), location));
      }
      if quit {
        log::info!("[sol] engine loop quit");
        break;
      }
      if let Some(app) = next_app {
        if let Some(app_id) = &next_app_id {
          anchor_app(app_id, &mut current_app_id);
          #[cfg(feature = "go")]
          mount_assets(app_id);
          #[cfg(feature = "go")]
          apply_app_fonts(app_id, &platform, &base_fonts);
          #[cfg(feature = "go")]
          {
            app_excluded = go::store::app_excluded_capabilities(app_id);
          }
        }
        current_app = app;
        run_id = next_run_id;
        next_link = reentry_link(&last_location, &run_id);
        showing_bsod = false;
      } else if stepped_fps.is_some() {
        // Of the stepped hosts only a render gets here (test mode ends its
        // engines in the session block above), and a render has nobody to
        // fix the app for: an engine that ended before the host was done
        // (render() never ran, or the app's work ran out) would otherwise
        // show the BSOD as if it were the app and pass the exit-code gate,
        // so the run fails instead.
        #[cfg(feature = "go")]
        if let Some(host) = &render {
          let mut outcome = host.outcome.lock().expect("render outcome lock poisoned");
          if outcome.is_none() {
            *outcome = Some(Err("the app ended before the render was complete".to_string()));
          }
        }
        log::error!("[sol] the app ended before the render was complete");
        break;
      } else if !showing_bsod {
        // Engine exited on its own (a module/startup error means render() never
        // ran, so nothing kept it alive). Show the BSOD instead of a frozen
        // frame; it stays live until a fixed app reloads.
        current_app = AppSource::Text(bsod.to_string());
        next_link = None;
        showing_bsod = true;
      } else {
        // The BSOD itself exited; wait for a command rather than respinning.
        match local.run_until(cmd_rx.recv()).await {
          Some(EngineCmd::Reload { code, app_id, args }) => {
            if let Some(app_id) = &app_id {
              anchor_app(app_id, &mut current_app_id);
              #[cfg(feature = "go")]
              mount_assets(app_id);
              #[cfg(feature = "go")]
              apply_app_fonts(app_id, &platform, &base_fonts);
              #[cfg(feature = "go")]
              {
                app_excluded = go::store::app_excluded_capabilities(app_id);
              }
            }
            current_app = AppSource::Text(code);
            current_args = args;
            run_id = app_id;
            next_link = reentry_link(&last_location, &run_id);
            showing_bsod = false;
          }
          #[cfg(feature = "go")]
          Some(EngineCmd::Stop) => {
            current_app = AppSource::Text(player.to_string());
            current_args = Vec::new();
            run_id = Some(default_app_id.clone());
            next_link = None;
            showing_bsod = false;
            // Same sandbox, claim and font release as the in-loop Stop arm above.
            current_app_id = Some(default_app_id.clone());
            release_to_default(&default_app_id);
            reset_fonts(&platform, base_fonts.clone());
            app_excluded = Vec::new();
          }
          Some(EngineCmd::Quit) | None => break,
        }
      }
    }
  });
  // No engine for a wake to notify any more, and a background run still
  // going ends before the platform does.
  wake::end_gui_host();
}

/// What every host does first, once per process (a windowless run and a
/// GUI host may share one): the allocator setting, the logger, the panic
/// hook, the crash report, the wake sink (`wake::scheduled_fired`: the fires
/// that wait go to whichever host runs), and the version line on every
/// start.
fn prelude() {
  static ONCE: std::sync::Once = std::sync::Once::new();
  ONCE.call_once(|| {
    forge::process::return_large_allocations();
    alloy::install_logger();
    install_panic_hook();
    forge::process::report_crashes();
    ore::wake::on_fire(wake::scheduled_fired);
  });
  log::info!("[sol] SolidRT version {VERSION}");
}

/// A panic on any runtime thread ends the process. Rust's default only
/// unwinds the panicking thread: a JS-thread panic left the window up, the
/// dev connection answering, and the process alive - a wedge that looks like
/// a hang and holds the binary open. Log through the platform logger first
/// (stderr is lost on Android; logcat is not), then let the default hook print
/// its report, then exit with the conventional panic status.
fn install_panic_hook() {
  let default_hook = std::panic::take_hook();
  std::panic::set_hook(Box::new(move |info| {
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("<unnamed>");
    let location = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
    log::error!("[sol] Panic in thread {name}{location}: {}", info.payload_as_str().unwrap_or("<non-string payload>"));
    default_hook(info);
    // The exit unloads the GL driver: stop the raster thread first (a no-op
    // when it is the one panicking).
    alloy::stop_raster();
    std::process::exit(101);
  }));
}

/// Run the app interactively, on a display. Returns when the app winds down.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start(
  rt: &tokio::runtime::Runtime,
  app_source: Option<AppSource>,
  background: Option<AppSource>,
  launch: Launch,
  display_name: Option<String>,
  size: (u32, u32),
  stats: bool,
  dev_server: Option<String>,
  fonts: manifest::AppFonts,
  excluded_capabilities: Vec<&'static str>,
  storage: storage::StorageSpec,
  args: Vec<String>,
  program: Program,
) {
  let hosts = Hosts { test: None, render: None, errors: None };
  let _ = start_with(
    rt,
    app_source,
    background,
    launch,
    display_name,
    alloy::Mode::Run,
    size,
    stats,
    dev_server,
    fonts,
    excluded_capabilities,
    storage,
    args,
    hosts,
    program,
  );
}

/// Render `app` headless (render_host.rs): `run.frames` frames at `run.fps`
/// written as PNGs, the app started at `launch.link`. Err names what went
/// wrong: the app failed to load or rendered no window, did not come to
/// rest for `--settle`, ended before the run was complete, or logged
/// errors under `strict`; the binary turns it into the process exit code.
#[cfg(feature = "go")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_render(
  rt: &tokio::runtime::Runtime,
  app: AppSource,
  run: RenderRun,
  launch: Launch,
  strict: bool,
  size: (u32, u32),
  stats: bool,
  fonts: manifest::AppFonts,
  excluded_capabilities: Vec<&'static str>,
  storage: storage::StorageSpec,
  args: Vec<String>,
  program: Program,
) -> Result<(), String> {
  let mode = alloy::Mode::Stepped(alloy::SteppedConfig { fps: run.fps });
  let host = render_host::RenderHost::new(run);
  let outcome = host.outcome.clone();
  let hosts = Hosts { test: None, render: Some(host), errors: strict.then(|| Arc::new(ErrorTally::default())) };
  start_with(
    rt,
    Some(app),
    None,
    launch,
    None,
    mode,
    size,
    stats,
    None,
    fonts,
    excluded_capabilities,
    storage,
    args,
    hosts,
    program,
  )?;
  let outcome = outcome.lock().expect("render outcome lock poisoned").take();
  outcome.unwrap_or_else(|| Err("the render ended before it started".to_string()))
}

/// Run `app` as a test file (test_host.rs): headless, stepped by the
/// tests, every test in an engine of its own, one record line on stdout
/// per result. Err when the file failed to load or a test failed.
#[cfg(feature = "test")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_tests(
  rt: &tokio::runtime::Runtime,
  app: AppSource,
  run: TestRun,
  size: (u32, u32),
  fonts: manifest::AppFonts,
  excluded_capabilities: Vec<&'static str>,
  storage: storage::StorageSpec,
  args: Vec<String>,
  program: Program,
) -> Result<(), String> {
  let mode = alloy::Mode::Stepped(alloy::SteppedConfig { fps: stepped::DEFAULT_FPS });
  let launch = Launch::default();
  let hosts = Hosts { test: Some(run), render: None, errors: None };
  start_with(
    rt,
    Some(app),
    None,
    launch,
    None,
    mode,
    size,
    false,
    None,
    fonts,
    excluded_capabilities,
    storage,
    args,
    hosts,
    program,
  )
}

/// The headless hosts a run may carry, and the error tally of `--strict`.
struct Hosts {
  test: Option<TestSetup>,
  render: Option<RenderSetup>,
  errors: Option<Arc<ErrorTally>>,
}

#[allow(clippy::too_many_arguments)]
fn start_with(
  rt: &tokio::runtime::Runtime,
  app_source: Option<AppSource>,
  background: Option<AppSource>,
  launch: Launch,
  display_name: Option<String>,
  mode: alloy::Mode,
  size: (u32, u32),
  stats: bool,
  dev_server: Option<String>,
  fonts: manifest::AppFonts,
  excluded_capabilities: Vec<&'static str>,
  storage: storage::StorageSpec,
  args: Vec<String>,
  hosts: Hosts,
  program: Program,
) -> Result<(), String> {
  prelude();

  let handle = rt.handle().clone();
  // The frame rate of the mode whose time is frame / fps.
  let stepped_fps = match &mode {
    alloy::Mode::Stepped(stepped) => Some(stepped.fps),
    alloy::Mode::Run => None,
  };
  // One platform per process (wake.rs): a windowless run still going ends
  // first. Held until the run returns, after the platform is dropped.
  let _lease = wake::lease(wake::Holder::Gui);
  // SDL's first init, on this (the main) thread, before alloy or forge start
  // anything (okf/design/platform-layering.md).
  let platform =
    ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: APP_ID, headless: mode.is_headless() })
      .expect("Failed to initialize the platform");
  let app = alloy::setup(platform, "SolidRT", ISize::new(size.0 as i64, size.1 as i64), mode);

  let Hosts { test, render, errors } = hosts;
  let test_passed = Arc::new(AtomicBool::new(true));
  let opts = RunOptions {
    app: app_source,
    launch,
    display_name,
    stepped_fps,
    window_size: size,
    first_geometry: app.window_geometry(),
    first_display_facts: app.display_facts(),
    stats,
    dev_server,
    fonts,
    excluded_capabilities,
    storage,
    args,
    errors: errors.clone(),
    test,
    test_passed: test_passed.clone(),
    render,
    background,
    program,
  };
  let resampler = app.resampler();
  let user_input_muted = app.user_input_mute();
  app.run(move |atx, alloy_cmd_tx, event_rx| {
    ui_thread(handle, atx, alloy_cmd_tx, event_rx, resampler, user_input_muted, opts);
  });
  // `--strict`: a render that completed but logged errors fails too, named
  // after its first error (the exit itself stays the binary's, see main.rs).
  if let Some(tally) = errors {
    let count = tally.count.load(Ordering::Relaxed);
    if count > 0 {
      let first = tally.first.lock().expect("error tally lock poisoned").clone().unwrap_or_default();
      let noun = if count == 1 { "error was" } else { "errors were" };
      return Err(format!("{count} {noun} logged during the render; the first: {first}"));
    }
  }
  if !test_passed.load(Ordering::Relaxed) {
    return Err("the test file did not pass".to_string());
  }
  Ok(())
}

/// The window geometry native layout reads (the platform's window size,
/// display scale and safe area): one place for the resize arm and the
/// engine build's replay.
fn note_window(platform: &PlatformContext, geometry: alloy::WindowGeometry) {
  platform.set_window_size(geometry.size.width as f32, geometry.size.height as f32);
  platform.set_display_scale(geometry.display_scale);
  platform.set_safe_area(geometry.safe_area);
}

/// What every stepped engine gets beside the stepper: the window state a
/// host waits on, the wall taken out (performance.now() reads 0, the
/// calendar is the fixed epoch plus frame time), links, shares, haptic
/// feedback, wakes and notifications recorded instead of opened, shown,
/// played, armed or posted, and the clipboard the engine's own instead of
/// the OS's. Registered after `flux::gui::install`, so the
/// clipboard session the gui seam stores is there.
#[cfg(any(feature = "go", feature = "test"))]
fn stepped_engine(ctx: &flux::rquickjs::Ctx<'_>) {
  ctx.store_userdata(stepped::WindowReady::default()).expect("store window ready");
  flux::link::set_record_only(ctx);
  flux::share::set_record_only(ctx);
  flux::haptics::set_record_only(ctx);
  flux::wake::set_record_only(ctx);
  flux::notify::set_record_only(ctx);
  flux::clipboard::set_record_only(ctx);
  if let Err(e) = flux::freeze_wall(ctx, stepped::EPOCH_MS) {
    log::error!("[sol] stepped engine: failed to freeze the wall clock: {e}");
  }
}

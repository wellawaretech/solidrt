//! The program over the runtime: the desktop command line and the Android
//! entry that `start` the app with, and `Program`, what a program brings:
//! its `Modules` beside the built-in ones, its `Fonts` and the screens the
//! runtime embeds. The stock program (the `runtime` crate) is one call into here
//! with no modules; a custom runtime (a cargo project over lattice, see
//! docs/runtime "A custom runtime") is the same call with its own, and on
//! Android the `android_entry!` line in its cdylib.

use flux::rquickjs::module::ModuleDef;
use flux::FluxEngineBuilder;

/// The window a run opens when nothing sizes it: not `--size`, not the
/// manifest's `windowSize` (a packed app's, or the `--assets` folder's).
/// In logical points, like both.
const DEFAULT_WINDOW_SIZE: (u32, u32) = (1280, 720);

/// The scheme every module a runtime adds registers under: `runtime:physics`,
/// or `runtime:acme/physics` with a scope, so two crates do not both claim
/// one name. `flux:` and `sol:` are the platform's, so an import says who
/// ships the module and a built-in SolidRT adds later cannot collide with it.
pub const RUNTIME_SCHEME: &str = "runtime:";

/// The modules a runtime adds beside the built-ins: what a custom runtime
/// registers in its `main`, each under a `runtime:*` name. Each is
/// registered on every engine the runtime builds (a reload builds a new
/// one) and listed in `Flux.capabilities` by its full name, so an app checks
/// `Flux.capabilities.includes("runtime:physics")` and cannot mistake it for
/// a built-in, and the dev client reports it beside flux's own. The stock
/// binaries pass `Modules::new()`.
#[derive(Default)]
pub struct Modules {
  installs: Vec<Box<dyn Fn(FluxEngineBuilder) -> FluxEngineBuilder + Send>>,
  capabilities: Vec<&'static str>,
}

impl Modules {
  pub fn new() -> Self {
    Self::default()
  }

  /// Register `def` as the module `name`: a `runtime:*` name whose rest is
  /// lowercase letters, digits, `-`, `_` and `.`, with at most one `/`
  /// between a scope and the name. Any other name, a `flux:*` or `sol:*`
  /// one included, and a name registered twice are programming errors and
  /// panic here. `def` is cloned per engine.
  pub fn add<D: ModuleDef + Clone + Send + 'static>(mut self, name: &'static str, def: D) -> Self {
    let Some(rest) = name.strip_prefix(RUNTIME_SCHEME) else {
      panic!("A runtime module registers under a runtime:* name (runtime:physics, runtime:acme/physics), not {name}");
    };
    if !well_formed_module_name(rest) {
      panic!("A runtime module name is lowercase letters, digits, '-', '_' and '.', with at most one '/' between scope and name, not {name}");
    }
    if self.capabilities.contains(&name) {
      panic!("The module {name} is registered twice");
    }
    self.capabilities.push(name);
    self.installs.push(Box::new(move |builder| {
      builder.module(name, def.clone()).plugin(move |ctx| flux::add_capability(&ctx, name))
    }));
    self
  }

  /// The primitive under `add`: anything applied to every engine's builder
  /// (a plugin seeding state, a userdata value a module reads).
  pub fn engine(mut self, f: impl Fn(FluxEngineBuilder) -> FluxEngineBuilder + Send + 'static) -> Self {
    self.installs.push(Box::new(f));
    self
  }

  /// The module names `add` registered, for the dev client's report.
  #[cfg_attr(not(feature = "go"), allow(dead_code))]
  pub(crate) fn capabilities(&self) -> Vec<&'static str> {
    self.capabilities.clone()
  }

  pub(crate) fn install(&self, builder: FluxEngineBuilder) -> FluxEngineBuilder {
    self.installs.iter().fold(builder, |builder, install| install(builder))
  }
}

/// Whether `rest`, a module name without its scheme, has the shape `add`
/// requires: `name` or `scope/name`, each of lowercase letters, digits, `-`,
/// `_` and `.`, and neither empty.
pub(crate) fn well_formed_module_name(rest: &str) -> bool {
  let parts: Vec<&str> = rest.split('/').collect();
  parts.len() <= 2
    && parts.iter().all(|part| {
      !part.is_empty()
        && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
    })
}

/// What a program hands the runtime: its modules, its fonts and the two
/// screens the runtime embeds, as bundles `sol bundle` made from apps/player. The
/// screens are made by the JavaScript side, so a program embeds them with
/// `include_str!` from the `@solidrt/cli` package in its node_modules
/// (`player/index.sol.js`, `player/bsod.sol.js`): bundled there by `make
/// player-bundle` in the checkout, shipped in the package at the same
/// version as the lattice tag a custom runtime depends on.
pub struct Program {
  pub modules: Modules,
  /// The fonts every app on this runtime starts from (the three Notos in
  /// the stock program): an app's own fonts layer over them, in the player
  /// and in a pack alike, so a pack ships only what the app binds itself.
  pub fonts: crate::Fonts,
  /// The screen shown when an app fails to start; every build.
  pub bsod: &'static str,
  /// The dev client's home, booted when no app source is given; the
  /// production runtime has none.
  #[cfg(feature = "go")]
  pub player: &'static str,
}

/// The Android entries of a runtime's cdylib: expands to the `SDL_main` the
/// SDL shell calls, over `android_main` with the given program, and to the
/// windowless entry `SolidRTWindowless.nativeRun` calls, over
/// `android_windowless` with the same program. Nothing on other targets,
/// so a custom runtime's lib.rs carries the line unconditionally. lattice
/// itself defines neither: a dependency's `#[no_mangle]` symbols are
/// exported from a cdylib too, so the entries that need the program are
/// the program crate's.
#[macro_export]
macro_rules! android_entry {
  ($program:expr) => {
    #[cfg(target_os = "android")]
    #[no_mangle]
    pub extern "C" fn SDL_main(argc: i32, argv: *mut *mut i8) -> i32 {
      $crate::android_main(argc, argv, $program)
    }

    #[cfg(target_os = "android")]
    #[no_mangle]
    pub extern "C" fn Java_com_solidrt_app_SolidRTWindowless_nativeRun(
      env: *mut ::core::ffi::c_void,
      _class: *mut ::core::ffi::c_void,
      context: *mut ::core::ffi::c_void,
      helpers: *mut ::core::ffi::c_void,
      reason: *mut ::core::ffi::c_void,
      keys: *mut ::core::ffi::c_void,
      values: *mut ::core::ffi::c_void,
      deadline_ms: i64,
    ) -> i32 {
      $crate::android_windowless(env, context, helpers, reason, keys, values, deadline_ms, $program)
    }
  };
}

/// The Android entry, what a cdylib's `SDL_main` runs (see `android_entry!`):
/// the go dev client boots the player (no app source) and auto-dials a dev
/// server when the launch intent carries one.
#[cfg(all(target_os = "android", feature = "go"))]
pub fn android_main(argc: i32, argv: *mut *mut i8, program: Program) -> i32 {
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
    DEFAULT_WINDOW_SIZE,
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
#[cfg(all(target_os = "android", not(feature = "go")))]
const PACKED_PAYLOAD_ASSET: &str = "app.solapp";

/// The Android entry, what a cdylib's `SDL_main` runs (see `android_entry!`):
/// the production runtime boots the .solapp packed into the APK (`sol pack
/// --apk`), read in place at its offset inside the APK - no dev server, no
/// player, no extraction. A runner APK without a payload is a packaging
/// error, so there is no fallback screen; the failure line lands in logcat
/// via SDL's stderr redirect when it does at all - primarily this exit code
/// is for the packager's bring-up.
#[cfg(all(target_os = "android", not(feature = "go")))]
pub fn android_main(argc: i32, argv: *mut *mut i8, program: Program) -> i32 {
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
    DEFAULT_WINDOW_SIZE,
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
#[cfg(all(target_os = "android", not(feature = "go")))]
#[allow(clippy::too_many_arguments)]
pub fn android_windowless(
  env: *mut core::ffi::c_void,
  context: *mut core::ffi::c_void,
  helpers: *mut core::ffi::c_void,
  reason: *mut core::ffi::c_void,
  keys: *mut core::ffi::c_void,
  values: *mut core::ffi::c_void,
  deadline_ms: i64,
  program: Program,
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
  crate::storage::open_schedule();
  let Some(wake) = crate::wake::wake_for_run(reason.clone(), data) else {
    // The receiver's deliver answered this trigger already; reached only
    // when a run took the fires in between.
    log::info!("[sol] wake \"{reason}\" has nothing to run");
    return NO_BACKGROUND_EXIT;
  };
  let Some(entry) = payload.background else {
    log::info!("[sol] no background entry in this app; nothing to run for wake \"{}\"", wake.reason);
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
#[cfg(all(target_os = "android", feature = "go"))]
#[allow(clippy::too_many_arguments)]
pub fn android_windowless(
  env: *mut core::ffi::c_void,
  context: *mut core::ffi::c_void,
  helpers: *mut core::ffi::c_void,
  reason: *mut core::ffi::c_void,
  _keys: *mut core::ffi::c_void,
  _values: *mut core::ffi::c_void,
  _deadline_ms: i64,
  _program: Program,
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
#[cfg(target_os = "android")]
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
#[cfg(target_os = "android")]
fn launch_arg(args: &[String]) -> crate::Launch {
  let restored = args.iter().any(|arg| arg == "--restored");
  let mut link = None;
  let mut wake = WindowlessFlags::new();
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
#[cfg(all(target_os = "android", feature = "go"))]
fn dev_server_arg(args: &[String]) -> Option<String> {
  let mut it = args.iter();
  while let Some(arg) = it.next() {
    if arg == "--dev-server" {
      return it.next().cloned();
    }
  }
  None
}

// Flag mistakes are usage errors: report and exit instead of panicking with a
// backtrace note. Exit code 2 matches the "no app to run" path below.
fn usage(msg: &str) -> ! {
  eprintln!("{msg}");
  std::process::exit(USAGE_EXIT);
}

/// The exit code of a usage mistake, and of a windowless run with nothing
/// to run (no app, no background entry).
const USAGE_EXIT: i32 = 2;
/// The exit code of a windowless start with no background entry to run.
#[cfg(target_os = "android")]
const NO_BACKGROUND_EXIT: i32 = USAGE_EXIT;
/// What a windowless start without a background entry says.
const NO_BACKGROUND_MESSAGE: &str = "This app has no background entry (solidrt.background)";
/// The reason a wake from the command line carries when `--wake` names
/// none.
pub(crate) const COMMAND_LINE_WAKE: &str = "command-line";

/// `--windowless` and its flags: run the app's background entry with no
/// window (windowless_host.rs) for one wake: `--wake <reason>`,
/// `--wake-data <key>=<value>` (repeatable), `--deadline <seconds>`.
pub(crate) struct WindowlessFlags {
  pub on: bool,
  pub reason: Option<String>,
  pub data: Vec<(String, String)>,
  pub deadline: std::time::Duration,
}

impl WindowlessFlags {
  pub(crate) fn new() -> Self {
    WindowlessFlags { on: false, reason: None, data: Vec::new(), deadline: crate::windowless_host::DEFAULT_DEADLINE }
  }

  /// Take `arg` (and its value from `args`) when it is one of the
  /// windowless flags: Ok(true); Ok(false) for any other argument; Err with
  /// the usage message for a flag without a valid value.
  pub(crate) fn take(&mut self, arg: &str, args: &mut impl Iterator<Item = String>) -> Result<bool, String> {
    match arg {
      "--windowless" => self.on = true,
      "--wake" => {
        let reason = args.next().ok_or("--wake requires a reason")?;
        crate::wake::check_reason(&reason).map_err(|e| format!("--wake: {e}"))?;
        self.reason = Some(reason);
      }
      "--wake-data" => {
        let pair = args.next().ok_or("--wake-data requires a key=value pair")?;
        let (key, value) = pair.split_once('=').ok_or("--wake-data must be in key=value format")?;
        self.data.push((key.to_string(), value.to_string()));
      }
      "--deadline" => {
        let seconds = args
          .next()
          .ok_or("--deadline requires a value")?
          .parse()
          .ok()
          .filter(|d: &f64| d.is_finite() && *d > 0.0)
          .ok_or("--deadline value must be a positive number of seconds")?;
        self.deadline = std::time::Duration::from_secs_f64(seconds);
      }
      _ => return Ok(false),
    }
    Ok(true)
  }

  /// The wake the flags name: `--wake`'s reason (the command line's own
  /// when it names none) and the `--wake-data` pairs in order.
  pub(crate) fn wake(&self) -> crate::wake::Wake {
    crate::wake::Wake::plain(self.reason.clone().unwrap_or_else(|| COMMAND_LINE_WAKE.to_string()), self.data.clone())
  }
}

/// What `--windowless` runs with (see `run_windowless`).
struct WindowlessArgs {
  entry: crate::AppSource,
  flags: WindowlessFlags,
  excluded_capabilities: Vec<&'static str>,
  storage: crate::storage::StorageSpec,
  app_args: Vec<String>,
  program: Program,
}

// `--windowless`: run the background entry for one wake and exit with the
// outcome (WindowlessOutcome::exit_code), hard, here in the binary, for the
// reason `run_render` gives.
fn run_windowless(args: WindowlessArgs) -> ! {
  let wake = args.flags.wake();
  let run = crate::windowless_host::WindowlessRun {
    entry: args.entry,
    wake,
    deadline: args.flags.deadline,
    excluded_capabilities: args.excluded_capabilities,
    args: args.app_args,
    own_platform: true,
  };
  crate::prelude();
  let outcome = crate::windowless_host::run(run, args.storage, args.program);
  std::process::exit(outcome.exit_code())
}

/// The stock program: the desktop command line (a source path, a .solapp,
/// `--render`, `--test` and their flags), or the packed payload this binary
/// carries. What the stock binaries (the `runtime` crate) call with no
/// modules, and a custom runtime's `main` with its own. It runs behind the
/// platform's app entry (`ore::app_entry`): at once on a desktop, and on
/// iOS, where the same command line applies (the dev client takes its
/// `--dev-server` from the launch arguments), once UIKit has launched the
/// app.
pub fn main(program: Program) {
  let code = ore::app_entry::run(move || {
    command_line(program);
    0
  });
  if code != 0 {
    std::process::exit(code);
  }
}

// The command line `main` runs.
fn command_line(program: Program) {
  // A distribution owns its entire command line (fluxrt parity): when this
  // binary carries a packed payload - embedded trailer or adjacent folder -
  // everything after the executable is the app's argument vector, and none of
  // the runner flags below apply. Those are dev tooling for the source-path
  // shape.
  #[cfg(not(feature = "go"))]
  if let Some(payload) =
    std::env::current_exe().ok().and_then(crate::payload::load_path).or_else(crate::payload::load_adjacent_folder)
  {
    // `--windowless` as the first argument: the packed app's background
    // entry for one wake (its flags right after it, the rest the app's
    // argument vector), with no window.
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("--windowless") {
      let mut flags = WindowlessFlags::new();
      let mut app_args = Vec::new();
      while let Some(arg) = args.next() {
        if !flags.take(&arg, &mut args).unwrap_or_else(|e| usage(&e)) {
          app_args.push(arg);
          app_args.extend(args.by_ref());
        }
      }
      let entry = payload.background.unwrap_or_else(|| usage(NO_BACKGROUND_MESSAGE));
      forge::fs::set_assets_base(Some(payload.base));
      let storage = crate::storage::StorageSpec { data_root: None, client: None, app_id: Some(payload.app_id) };
      run_windowless(WindowlessArgs {
        entry,
        flags,
        excluded_capabilities: payload.excluded_capabilities,
        storage,
        app_args,
        program,
      });
    }
    // Before crate::start: alloy's window setup runs inside it, and the GL
    // libraries must be loaded by then.
    crate::gl_libs::provision(&payload.app_id, &payload.gl_libs);
    forge::fs::set_assets_base(Some(payload.base));
    let mut app_args: Vec<String> = args.collect();
    // A link of the app's own scheme as the first argument is how the OS
    // hands a registered scheme to its handler (`"<exe>" "%1"`, `%u`): the
    // launch link, not an app argument. An instance already running takes
    // it instead, and this process ends without a window (ore::link's
    // hand-off, at the endpoint in the app's client dir).
    let link = match app_args.first() {
      Some(arg) if ore::link::own_link(&payload.app_id, arg) => Some(app_args.remove(0)),
      _ => None,
    };
    if let Some(link) = &link {
      let handed_off =
        crate::storage::pref_dir(&payload.app_id).is_some_and(|dir| ore::link::hand_off(&payload.app_id, &dir, link));
      if handed_off {
        return;
      }
    }
    let launch = crate::Launch { link, ..Default::default() };
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("Failed to build Tokio runtime");
    let storage = crate::storage::StorageSpec { data_root: None, client: None, app_id: Some(payload.app_id) };
    crate::start(
      &rt,
      Some(payload.app),
      payload.background,
      launch,
      payload.display_name,
      payload.window_size.unwrap_or(DEFAULT_WINDOW_SIZE),
      false,
      None,
      payload.fonts,
      payload.excluded_capabilities,
      storage,
      app_args,
      program,
    );
    return;
  }

  let mut args = std::env::args().skip(1);
  // `--render`: write frames headless instead of running on a display
  // (lattice render host), with `--fps`, `--duration`, `--size`, `--out`,
  // `--script`, `--seed` for the run; `--settle` runs the app to rest
  // before the first frame; `--strict` fails the render on any error
  // logged (lattice ErrorTally). What `sol render` starts.
  let mut render = false;
  let mut script_path: Option<String> = None;
  let mut fps: u32 = 60;
  let mut duration: f64 = 1.0;
  let mut settle = false;
  let mut strict = false;
  let mut size: Option<(u32, u32)> = None;
  let mut stats = false;
  let mut out: Option<String> = None;
  let mut dev_server: Option<String> = None;
  let mut data_root: Option<String> = None;
  let mut client: Option<u32> = None;
  let mut assets: Option<String> = None;
  // `--link <link>`: the link the app is started with (env.launchLink), the
  // way an OS-routed link reaches a packaged app; `sol render --link` renders
  // a screen a link names.
  let mut link: Option<String> = None;
  // `--test`: run the source as a test file (lattice test mode), with
  // `--filter <text>` for the run and `--failures <dir>` for the snapshots
  // of failed tests. What `sol test` starts for a file that needs the app
  // runtime. `--seed <n>`: the Math.random sequence of a test or a render.
  let mut test = false;
  let mut filter: Option<String> = None;
  let mut seed: Option<u64> = None;
  let mut failures: Option<String> = None;
  let mut source_path: Option<String> = None;
  let mut app_args: Vec<String> = Vec::new();
  // `--windowless`: run the app's background entry with no window (a `.js`
  // path is the entry itself, a .solapp gives its `background`), for one
  // wake; see WindowlessFlags.
  let mut windowless = WindowlessFlags::new();
  while let Some(arg) = args.next() {
    if windowless.take(&arg, &mut args).unwrap_or_else(|e| usage(&e)) {
      continue;
    }
    if arg == "--fonts" {
      // The aliases of the program's font set, one per line: what the
      // runtime build (runtime.mk) lists beside the staged binaries for sol
      // to check an app's `solidrt.fonts` against and to report at pack.
      for alias in program.fonts.aliases() {
        println!("{alias}");
      }
      std::process::exit(0);
    } else if arg == "--engine" {
      // The engine's bytecode fingerprint (flux::engine_fingerprint): what
      // the runtime build lists beside the binaries (engine.txt) for sol
      // pack to check its compiler's bytecode against before packing it.
      match flux::engine_fingerprint() {
        Ok(fingerprint) => println!("{fingerprint}"),
        Err(e) => {
          eprintln!("{e}");
          std::process::exit(1);
        }
      }
      std::process::exit(0);
    } else if arg == "--render" {
      render = true;
    } else if arg == "--data-root" {
      data_root = Some(args.next().unwrap_or_else(|| usage("--data-root requires a directory path")));
    } else if arg == "--client" {
      client = Some(
        args
          .next()
          .unwrap_or_else(|| usage("--client requires a number"))
          .parse()
          .unwrap_or_else(|_| usage("--client value must be a non-negative integer")),
      );
    } else if arg == "--assets" {
      assets = Some(args.next().unwrap_or_else(|| usage("--assets requires a directory path")));
    } else if arg == "--script" {
      script_path = Some(args.next().unwrap_or_else(|| usage("--script requires a file path")));
    } else if arg == "--link" {
      link = Some(args.next().unwrap_or_else(|| usage("--link requires a link")));
    } else if arg == "--test" {
      test = true;
    } else if arg == "--filter" {
      filter = Some(args.next().unwrap_or_else(|| usage("--filter requires a text")));
    } else if arg == "--failures" {
      failures = Some(args.next().unwrap_or_else(|| usage("--failures requires a directory path")));
    } else if arg == "--seed" {
      seed = Some(
        args
          .next()
          .unwrap_or_else(|| usage("--seed requires a number"))
          .parse()
          .unwrap_or_else(|_| usage("--seed value must be a non-negative integer")),
      );
    } else if arg == "--stats" {
      stats = true;
    } else if arg == "--strict" {
      strict = true;
    } else if arg == "--settle" {
      settle = true;
    } else if arg == "--out" {
      out = Some(args.next().unwrap_or_else(|| usage("--out requires a directory or path prefix")));
    } else if arg == "--dev-server" {
      dev_server = Some(args.next().unwrap_or_else(|| usage("--dev-server requires a value")));
    } else if arg == "--fps" {
      fps = args
        .next()
        .unwrap_or_else(|| usage("--fps requires a value"))
        .parse()
        .ok()
        .filter(|&n| n > 0)
        .unwrap_or_else(|| usage("--fps value must be a positive integer"));
    } else if arg == "--duration" {
      duration = args
        .next()
        .unwrap_or_else(|| usage("--duration requires a value"))
        .parse()
        .ok()
        .filter(|d: &f64| d.is_finite() && *d > 0.0)
        .unwrap_or_else(|| usage("--duration value must be a positive number of seconds"));
    } else if arg == "--size" {
      let val = args.next().unwrap_or_else(|| usage("--size requires a value"));
      let (w, h) = val.split_once('x').unwrap_or_else(|| usage("--size must be in WxH format, e.g. 1920x1080"));
      size = Some((
        w.parse().unwrap_or_else(|_| usage("--size width must be a positive integer")),
        h.parse().unwrap_or_else(|_| usage("--size height must be a positive integer")),
      ));
    } else {
      // The first non-flag argument is the source path; everything after it
      // is the app's argument vector, verbatim, so a stray runner flag can
      // neither select the app nor leak into its arguments.
      source_path = Some(arg);
      app_args.extend(args);
      break;
    }
  }
  let path_app = |path: String| {
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("Failed to read '{path}': {e}"));
    crate::AppSource::Text(src)
  };
  // A source path ending in the pack magic is a .solapp (the extension is a
  // convention, the magic is the contract): identity, fonts and assets come
  // from the file, and the flags above still apply, so `sol console` runs a
  // packed app under the dev runner's controls. Anything else is JS source on
  // the bare runtime: the program's fonts, no identity.
  //
  // The manifest's windowSize (a .solapp's, or the `--assets` folder's
  // below), which the interactive window opens at when no `--size` was
  // typed; the test and render hosts keep their own size.
  let mut manifest_size: Option<(u32, u32)> = None;
  // The build capabilities the app's project declared it does not use, from
  // the same manifest as its fonts.
  let mut excluded_capabilities: Vec<&'static str> = Vec::new();
  // The app's background entry: a .solapp's `background`, or the
  // `--assets` manifest's below. `packed` says the source was a .solapp,
  // whose background entry (not the app) a windowless run takes.
  let mut background: Option<crate::AppSource> = None;
  #[cfg_attr(feature = "go", allow(unused_mut))]
  let mut packed = false;
  #[cfg(not(feature = "go"))]
  let (app, mut fonts, mut app_id): (_, crate::manifest::AppFonts, Option<String>) =
    match source_path.as_deref().and_then(|p| crate::payload::load_path(std::path::PathBuf::from(p))) {
      Some(payload) => {
        if !windowless.on {
          crate::gl_libs::provision(&payload.app_id, &payload.gl_libs);
        }
        forge::fs::set_assets_base(Some(payload.base));
        manifest_size = payload.window_size;
        excluded_capabilities = payload.excluded_capabilities;
        background = payload.background;
        packed = true;
        (Some(payload.app), payload.fonts, Some(payload.app_id))
      }
      None => {
        if let Some(p) = source_path.as_deref().filter(|p| p.ends_with(".solapp")) {
          usage(&format!("'{p}' is not a SolidRT app pack (no valid payload at its end)"));
        }
        (source_path.map(path_app), crate::manifest::AppFonts::default(), None)
      }
    };
  // The runtime has no built-in screen to fall back to (the player is
  // go-only); without an app there is nothing to run.
  #[cfg(not(feature = "go"))]
  if app.is_none() {
    eprintln!("No app to run: expected a packed payload, an app folder, or a .solapp or source path argument");
    std::process::exit(2);
  }
  #[cfg(feature = "go")]
  let (app, mut fonts, mut app_id): (_, crate::manifest::AppFonts, Option<String>) =
    (source_path.map(path_app), crate::manifest::AppFonts::default(), None);
  // `--assets <dir>`: mount a directory holding an assets/ tree so
  // `assets/...` resolves through it instead of the data-sandbox cwd - what a
  // packed app or a go-installed version gets from its payload. `sol render`
  // passes the dir it stages the build into.
  let mut display_name = None;
  if let Some(dir) = assets {
    let dir = std::path::absolute(&dir).unwrap_or_else(|e| usage(&format!("--assets path '{dir}' is unusable: {e}")));
    if !dir.is_dir() {
      usage(&format!("--assets path '{}' is not a directory", dir.display()));
    }
    // A manifest in the mount (the staged dir `sol render` builds has the
    // installed-version shape) is the app's identity and font bindings, as
    // a version-store boot reads them: the app runs in its own sandbox with
    // its fonts registered over the program's set.
    if let Some(manifest) = crate::manifest::Manifest::load(&dir) {
      // A pack folder's background entry, read from the folder.
      if background.is_none() {
        background = manifest.load_background(&dir);
      }
      fonts = manifest.load_fonts(&dir);
      excluded_capabilities = manifest.excluded_capabilities();
      manifest_size = manifest.window_size();
      app_id = app_id.or(Some(manifest.app_id));
      display_name = manifest.display_name;
    }
    forge::fs::set_assets_base(Some(forge::fs::AssetsBase::Dir(dir)));
  }
  let storage = crate::storage::StorageSpec { data_root: data_root.map(Into::into), client, app_id };
  if windowless.on {
    // A .solapp runs its background entry; a script path is the entry
    // itself (`sol bundle --flux src/background.ts`); else the `--assets`
    // pack folder's.
    let entry = if packed { background } else { app.or(background) };
    let entry = entry.unwrap_or_else(|| usage(NO_BACKGROUND_MESSAGE));
    run_windowless(WindowlessArgs { entry, flags: windowless, excluded_capabilities, storage, app_args, program });
  }
  if test {
    let size = size.unwrap_or(DEFAULT_WINDOW_SIZE);
    run_tests(TestArgs { app, filter, seed, failures, size, fonts, excluded_capabilities, storage, app_args, program });
  }
  let launch = crate::Launch { link, ..Default::default() };
  if render {
    run_render(RenderArgs {
      app,
      fps,
      duration,
      out,
      script_path,
      settle,
      strict,
      seed,
      launch,
      size: size.unwrap_or(DEFAULT_WINDOW_SIZE),
      stats,
      fonts,
      excluded_capabilities,
      storage,
      app_args,
      program,
    });
  }
  let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("Failed to build Tokio runtime");
  let size = size.or(manifest_size).unwrap_or(DEFAULT_WINDOW_SIZE);
  crate::start(
    &rt,
    app,
    background,
    launch,
    display_name,
    size,
    stats,
    dev_server,
    fonts,
    excluded_capabilities,
    storage,
    app_args,
    program,
  );
}

/// What `--test` runs with (see `run_tests`).
#[cfg_attr(not(feature = "test"), allow(dead_code))]
struct TestArgs {
  app: Option<crate::AppSource>,
  filter: Option<String>,
  seed: Option<u64>,
  failures: Option<String>,
  size: (u32, u32),
  fonts: crate::manifest::AppFonts,
  excluded_capabilities: Vec<&'static str>,
  storage: crate::storage::StorageSpec,
  app_args: Vec<String>,
  program: Program,
}

/// What `--render` runs with (see `run_render`).
#[cfg_attr(not(feature = "go"), allow(dead_code))]
struct RenderArgs {
  app: Option<crate::AppSource>,
  fps: u32,
  duration: f64,
  out: Option<String>,
  script_path: Option<String>,
  settle: bool,
  strict: bool,
  seed: Option<u64>,
  launch: crate::Launch,
  size: (u32, u32),
  stats: bool,
  fonts: crate::manifest::AppFonts,
  excluded_capabilities: Vec<&'static str>,
  storage: crate::storage::StorageSpec,
  app_args: Vec<String>,
  program: Program,
}

// `--render`: render the app headless and exit with the outcome. It exits
// hard, here in the binary: headless callers gate on the exit code (sol
// render verification), so an incomplete render must read nonzero - and a
// plain return would run the runtime's drop, which can block on a lingering
// blocking task and hang the render at the finish line.
#[cfg(feature = "go")]
fn run_render(args: RenderArgs) -> ! {
  let app = args.app.unwrap_or_else(|| usage("--render requires a source path"));
  let run = crate::RenderRun {
    fps: args.fps,
    // Round to the nearest whole frame; any positive duration renders at
    // least one.
    frames: (args.duration * args.fps as f64).round().max(1.0) as u64,
    output_prefix: args.out.map(frame_prefix).unwrap_or_else(|| "frame".to_string()),
    script: args.script_path.map(load_script).unwrap_or_default(),
    settle: args.settle,
    seed: args.seed.unwrap_or(flux::DEFAULT_SEED),
  };
  let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("Failed to build Tokio runtime");
  let outcome = crate::start_render(
    &rt,
    app,
    run,
    args.launch,
    args.strict,
    args.size,
    args.stats,
    args.fonts,
    args.excluded_capabilities,
    args.storage,
    args.app_args,
    args.program,
  );
  match outcome {
    Ok(()) => std::process::exit(0),
    Err(e) => {
      log::error!("[sol] {e}");
      std::process::exit(1);
    }
  }
}

#[cfg(not(feature = "go"))]
fn run_render(_args: RenderArgs) -> ! {
  usage("--render requires the dev client (solidrt-go)")
}

// `--test`: run the source as a test file and exit with its outcome, hard,
// here in the binary, for the reason `run_render` gives.
#[cfg(feature = "test")]
fn run_tests(args: TestArgs) -> ! {
  let app = args.app.unwrap_or_else(|| usage("--test requires a test bundle path"));
  let mut options = flux::test::RunOptions { filter: args.filter, ..Default::default() };
  if let Some(seed) = args.seed {
    options.seed = seed;
  }
  // Absolute, like `--out`: the runtime chdirs into the data sandbox.
  let failures = args.failures.map(|dir| {
    std::path::absolute(&dir).unwrap_or_else(|e| usage(&format!("--failures path '{dir}' is unusable: {e}")))
  });
  let run = crate::TestRun { options, failures };
  let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("Failed to build Tokio runtime");
  let passed = crate::start_tests(
    &rt,
    app,
    run,
    args.size,
    args.fonts,
    args.excluded_capabilities,
    args.storage,
    args.app_args,
    args.program,
  )
  .is_ok();
  std::process::exit(if passed { 0 } else { 1 })
}

#[cfg(not(feature = "test"))]
fn run_tests(_args: TestArgs) -> ! {
  usage("--test requires a client built with the test feature (make client)")
}

// `--out` names where the frames land: an existing directory (frames appear
// inside it as frame-NNNNNN.png) or a path prefix (<out>-NNNNNN.png).
#[cfg(feature = "go")]
// Absolutized here because the runtime chdirs into the app's data sandbox
// before frames are written; a relative value therefore means relative to the
// invoking directory, as a caller expects.
fn frame_prefix(out: String) -> String {
  let path = std::path::PathBuf::from(out);
  let path = if path.is_dir() { path.join("frame") } else { path };
  let abs = std::path::absolute(&path).unwrap_or_else(|e| panic!("--out path '{}' is unusable: {e}", path.display()));
  abs.to_string_lossy().into_owned()
}

// Parses a `--script` file (see `sol render --script`, written by `sol run
// --capture`) into a ScriptPlayer. One JSON object per line (JSON Lines), not
// a single JSON array -- matches dev-server.ts's streaming capture writer.
// Only the dev client renders, so only it replays a script.
#[cfg(feature = "go")]
fn load_script(path: String) -> alloy::ScriptPlayer {
  #[derive(serde::Deserialize)]
  struct ScriptStep {
    after: u64, // milliseconds
    #[serde(rename = "type")]
    kind: String,
    key: String,
  }

  let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("Failed to read '{path}': {e}"));
  let mut at = 0.0;
  let actions = text
    .lines()
    .filter(|line| !line.trim().is_empty())
    .map(|line| {
      let step: ScriptStep = serde_json::from_str(line).unwrap_or_else(|e| panic!("Failed to parse '{path}': {e}"));
      at += step.after as f64 / 1000.0;
      // `key` is a W3C KeyboardEvent.key value ("Enter", "ArrowLeft", "a") and
      // replays verbatim; there is no key-name registry to validate against.
      let down = match step.kind.as_str() {
        "keydown" => true,
        "keyup" => false,
        other => panic!("Unknown script step type '{other}' in '{path}'"),
      };
      alloy::ScriptedAction { at, event: alloy::ScriptEvent { down, key: step.key } }
    })
    .collect();
  alloy::ScriptPlayer::new(actions)
}

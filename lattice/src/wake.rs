//! One process, one platform, two hosts: who holds `ore::Platform`, and
//! where a wake goes (okf/design/platform-layering.md, "How the two hosts
//! share a process").
//!
//! One `ore::Platform` (one SDL init, one pump) is alive per process at a
//! time, enforced by the platform lease: the GUI host takes it before its
//! `Platform::init` and holds it until its run returns; the windowless host
//! takes it for one background run. A wake runs the app's background entry
//! in an engine of its own in every case. With no host running, the
//! platform entry runs the windowless host, which makes its own platform
//! (`windowless_host::run`). While the GUI host holds the process, the wake
//! runs a background engine under the live platform on a thread of its own,
//! one run at a time (later wakes queue), and the GUI's engine is notified
//! with a plain `wake` event, queued while it has no engine (`deliver_under_gui`).
//! Nothing here names a platform: the platform entries (the desktop command
//! line, the Android receiver) decide which path a wake takes from what
//! `deliver_under_gui` answers.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use flux::ExecHandle;

use crate::windowless_host::{self, WindowlessRun};
use crate::{AppSource, Modules};

/// Why the OS or the command line started or poked the app, as the app
/// sees it: `reason` names the trigger (an intent action, the command
/// line's `--wake`), `data` its string extras.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Wake {
  pub reason: String,
  pub data: Vec<(String, String)>,
}

/// Which host holds the platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Holder {
  Gui,
  Windowless,
}

/// How long the GUI host's end waits for a background run under it to wind
/// down (the stop flag interrupts its JS within one QuickJS check) before it
/// drops the platform anyway.
const BACKGROUND_STOP_WAIT: Duration = Duration::from_millis(500);

// The lease itself, and who holds it.
static PLATFORM: Mutex<()> = Mutex::new(());
static HOLDER: Mutex<Option<Holder>> = Mutex::new(None);

/// Held by the host that owns `ore::Platform`; the other waits. Dropped
/// after the platform is.
pub(crate) struct PlatformLease {
  _guard: MutexGuard<'static, ()>,
}

impl Drop for PlatformLease {
  fn drop(&mut self) {
    // Runs before the guard field drops: the holder is cleared while the
    // lease is still held.
    *HOLDER.lock().unwrap_or_else(PoisonError::into_inner) = None;
  }
}

/// Take the platform lease for `holder`, waiting for the other host to
/// give it back. The GUI host's take starts its registry afresh (no
/// engine, its background entry not registered yet) and ends the
/// windowless stop it asked for (`request_windowless_stop`): every
/// windowless run before it saw the stop.
pub(crate) fn lease(holder: Holder) -> PlatformLease {
  let guard = PLATFORM.lock().unwrap_or_else(PoisonError::into_inner);
  if holder == Holder::Gui {
    let mut state = gui();
    // A new generation: a runner of an earlier host still winding down
    // (past end_gui_host's wait) sees it and leaves this host's state alone.
    let generation = state.generation.wrapping_add(1);
    *state = GuiState { generation, ..GuiState::default() };
    drop(state);
    GUI_BACKGROUND_STOP.store(false, Ordering::Relaxed);
    WINDOWLESS_STOP.store(false, Ordering::Relaxed);
  }
  *HOLDER.lock().unwrap_or_else(PoisonError::into_inner) = Some(holder);
  PlatformLease { _guard: guard }
}

/// Whether a GUI host holds the platform and takes wakes: from its lease
/// until its end (`end_gui_host`), after which a wake goes the windowless
/// way and waits for the lease. `deliver_under_gui` reads the same under
/// one lock.
#[cfg(test)]
pub(crate) fn gui_active() -> bool {
  *HOLDER.lock().unwrap_or_else(PoisonError::into_inner) == Some(Holder::Gui) && !gui().ended
}

/// What a wake runs while the GUI host holds the process: the app's
/// background entry, the capabilities its project left out, and the
/// program's modules (shared with the GUI host's engines).
#[cfg_attr(not(any(target_os = "android", feature = "go", feature = "test")), allow(dead_code))]
pub(crate) struct Background {
  pub entry: AppSource,
  pub excluded_capabilities: Vec<&'static str>,
  pub modules: Arc<Mutex<Modules>>,
}

// The GUI host's side of the registry, started afresh at its lease.
#[derive(Default)]
struct GuiState {
  // The live engine, set at every engine build, None between engines (a
  // reload, the start).
  engine: Option<ExecHandle>,
  // Notifications for the next engine, when one arrived with none.
  pending: Vec<Wake>,
  // What a wake runs: None until the host registers it (its start, before
  // storage and the first engine), then Some(None) when the app has no
  // background entry.
  background: Option<Option<Arc<Background>>>,
  // The background runs waiting, oldest first (also the wakes that arrived
  // before the registration), and whether a runner thread is working them
  // off.
  queue: VecDeque<Wake>,
  running: bool,
  // The host has ended (`end_gui_host`): it takes no more wakes.
  ended: bool,
  // Which GUI host this state is (one per lease): a runner works off its
  // own host's queue only.
  generation: u64,
}

static GUI: LazyLock<Mutex<GuiState>> = LazyLock::new(|| Mutex::new(GuiState::default()));
// Signalled when the background runner finishes its queue.
static GUI_IDLE: Condvar = Condvar::new();
// The stop of the background runs under the GUI host: set at the GUI host's
// end, cleared at the next GUI host's lease.
static GUI_BACKGROUND_STOP: LazyLock<Arc<AtomicBool>> = LazyLock::new(|| Arc::new(AtomicBool::new(false)));

fn gui() -> MutexGuard<'static, GuiState> {
  GUI.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What became of a wake handed to `deliver_under_gui`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Delivery {
  /// No GUI host takes it: the caller runs the windowless host.
  NoGuiHost,
  /// The GUI host took it before registering its background entry: it
  /// runs once the host registers one.
  Pending,
  /// The background entry runs for it (queued behind a run going).
  Background,
  /// The app has no background entry: only the GUI's engine is notified.
  NoBackground,
}

impl Delivery {
  /// Whether a GUI host took the wake.
  #[cfg_attr(not(any(target_os = "android", feature = "go", feature = "test")), allow(dead_code))]
  pub(crate) fn taken(self) -> bool {
    self != Delivery::NoGuiHost
  }

  /// Whether the background entry runs (or will run, once registered) for
  /// the wake.
  #[cfg_attr(not(any(feature = "go", feature = "test")), allow(dead_code))]
  pub(crate) fn runs_background(self) -> bool {
    matches!(self, Delivery::Background | Delivery::Pending)
  }
}

/// The GUI host's background entry for this run (None: the app has
/// none). Called by the GUI host once it holds the lease; the wakes that
/// arrived before run now (or are dropped, logged, when there is none).
pub(crate) fn set_gui_background(background: Option<Background>) {
  let mut state = gui();
  let background = background.map(Arc::new);
  state.background = Some(background.clone());
  match background {
    Some(background) => start_runner(&mut state, background),
    None => {
      for wake in state.queue.drain(..) {
        log::info!("[sol] wake \"{}\": this app has no background entry (solidrt.background)", wake.reason);
      }
    }
  }
}

/// The GUI host's live engine, set at every engine build; the
/// notifications queued while there was none are the caller's to emit
/// (`take_pending_notifications`).
pub(crate) fn set_gui_engine(exec: ExecHandle) {
  gui().engine = Some(exec);
}

/// The GUI host's engine ended (a reload, a return to the player): until
/// the next build a wake's notification is queued for it.
pub(crate) fn clear_gui_engine() {
  gui().engine = None;
}

/// The GUI host's end: it takes no more wakes (a later one goes the
/// windowless way and waits for the lease), and a background run still
/// going is stopped and waited for (bounded by `BACKGROUND_STOP_WAIT`), so
/// it is gone before the platform is.
pub(crate) fn end_gui_host() {
  let mut state = gui();
  state.ended = true;
  state.engine = None;
  state.pending.clear();
  state.queue.clear();
  GUI_BACKGROUND_STOP.store(true, Ordering::Relaxed);
  if state.running {
    let (state, waited) = GUI_IDLE
      .wait_timeout_while(state, BACKGROUND_STOP_WAIT, |state| state.running)
      .unwrap_or_else(PoisonError::into_inner);
    if waited.timed_out() && state.running {
      log::warn!(
        "[sol] a background run did not stop within {} ms; the platform goes anyway",
        BACKGROUND_STOP_WAIT.as_millis()
      );
    }
  }
}

/// Where a wake goes while a GUI host holds the process: a background
/// engine run under the live platform (`windowless_host::run_engine` on a
/// thread of its own, one at a time, later wakes queued, and the wakes
/// before the host registered its entry held until it does), plus the live
/// GUI engine notified with a plain `wake` event (queued for the next
/// engine build when there is none). `NoGuiHost` when no GUI host takes
/// wakes: the caller runs the windowless host instead.
#[cfg_attr(not(any(target_os = "android", feature = "go", feature = "test")), allow(dead_code))]
pub(crate) fn deliver_under_gui(wake: Wake) -> Delivery {
  if *HOLDER.lock().unwrap_or_else(PoisonError::into_inner) != Some(Holder::Gui) {
    return Delivery::NoGuiHost;
  }
  let mut state = gui();
  if state.ended {
    return Delivery::NoGuiHost;
  }
  match &state.engine {
    Some(exec) => emit(exec, &wake, false),
    None => state.pending.push(wake.clone()),
  }
  match state.background.clone() {
    None => {
      state.queue.push_back(wake);
      Delivery::Pending
    }
    Some(None) => {
      log::info!("[sol] wake \"{}\": this app has no background entry (solidrt.background)", wake.reason);
      Delivery::NoBackground
    }
    Some(Some(background)) => {
      state.queue.push_back(wake);
      start_runner(&mut state, background);
      Delivery::Background
    }
  }
}

// Start the background runner when there is work and none runs.
fn start_runner(state: &mut GuiState, background: Arc<Background>) {
  if state.running || state.queue.is_empty() {
    return;
  }
  state.running = true;
  let generation = state.generation;
  let spawned = std::thread::Builder::new().name("sol-bg".to_string()).spawn(move || work_off(background, generation));
  if let Err(e) = spawned {
    log::error!("[sol] the background run could not start: {e}");
    state.running = false;
    state.queue.clear();
  }
}

// The background runner under the GUI host of `generation`: one run at a
// time, until the queue is empty. A runner whose host has gone (a later
// lease started a new generation) leaves without touching the new state.
fn work_off(background: Arc<Background>, generation: u64) {
  loop {
    let next = {
      let mut state = gui();
      if state.generation != generation {
        return;
      }
      state.queue.pop_front()
    };
    let Some(wake) = next else { break };
    let reason = wake.reason.clone();
    let run = WindowlessRun {
      entry: background.entry.clone(),
      wake,
      deadline: windowless_host::DEFAULT_DEADLINE,
      excluded_capabilities: background.excluded_capabilities.clone(),
      args: Vec::new(),
    };
    let modules = background.modules.clone();
    let install = move |builder| modules.lock().expect("modules lock poisoned").install(builder);
    let outcome = windowless_host::run_engine(&run, crate::storage::get(), &install, GUI_BACKGROUND_STOP.clone());
    log::info!("[sol] wake \"{reason}\" handled under the GUI host: {outcome:?}");
  }
  let mut state = gui();
  if state.generation == generation {
    state.running = false;
  }
  drop(state);
  GUI_IDLE.notify_all();
}

/// The notifications that arrived while the GUI host had no engine, for the
/// engine just built.
pub(crate) fn take_pending_notifications() -> Vec<Wake> {
  std::mem::take(&mut gui().pending)
}

/// Emit `wake` into `exec` on `sol:events` as `{ reason, data }` (data a
/// plain object of strings): sticky in the background entry's engine (the
/// one wake of the run, read at subscribe), plain in the GUI's (a
/// notification; a late subscriber must not get an old wake).
pub(crate) fn emit(exec: &ExecHandle, wake: &Wake, sticky: bool) {
  let wake = wake.clone();
  exec.exec(move |ctx| match wake_event(&ctx, &wake) {
    Ok(event) if sticky => flux::emit_sticky(&ctx, "wake", event),
    Ok(event) => flux::emit_event(&ctx, "wake", event),
    Err(e) => log::error!("[sol] the wake event could not be built: {e}"),
  });
}

fn wake_event<'js>(ctx: &flux::rquickjs::Ctx<'js>, wake: &Wake) -> flux::rquickjs::Result<flux::rquickjs::Object<'js>> {
  let event = flux::rquickjs::Object::new(ctx.clone())?;
  event.set("reason", wake.reason.as_str())?;
  let data = flux::rquickjs::Object::new(ctx.clone())?;
  for (key, value) in &wake.data {
    data.set(key.as_str(), value.as_str())?;
  }
  event.set("data", data)?;
  Ok(event)
}

// The activity's stop of the windowless runs (see `request_windowless_stop`).
static WINDOWLESS_STOP: LazyLock<Arc<AtomicBool>> = LazyLock::new(|| Arc::new(AtomicBool::new(false)));

/// Stop the windowless runs for a GUI host about to start (the activity's
/// yield): the run going ends, and every later one ends at once, until the
/// GUI host takes the lease (`lease(Holder::Gui)` clears it) or the
/// activity goes away without one (`release_windowless_stop`). Sticky, so a
/// run waiting for the lease behind the stopped one does not start a full
/// run under the activity's setup.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(crate) fn request_windowless_stop() {
  WINDOWLESS_STOP.store(true, Ordering::Relaxed);
}

/// The activity that asked for the stop went away without a GUI host
/// taking the platform (its start aborted: finished before a surface,
/// broken libraries): the windowless runs may run again. A no-op while a
/// GUI host holds the platform, whose lease cleared the stop already.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(crate) fn release_windowless_stop() {
  if *HOLDER.lock().unwrap_or_else(PoisonError::into_inner) != Some(Holder::Gui) {
    WINDOWLESS_STOP.store(false, Ordering::Relaxed);
  }
}

/// Whether the windowless runs are stopped for a GUI host to come (see
/// `request_windowless_stop`).
pub(crate) fn windowless_stopped() -> bool {
  WINDOWLESS_STOP.load(Ordering::Relaxed)
}

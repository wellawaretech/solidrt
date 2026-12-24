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
//! with a plain `wake` event, queued while it has no engine (`deliver_under_gui`)
//! or its entry's top level has not ended yet (`gui_engine_ready`).
//! With no GUI host, a desktop `--windowless` run's own engine takes a wake
//! that arrives during the run (a timer's scheduled fire), plain. `deliver`
//! is the one way in for all of them. Nothing here names a platform: the
//! platform entries (the desktop command line, the Android receiver)
//! decide which path a wake takes from what `deliver` answers.
//!
//! One event, `wake`, for every trigger. A wake carries the scheduled
//! fires that wait (`ore::wake`), and each fire is a `wake` event of its
//! own, `{ reason: "schedule", id, at, data }`; an OS or command-line wake
//! is one more, `{ reason, data }`, before them. Every engine gets them
//! plain once its entry's top level ran (the background entry's at that
//! point, then its `wake` listeners are dropped). What an OS trigger means
//! is decided here from its action and extras alone (`classify`): a
//! scheduled fire, a drain of the waiting fires, a tap on a notification,
//! a boot, the exact-wake permission change, or a plain wake. A tap
//! (`ore::notify::tapped`) waits in the same queue as a fire, its id with
//! `ore::notify::WAKE_PREFIX`, and is the `wake` event `{ reason:
//! "notify", id, action }` (`action` null for the body).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use flux::ExecHandle;
use ore::wake::Fire;

use crate::windowless_host::{self, RunStop, WindowlessRun};
use crate::{AppSource, Modules};

/// Why the OS or the command line started or poked the app, as the app
/// sees it: `reason` names the trigger (an intent action, the command
/// line's `--wake`), `data` its string extras; `fires` the scheduled fires
/// it delivers, each a `wake` event of its own. `fires_only` marks the
/// fires alone (`Wake::scheduled`): no event of its own; a plain wake
/// always has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Wake {
  pub reason: String,
  pub data: Vec<(String, String)>,
  pub fires: Vec<Fire>,
  pub fires_only: bool,
}

impl Wake {
  /// A wake with no scheduled fire, with an event of its own.
  pub(crate) fn plain(reason: String, data: Vec<(String, String)>) -> Wake {
    Wake { reason, data, fires: Vec::new(), fires_only: false }
  }

  /// Scheduled fires alone: reason `SCHEDULE_REASON`, no data, one `wake`
  /// event per fire and none of its own.
  pub(crate) fn scheduled(fires: Vec<Fire>) -> Wake {
    Wake { reason: SCHEDULE_REASON.to_string(), data: Vec::new(), fires, fires_only: true }
  }
}

/// How a log line names a wake: by what it carries, not by its carrier. A
/// plain wake is `wake "<reason>"`, then its fires; a scheduled wake is its
/// fires alone, each `scheduled wake "<id>"` or, for a tap,
/// `notification tap "<id>" (action "<action>")` (`(body)` for the body),
/// so a tap never reads as the "schedule" wake that carries it.
impl std::fmt::Display for Wake {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let mut parts = Vec::new();
    if !self.fires_only || self.fires.is_empty() {
      parts.push(format!("wake \"{}\"", self.reason));
    }
    for fire in &self.fires {
      parts.push(match fire.id.strip_prefix(ore::notify::WAKE_PREFIX) {
        Some(id) if fire.data.is_empty() => format!("notification tap \"{id}\" (body)"),
        Some(id) => format!("notification tap \"{id}\" (action \"{}\")", fire.data),
        None => format!("scheduled wake \"{}\"", fire.id),
      });
    }
    f.write_str(&parts.join(", "))
  }
}

/// The reason of a scheduled fire's `wake` event (and of a wake that is
/// the fires alone). Reserved: a trigger's wake never carries it
/// (`check_reason`), so the app can tell the two apart.
pub(crate) const SCHEDULE_REASON: &str = "schedule";

/// The reason of a notification tap's `wake` event (`ore::notify`):
/// reserved like `SCHEDULE_REASON`.
pub(crate) const NOTIFY_REASON: &str = "notify";

/// Refuse a trigger reason the scheduled wakes and the notification taps
/// reserve (the test verb, the dev server's wake command, `--wake`): the
/// error names them.
pub(crate) fn check_reason(reason: &str) -> Result<(), String> {
  if reason == SCHEDULE_REASON || reason == NOTIFY_REASON {
    return Err(format!(
      "the wake reasons \"{SCHEDULE_REASON}\" and \"{NOTIFY_REASON}\" are reserved for scheduled wakes and notification taps; pick another"
    ));
  }
  Ok(())
}
/// The event every wake reaches the app on.
pub(crate) const WAKE_EVENT: &str = "wake";
/// The intent action of a scheduled wake (`SolidRTContext.ACTION_WAKE`):
/// with an id, a fire; without one, a drain of the fires that wait.
pub(crate) const ACTION_WAKE: &str = "com.solidrt.app.WAKE";
/// A tap on a notification (`SolidRTNotify.ACTION_NOTIFY`): its body or an
/// action, the id and the action id as extras.
pub(crate) const ACTION_NOTIFY: &str = "com.solidrt.app.NOTIFY";
/// The boot: AlarmManager forgot every scheduled wake.
pub(crate) const ACTION_BOOT: &str = "android.intent.action.BOOT_COMPLETED";
/// The exact-wake permission changed: the scheduled wakes re-arm, exact or
/// not.
pub(crate) const ACTION_EXACT_WAKE_CHANGED: &str = "android.app.action.SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED";

/// What an OS trigger means, from its action and extras alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Trigger {
  /// The scheduled wake `id` fired, due at `at`.
  Scheduled { id: String, at: i64 },
  /// A scheduled-wake intent with no fire of its own (a redelivery): the
  /// fires that wait.
  Drain,
  /// The person tapped the notification `id`, on its body (`action` None)
  /// or on the action `action`.
  Notify { id: String, action: Option<String> },
  /// The device booted.
  Boot,
  /// The exact-wake permission changed.
  ExactWakeChanged,
  /// Anything else: a wake as it came.
  Plain,
}

/// What the trigger `reason` with the extras `data` means (see `Trigger`).
/// A scheduled-wake intent whose id or at is missing or not a number is a
/// drain, and so is a tap with no id (nothing to tell the app).
pub(crate) fn classify(reason: &str, data: &[(String, String)]) -> Trigger {
  let extra = |key: &str| data.iter().find(|(k, _)| k == key).map(|(_, value)| value.as_str());
  match reason {
    ACTION_WAKE => match (extra("id"), extra("at").and_then(|at| at.parse::<i64>().ok())) {
      (Some(id), Some(at)) if !id.is_empty() => Trigger::Scheduled { id: id.to_string(), at },
      _ => Trigger::Drain,
    },
    ACTION_NOTIFY => match extra("id") {
      Some(id) if !id.is_empty() => {
        Trigger::Notify { id: id.to_string(), action: extra("action").filter(|a| !a.is_empty()).map(str::to_string) }
      }
      _ => Trigger::Drain,
    },
    ACTION_BOOT => Trigger::Boot,
    ACTION_EXACT_WAKE_CHANGED => Trigger::ExactWakeChanged,
    _ => Trigger::Plain,
  }
}

/// Tell ore what the trigger means (a fire recorded, a tap pushed, the
/// scheduled wakes re-armed), then the wake to deliver with every fire that
/// waits (every arm takes the whole queue, so a quiet open before it loses
/// nothing); None when there is nothing to run (a drain, a boot or a
/// permission change with no fire waiting, a tap the schedule's sink
/// delivered already). A plain wake carries the waiting fires too. A tap is
/// recorded once per call: a second call with the same trigger pushes a
/// second tap (`wake_for_run`).
pub(crate) fn wake_from_trigger(reason: String, data: Vec<(String, String)>) -> Option<Wake> {
  match classify(&reason, &data) {
    Trigger::Scheduled { id, at } => {
      ore::wake::fired(&id, at);
      scheduled_waiting()
    }
    Trigger::Drain => scheduled_waiting(),
    Trigger::Notify { id, action } => {
      ore::notify::tapped(&id, action.as_deref());
      scheduled_waiting()
    }
    Trigger::Boot | Trigger::ExactWakeChanged => {
      ore::wake::rearm();
      scheduled_waiting()
    }
    // An OS broadcast with the reserved reason is refused like the other
    // entry points; only the fires that wait ride it.
    Trigger::Plain if check_reason(&reason).is_err() => {
      log::warn!("[sol] wake \"{reason}\" refused: the reason is reserved for scheduled wakes");
      scheduled_waiting()
    }
    Trigger::Plain => Some(Wake { fires: ore::wake::take_pending(), ..Wake::plain(reason, data) }),
  }
}

// The waiting fires as a scheduled wake; None with none.
pub(crate) fn scheduled_waiting() -> Option<Wake> {
  let fires = ore::wake::take_pending();
  (!fires.is_empty()).then(|| Wake::scheduled(fires))
}

/// Which host holds the platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Holder {
  Gui,
  Windowless,
}

/// How long the GUI host's end waits for a background run under it to wind
/// down (the stop ends an idle run at once, and interrupts JS that never
/// yields after `windowless_host::IN_FLIGHT_REPORT_WAIT`) before it drops
/// the platform anyway.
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
    GUI_BACKGROUND_STOP.clear();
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
  // The live engine, set once its entry's top level ran (a test engine's
  // at its build), None before and between engines (a reload, the start).
  engine: Option<ExecHandle>,
  // The engine built whose entry's top level has not run yet: a wake held
  // for it says so in its log, the one the dev server reads.
  starting: Option<ExecHandle>,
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
static GUI_BACKGROUND_STOP: LazyLock<Arc<RunStop>> = LazyLock::new(|| Arc::new(RunStop::new()));

fn gui() -> MutexGuard<'static, GuiState> {
  GUI.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What became of a wake handed to `deliver`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Delivery {
  /// No host takes it: the caller runs the windowless host. Its wake
  /// fires went back to ore's queue for the run (or the next host).
  NoHost,
  /// The GUI host took it before registering its background entry: it
  /// runs once the host registers one.
  Pending,
  /// The background entry runs for it (queued behind a run going).
  Background,
  /// The app has no background entry: only the GUI's engine is notified.
  NoBackground,
  /// A `--windowless` run's own engine took it, plain.
  Windowless,
  /// The trigger needed no run (`wake_from_trigger` answered None).
  #[cfg_attr(not(target_os = "android"), allow(dead_code))]
  Handled,
}

impl Delivery {
  /// Whether a host took the wake.
  #[cfg_attr(not(any(feature = "go", feature = "test")), allow(dead_code))]
  pub(crate) fn taken(self) -> bool {
    self != Delivery::NoHost
  }

  /// Whether a background entry runs (or will run, once registered) for
  /// the wake.
  #[cfg_attr(not(any(feature = "go", feature = "test")), allow(dead_code))]
  pub(crate) fn runs_background(self) -> bool {
    matches!(self, Delivery::Background | Delivery::Pending | Delivery::Windowless)
  }
}

// The engine of the `--windowless` run going, which takes a wake when no
// GUI host does.
static WINDOWLESS_ENGINE: Mutex<Option<ExecHandle>> = Mutex::new(None);

/// The `--windowless` run's engine, set once built.
pub(crate) fn set_windowless_engine(exec: ExecHandle) {
  *WINDOWLESS_ENGINE.lock().unwrap_or_else(PoisonError::into_inner) = Some(exec);
}

/// The `--windowless` run's engine ended.
pub(crate) fn clear_windowless_engine() {
  *WINDOWLESS_ENGINE.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// Deliver `wake`: to the GUI host when one holds the process
/// (`deliver_under_gui`), else to the `--windowless` run's own engine as
/// plain `wake` events (its fires back to ore's queue when the entry no
/// longer listens for `wake`), else `NoHost`, and the wake's fires go back
/// to ore's queue, so the run the caller starts (or the next host) delivers
/// them.
pub(crate) fn deliver(wake: Wake) -> Delivery {
  let wake = match deliver_under_gui(wake) {
    Ok(delivery) => return delivery,
    Err(wake) => wake,
  };
  if let Some(exec) = WINDOWLESS_ENGINE.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
    let mut wake = wake;
    let fires = Undelivered::new(std::mem::take(&mut wake.fires), Keep::Ore);
    exec.exec(move |ctx| {
      emit_own_event(&ctx, &wake);
      // A run whose entry does not listen for wakes any more leaves its
      // fires waiting (the guard's drop), never dropped.
      if flux::has_listeners(&ctx, WAKE_EVENT) {
        emit_fires(&ctx, fires.fires());
        fires.delivered();
      }
    });
    return Delivery::Windowless;
  }
  ore::wake::requeue(wake.fires);
  Delivery::NoHost
}

/// The schedule's sink (`ore::wake::on_fire`, set in the prelude): the
/// fires that wait, as a scheduled wake. With no host they stay waiting
/// for the next one.
pub(crate) fn scheduled_fired() {
  let fires = ore::wake::take_pending();
  if fires.is_empty() {
    return;
  }
  let count = fires.len();
  if deliver(Wake::scheduled(fires)) == Delivery::NoHost {
    log::info!("[sol] {count} scheduled fires wait for the next host");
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
      // Their notifications (and scheduled fires) reached the GUI's engine, or
      // wait in `pending` for its first build: only the run is dropped.
      for wake in state.queue.drain(..) {
        log::info!("[sol] No background entry (solidrt.background) for {wake}; held for the window's first engine");
      }
    }
  }
}

/// The GUI host's live engine, set at a test engine's build; the
/// notifications queued while there was none are the caller's to emit
/// (`replay_pending`). An app's engine is set once its entry's top level
/// ran (`gui_engine_ready`).
#[cfg_attr(not(feature = "test"), allow(dead_code))]
pub(crate) fn set_gui_engine(exec: ExecHandle) {
  gui().engine = Some(exec);
}

/// The GUI host built an app engine whose entry is about to run: until its
/// top level has (`gui_engine_ready`), a wake is held for it, and says so
/// in this engine's log.
pub(crate) fn gui_engine_starting(exec: ExecHandle) {
  let mut state = gui();
  if !state.ended {
    state.starting = Some(exec);
  }
}

/// The GUI host's engine `exec`, on its JS thread (`ctx`), once its
/// entry's top level ran: from now on a wake notifies it, and the wakes
/// that came while the host had no engine, or before this engine's top
/// level ended, reach its top-level subscribers now (the wake's own
/// event, then one per fire). Emitted earlier, into an engine whose entry had
/// not subscribed yet, they would reach no one.
pub(crate) fn gui_engine_ready(ctx: &flux::rquickjs::Ctx<'_>, exec: ExecHandle) {
  let pending = {
    let mut state = gui();
    if state.ended {
      return;
    }
    state.engine = Some(exec);
    state.starting = None;
    std::mem::take(&mut state.pending)
  };
  for wake in &pending {
    emit_own_event(ctx, wake);
    emit_fires(ctx, &wake.fires);
  }
}

/// The GUI host's engine ended (a reload, a return to the player): until
/// the next build a wake's notification is queued for it.
pub(crate) fn clear_gui_engine() {
  let mut state = gui();
  state.engine = None;
  state.starting = None;
}

/// The GUI host's end: it takes no more wakes (a later one goes the
/// windowless way and waits for the lease), the scheduled fires of the
/// wakes no engine got go back to ore's queue, and a background run still
/// going is stopped and waited for (bounded by `BACKGROUND_STOP_WAIT`), so
/// it is gone before the platform is.
pub(crate) fn end_gui_host() {
  let mut state = gui();
  state.ended = true;
  state.engine = None;
  state.starting = None;
  // The scheduled fires of the wakes no engine got (no run started for a
  // queued one, no engine built for a pending one) wait in ore for the
  // next host: a repeated fire beats a lost one. A wake in both lists
  // (queued before the background registration) counts once.
  let queue: Vec<Wake> = state.queue.drain(..).collect();
  let pending = std::mem::take(&mut state.pending);
  let mut fires: Vec<Fire> = queue.iter().flat_map(|wake| wake.fires.iter().cloned()).collect();
  for wake in &pending {
    if !wake.fires.is_empty() && !queue.iter().any(|queued| queued.fires == wake.fires) {
      fires.extend(wake.fires.iter().cloned());
    }
  }
  ore::wake::requeue(fires);
  GUI_BACKGROUND_STOP.request();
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
/// GUI engine notified with plain `wake` events, its own and one per fire
/// (queued for the next engine build when there is none). The wake
/// back when no GUI host takes wakes.
fn deliver_under_gui(wake: Wake) -> Result<Delivery, Wake> {
  if *HOLDER.lock().unwrap_or_else(PoisonError::into_inner) != Some(Holder::Gui) {
    return Err(wake);
  }
  let mut state = gui();
  if state.ended {
    return Err(wake);
  }
  // Where the GUI's engine is the fires' only way to the app (no
  // background entry), an engine that ends before it runs the
  // notification keeps them for the next one.
  let only_carrier = matches!(state.background, Some(None));
  let engine = state.engine.clone();
  // An engine whose entry's top level has not run yet hears of a wake held
  // for it, in the log the dev server reads: its listeners get it only
  // once that top level has run, which may be never.
  let starting = if engine.is_none() { state.starting.clone() } else { None };
  if engine.is_none() {
    state.pending.push(wake.clone());
  }
  // With no background entry the fires reach the GUI's engine below (or
  // wait in `pending` for its next build): nothing is dropped.
  let delivery = match state.background.clone() {
    None => {
      state.queue.push_back(wake.clone());
      Delivery::Pending
    }
    Some(None) => {
      let destination = if engine.is_some() {
        "the window gets it"
      } else if starting.is_some() {
        "held until the window's entry has run its top level"
      } else {
        "held for the window's next engine"
      };
      log::info!("[sol] No background entry (solidrt.background) for {wake}; {destination}");
      Delivery::NoBackground
    }
    Some(Some(background)) => {
      state.queue.push_back(wake.clone());
      start_runner(&mut state, background);
      Delivery::Background
    }
  };
  // The notification goes out without the lock: a closure its engine
  // drops at once keeps its fires through the lock.
  drop(state);
  if let Some(exec) = engine {
    notify(&exec, &wake, only_carrier);
  }
  if let Some(exec) = starting {
    let message = format!("A wake waits for this entry's top level to finish: {wake}. Its wake listeners get it then");
    exec.exec(move |ctx| {
      use flux::CtxLogger;
      ctx.logger().warn(&message);
    });
  }
  Ok(delivery)
}

// Start the background runner when there is work and none runs.
fn start_runner(state: &mut GuiState, background: Arc<Background>) {
  if state.running || state.queue.is_empty() {
    return;
  }
  state.running = true;
  let generation = state.generation;
  let spawned = flux::engine_thread("sol-bg", crate::JS_STACK_SIZE, move || work_off(background, generation));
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
    let label = wake.to_string();
    let run = WindowlessRun {
      entry: background.entry.clone(),
      wake,
      deadline: windowless_host::DEFAULT_DEADLINE,
      excluded_capabilities: background.excluded_capabilities.clone(),
      args: Vec::new(),
      own_platform: false,
    };
    let modules = background.modules.clone();
    let install = move |builder| modules.lock().expect("modules lock poisoned").install(builder);
    let outcome = windowless_host::run_engine(&run, crate::storage::get(), &install, GUI_BACKGROUND_STOP.clone());
    log::info!("[sol] Background run for {label} under the GUI host: {outcome:?}");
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
#[cfg(test)]
pub(crate) fn take_pending_notifications() -> Vec<Wake> {
  std::mem::take(&mut gui().pending)
}

/// Notify the test engine just built of the wakes that arrived while the
/// GUI host had none (plain `wake` events). With no background
/// entry the fires ride only this notification, so an engine that ends
/// before it runs keeps them for the next.
#[cfg_attr(not(feature = "test"), allow(dead_code))]
pub(crate) fn replay_pending(exec: &ExecHandle) {
  let (pending, only_carrier) = {
    let mut state = gui();
    (std::mem::take(&mut state.pending), matches!(state.background, Some(None)))
  };
  for wake in &pending {
    notify(exec, wake, only_carrier);
  }
}

/// Where fires an engine never got go when their closure is dropped.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
  /// Nowhere: another engine (the background run) carries them too.
  No,
  /// Into the GUI host's `pending`, for its next engine (a reload), or
  /// ore's queue once the host has ended.
  Gui,
  /// Into ore's queue (the `--windowless` run's engine).
  Ore,
}

/// Fires on their way into an engine through its exec queue, which drops
/// a queued closure with its engine: unless marked delivered, they go
/// where `Keep` says when dropped, so an engine that ended first loses
/// none.
struct Undelivered {
  fires: Option<Vec<Fire>>,
  keep: Keep,
}

impl Undelivered {
  fn new(fires: Vec<Fire>, keep: Keep) -> Undelivered {
    Undelivered { fires: Some(fires), keep }
  }

  fn fires(&self) -> &[Fire] {
    self.fires.as_deref().unwrap_or_default()
  }

  /// The fires reached the engine's listeners.
  fn delivered(mut self) {
    self.fires = None;
  }
}

impl Drop for Undelivered {
  fn drop(&mut self) {
    let Some(fires) = self.fires.take().filter(|fires| !fires.is_empty()) else {
      return;
    };
    match self.keep {
      Keep::No => {}
      Keep::Gui => {
        if let Err(fires) = hold_for_next_gui_engine(fires) {
          ore::wake::requeue(fires);
        }
      }
      Keep::Ore => ore::wake::requeue(fires),
    }
  }
}

/// Put `fires` in the live GUI host's `pending` as a scheduled wake, for its
/// next engine; the fires back when no GUI host takes wakes. Never called
/// with the GUI lock held (a closure dropped by a failed send runs this).
fn hold_for_next_gui_engine(fires: Vec<Fire>) -> Result<(), Vec<Fire>> {
  if *HOLDER.lock().unwrap_or_else(PoisonError::into_inner) != Some(Holder::Gui) {
    return Err(fires);
  }
  let mut state = gui();
  if state.ended {
    return Err(fires);
  }
  state.pending.push(Wake::scheduled(fires));
  Ok(())
}

/// Emit every event of `wake` into the engine of `ctx`, plain: its own
/// (a plain wake's), then one per fire. The background entry's engine
/// gets them once its top level ran (`windowless_host::run_engine`).
pub(crate) fn emit_wake(ctx: &flux::rquickjs::Ctx<'_>, wake: &Wake) {
  emit_own_event(ctx, wake);
  emit_fires(ctx, &wake.fires);
}

/// Notify the GUI's engine `exec` of `wake`: plain `wake` events (a late
/// subscriber must not get an old wake), its own and one per fire.
/// With `keep_fires`, fires the engine never got (it ended first, a
/// reload) wait in `pending` for the next engine. Called without the GUI
/// lock held.
fn notify(exec: &ExecHandle, wake: &Wake, keep_fires: bool) {
  let mut wake = wake.clone();
  let keep = if keep_fires { Keep::Gui } else { Keep::No };
  let fires = Undelivered::new(std::mem::take(&mut wake.fires), keep);
  exec.exec(move |ctx| {
    emit_own_event(&ctx, &wake);
    emit_fires(&ctx, fires.fires());
    fires.delivered();
  });
}

/// Emit the wake's own event, `{ reason, data }` (data a plain object of
/// strings), plain; nothing for the fires alone.
fn emit_own_event(ctx: &flux::rquickjs::Ctx<'_>, wake: &Wake) {
  if wake.fires_only {
    return;
  }
  match wake_event(ctx, wake) {
    Ok(event) => flux::emit_event(ctx, WAKE_EVENT, event),
    Err(e) => log::error!("[sol] the wake event could not be built: {e}"),
  }
}

/// Emit one plain `wake` event per fire, `{ reason: "schedule", id, at,
/// data }`; a tap's fire (its id with `ore::notify::WAKE_PREFIX`) as
/// `{ reason: "notify", id, action }` (the id without the prefix, the
/// action null for the body).
pub(crate) fn emit_fires(ctx: &flux::rquickjs::Ctx<'_>, fires: &[Fire]) {
  for fire in fires {
    match fire_event(ctx, fire) {
      Ok(event) => flux::emit_event(ctx, WAKE_EVENT, event),
      Err(e) => log::error!("[sol] the wake event could not be built: {e}"),
    }
  }
}

fn fire_event<'js>(ctx: &flux::rquickjs::Ctx<'js>, fire: &Fire) -> flux::rquickjs::Result<flux::rquickjs::Object<'js>> {
  let event = flux::rquickjs::Object::new(ctx.clone())?;
  if let Some(id) = fire.id.strip_prefix(ore::notify::WAKE_PREFIX) {
    event.set("reason", NOTIFY_REASON)?;
    event.set("id", id)?;
    if fire.data.is_empty() {
      event.set("action", flux::rquickjs::Value::new_null(ctx.clone()))?;
    } else {
      event.set("action", fire.data.as_str())?;
    }
    return Ok(event);
  }
  event.set("reason", SCHEDULE_REASON)?;
  event.set("id", fire.id.as_str())?;
  // Epoch ms stay exact in a double up to 2^53.
  event.set("at", fire.at as f64)?;
  event.set("data", fire.data.as_str())?;
  Ok(event)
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

/// What wakes the windowless run going when its stop is asked for: the
/// run's pump waker (see `on_windowless_stop`).
pub(crate) type StopWake = Arc<dyn Fn() + Send + Sync>;

// The wake of the windowless run going, None between runs.
static WINDOWLESS_STOP_WAKE: Mutex<Option<StopWake>> = Mutex::new(None);

/// Have `request_windowless_stop` call `wake` until the returned guard
/// drops: the windowless host sets its pump's waker here for the length of
/// its run, so a stop ends the pump's wait at once. One windowless run holds
/// the platform at a time (the lease), so one slot serves them all. The host
/// reads the stop after it set the slot and before it waits: a stop that
/// came before the slot was set is seen there.
pub(crate) fn on_windowless_stop(wake: StopWake) -> WindowlessStopWake {
  *WINDOWLESS_STOP_WAKE.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
  WindowlessStopWake(())
}

/// Empties the stop's wake slot when dropped (see `on_windowless_stop`).
pub(crate) struct WindowlessStopWake(());

impl Drop for WindowlessStopWake {
  fn drop(&mut self) {
    *WINDOWLESS_STOP_WAKE.lock().unwrap_or_else(PoisonError::into_inner) = None;
  }
}

/// Stop the windowless runs for a GUI host about to start (the activity's
/// yield): the run going ends, and every later one ends at once, until the
/// GUI host takes the lease (`lease(Holder::Gui)` clears it) or the
/// activity goes away without one (`release_windowless_stop`). Sticky, so a
/// run waiting for the lease behind the stopped one does not start a full
/// run under the activity's setup. The run going is woken through its
/// slot (`on_windowless_stop`); an empty slot wakes nothing.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(crate) fn request_windowless_stop() {
  // The flag before the slot is read; the host sets the slot before it
  // reads the flag. The slot's lock orders the two: either this call finds
  // the host's wake, or the host's read finds the flag.
  WINDOWLESS_STOP.store(true, Ordering::Relaxed);
  // Called under the slot's lock, so the host's emptying of the slot waits
  // for a call in flight, and the platform the wake reaches is never
  // dropped under it. The wake (ore's `Waker::wake`) takes only ore's and
  // SDL's own locks, briefly, and nothing it reaches takes this one.
  let slot = WINDOWLESS_STOP_WAKE.lock().unwrap_or_else(PoisonError::into_inner);
  if let Some(wake) = slot.as_ref() {
    wake();
  }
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

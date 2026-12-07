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
//! that arrives during the run (a timer's alarm fire), plain. `deliver` is
//! the one way in for all of them. Nothing here names a platform: the
//! platform entries (the desktop command line, the Android receiver)
//! decide which path a wake takes from what `deliver` answers.
//!
//! A wake carries the alarm fires that wait (`ore::alarm`): each reaches
//! the engines as a plain `alarm` event beside the `wake` (in the
//! background entry's engine once its top level ran, one per fire). What
//! an OS trigger means is decided here from its action and extras alone
//! (`classify`): an alarm fire, a drain of the waiting fires, a boot, the
//! exact-alarm permission change, or a plain wake.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use flux::ExecHandle;
use ore::alarm::Fire;

use crate::windowless_host::{self, WindowlessRun};
use crate::{AppSource, Modules};

/// Why the OS or the command line started or poked the app, as the app
/// sees it: `reason` names the trigger (an intent action, the command
/// line's `--wake`), `data` its string extras; `fires` the alarm fires it
/// delivers, each an `alarm` event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Wake {
  pub reason: String,
  pub data: Vec<(String, String)>,
  pub fires: Vec<Fire>,
}

impl Wake {
  /// A wake with no alarm fire.
  pub(crate) fn plain(reason: String, data: Vec<(String, String)>) -> Wake {
    Wake { reason, data, fires: Vec::new() }
  }

  /// An alarm wake: reason "alarm", data the first fire's id, at and data
  /// as strings, every fire carried.
  pub(crate) fn alarms(fires: Vec<Fire>) -> Wake {
    let data = fires
      .first()
      .map(|fire| {
        vec![
          ("id".to_string(), fire.id.clone()),
          ("at".to_string(), fire.at.to_string()),
          ("data".to_string(), fire.data.clone()),
        ]
      })
      .unwrap_or_default();
    Wake { reason: ALARM_REASON.to_string(), data, fires }
  }
}

/// The reason of a wake that delivers alarm fires, and their event's name.
pub(crate) const ALARM_REASON: &str = "alarm";
/// The intent action of an alarm (`SolidRTContext.ACTION_ALARM`): with an
/// id, a fire; without one, a drain of the fires that wait.
pub(crate) const ACTION_ALARM: &str = "com.solidrt.app.ALARM";
/// The boot: AlarmManager forgot every alarm.
pub(crate) const ACTION_BOOT: &str = "android.intent.action.BOOT_COMPLETED";
/// The exact-alarm permission changed: the alarms re-arm, exact or not.
pub(crate) const ACTION_EXACT_ALARM_CHANGED: &str = "android.app.action.SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED";

/// What an OS trigger means, from its action and extras alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Trigger {
  /// The alarm `id` fired, due at `at`.
  AlarmFired { id: String, at: i64 },
  /// An alarm intent with no fire of its own (a redelivery): the fires
  /// that wait.
  DrainAlarms,
  /// The device booted.
  Boot,
  /// The exact-alarm permission changed.
  ExactAlarmChanged,
  /// Anything else: a wake as it came.
  Plain,
}

/// What the trigger `reason` with the extras `data` means (see `Trigger`).
/// An alarm intent whose id or at is missing or not a number is a drain.
pub(crate) fn classify(reason: &str, data: &[(String, String)]) -> Trigger {
  let extra = |key: &str| data.iter().find(|(k, _)| k == key).map(|(_, value)| value.as_str());
  match reason {
    ACTION_ALARM => match (extra("id"), extra("at").and_then(|at| at.parse::<i64>().ok())) {
      (Some(id), Some(at)) if !id.is_empty() => Trigger::AlarmFired { id: id.to_string(), at },
      _ => Trigger::DrainAlarms,
    },
    ACTION_BOOT => Trigger::Boot,
    ACTION_EXACT_ALARM_CHANGED => Trigger::ExactAlarmChanged,
    _ => Trigger::Plain,
  }
}

/// Tell ore what the trigger means (a fire recorded, the alarms re-armed),
/// then the wake to deliver with every fire that waits (every arm takes
/// the whole queue, so a quiet open before it loses nothing); None when there is
/// nothing to run (a drain, a boot or a permission change with no fire
/// waiting). A plain wake carries the waiting fires too.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn wake_from_trigger(reason: String, data: Vec<(String, String)>) -> Option<Wake> {
  match classify(&reason, &data) {
    Trigger::AlarmFired { id, at } => {
      ore::alarm::fired(&id, at);
      alarms_waiting()
    }
    Trigger::DrainAlarms => alarms_waiting(),
    Trigger::Boot | Trigger::ExactAlarmChanged => {
      ore::alarm::rearm();
      alarms_waiting()
    }
    Trigger::Plain => Some(Wake { fires: ore::alarm::take_pending(), ..Wake::plain(reason, data) }),
  }
}

// The waiting fires as an alarm wake; None with none.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn alarms_waiting() -> Option<Wake> {
  let fires = ore::alarm::take_pending();
  (!fires.is_empty()).then(|| Wake::alarms(fires))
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

/// What became of a wake handed to `deliver`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Delivery {
  /// No host takes it: the caller runs the windowless host. Its alarm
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
/// (`deliver_under_gui`), else to the `--windowless` run's own engine as a
/// plain `wake` and one plain `alarm` per fire (back to ore's queue when
/// the entry no longer listens for `alarm`), else `NoHost`, and the
/// wake's fires go back to ore's queue, so the run the caller starts (or
/// the next host) delivers them.
pub(crate) fn deliver(wake: Wake) -> Delivery {
  let wake = match deliver_under_gui(wake) {
    Ok(delivery) => return delivery,
    Err(wake) => wake,
  };
  if let Some(exec) = WINDOWLESS_ENGINE.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
    let Wake { reason, data, fires } = wake;
    let wake = Wake::plain(reason, data);
    let fires = Undelivered::new(fires, Keep::Ore);
    exec.exec(move |ctx| {
      match wake_event(&ctx, &wake) {
        Ok(event) => flux::emit_event(&ctx, "wake", event),
        Err(e) => log::error!("[sol] the wake event could not be built: {e}"),
      }
      // A run whose entry does not listen for alarms any more leaves its
      // fires waiting (the guard's drop), never dropped.
      if flux::has_listeners(&ctx, ALARM_REASON) {
        emit_fires(&ctx, fires.fires());
        fires.delivered();
      }
    });
    return Delivery::Windowless;
  }
  ore::alarm::requeue(wake.fires);
  Delivery::NoHost
}

/// The alarm sink (`ore::alarm::on_fire`, set in the prelude): the fires
/// that wait, as an alarm wake. With no host they stay waiting for the
/// next one.
pub(crate) fn alarm_fired() {
  let fires = ore::alarm::take_pending();
  if fires.is_empty() {
    return;
  }
  let count = fires.len();
  if deliver(Wake::alarms(fires)) == Delivery::NoHost {
    log::info!("[sol] {count} alarm fires wait for the next host");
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
      // Their notifications (and alarm fires) reached the GUI's engine, or
      // wait in `pending` for its first build: only the run is dropped.
      for wake in state.queue.drain(..) {
        log::info!("[sol] wake \"{}\": this app has no background entry (solidrt.background)", wake.reason);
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

/// The GUI host's engine `exec`, on its JS thread (`ctx`), once its
/// entry's top level ran: from now on a wake notifies it, and the wakes
/// that came while the host had no engine, or before this engine's top
/// level ended, reach its top-level subscribers now (a plain `wake`, then
/// one `alarm` per fire). Emitted earlier, into an engine whose entry had
/// not subscribed yet, they would reach no one.
pub(crate) fn gui_engine_ready(ctx: &flux::rquickjs::Ctx<'_>, exec: ExecHandle) {
  let pending = {
    let mut state = gui();
    if state.ended {
      return;
    }
    state.engine = Some(exec);
    std::mem::take(&mut state.pending)
  };
  for wake in &pending {
    match wake_event(ctx, wake) {
      Ok(event) => flux::emit_event(ctx, "wake", event),
      Err(e) => log::error!("[sol] the wake event could not be built: {e}"),
    }
    emit_fires(ctx, &wake.fires);
  }
}

/// The GUI host's engine ended (a reload, a return to the player): until
/// the next build a wake's notification is queued for it.
pub(crate) fn clear_gui_engine() {
  gui().engine = None;
}

/// The GUI host's end: it takes no more wakes (a later one goes the
/// windowless way and waits for the lease), the alarm fires of the wakes
/// no engine got go back to ore's queue, and a background run still
/// going is stopped and waited for (bounded by `BACKGROUND_STOP_WAIT`), so
/// it is gone before the platform is.
pub(crate) fn end_gui_host() {
  let mut state = gui();
  state.ended = true;
  state.engine = None;
  // The alarm fires of the wakes no engine got (no run started for a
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
  ore::alarm::requeue(fires);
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
/// GUI engine notified with a plain `wake` event and a plain `alarm` per
/// fire (queued for the next engine build when there is none). The wake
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
      log::info!("[sol] wake \"{}\": this app has no background entry (solidrt.background)", wake.reason);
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
  Ok(delivery)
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
      own_platform: false,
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
#[cfg(test)]
pub(crate) fn take_pending_notifications() -> Vec<Wake> {
  std::mem::take(&mut gui().pending)
}

/// Notify the test engine just built of the wakes that arrived while the
/// GUI host had none (plain `wake` and `alarm` events). With no background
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
          ore::alarm::requeue(fires);
        }
      }
      Keep::Ore => ore::alarm::requeue(fires),
    }
  }
}

/// Put `fires` in the live GUI host's `pending` as an alarm wake, for its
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
  state.pending.push(Wake::alarms(fires));
  Ok(())
}

/// Emit `wake` into the background entry's engine `exec` on `sol:events`
/// as `{ reason, data }` (data a plain object of strings), sticky: the one
/// wake of the run, read at subscribe. Its fires go out once the top level
/// ran (`windowless_host::run_engine`).
pub(crate) fn emit_sticky_wake(exec: &ExecHandle, wake: &Wake) {
  let wake = wake.clone();
  exec.exec(move |ctx| match wake_event(&ctx, &wake) {
    Ok(event) => flux::emit_sticky(&ctx, "wake", event),
    Err(e) => log::error!("[sol] the wake event could not be built: {e}"),
  });
}

/// Notify the GUI's engine `exec` of `wake`: a plain `wake` (a late
/// subscriber must not get an old wake), then one plain `alarm` per fire.
/// With `keep_fires`, fires the engine never got (it ended first, a
/// reload) wait in `pending` for the next engine. Called without the GUI
/// lock held.
fn notify(exec: &ExecHandle, wake: &Wake, keep_fires: bool) {
  let mut wake = wake.clone();
  let keep = if keep_fires { Keep::Gui } else { Keep::No };
  let fires = Undelivered::new(std::mem::take(&mut wake.fires), keep);
  exec.exec(move |ctx| {
    match wake_event(&ctx, &wake) {
      Ok(event) => flux::emit_event(&ctx, "wake", event),
      Err(e) => log::error!("[sol] the wake event could not be built: {e}"),
    }
    emit_fires(&ctx, fires.fires());
    fires.delivered();
  });
}

/// Emit one plain `alarm` event per fire, `{ id, at, data }`.
pub(crate) fn emit_fires(ctx: &flux::rquickjs::Ctx<'_>, fires: &[Fire]) {
  for fire in fires {
    match fire_event(ctx, fire) {
      Ok(event) => flux::emit_event(ctx, ALARM_REASON, event),
      Err(e) => log::error!("[sol] the alarm event could not be built: {e}"),
    }
  }
}

fn fire_event<'js>(ctx: &flux::rquickjs::Ctx<'js>, fire: &Fire) -> flux::rquickjs::Result<flux::rquickjs::Object<'js>> {
  let event = flux::rquickjs::Object::new(ctx.clone())?;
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

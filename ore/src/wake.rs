//! Scheduled wakes: the app asks to be woken at a time, once or
//! repeating, window or not. Time is the first trigger of a wake (push,
//! sync and a boot come later as triggers of the same kind). One contract,
//! the schedule as data (`schedule.rs`), kept in a file the host names
//! (`open`), and one arm per platform that asks the OS (or a timer) to fire
//! it. Android implements a scheduled wake with AlarmManager and calls it
//! an alarm; the app-facing names here are wakes.
//!
//! - A wake has an app-chosen `id` (a second `set` with the same id
//!   replaces it), a time `at` (epoch ms, wall clock), an optional repeat
//!   `every` (ms; the next `at` is the previous one plus whole periods, so
//!   the phase holds and the periods that passed are skipped), a string
//!   `data`, and `exact` as asked.
//! - A fire is pushed to one pending queue (`Fire`, with the `at` it was due
//!   at), persisted with the records. Every delivery path pushes into it or
//!   drains it: the OS's fire (`fired`), a boot or a permission change
//!   (`rearm`), the desktop timer (the sink, `on_fire`), and the host start
//!   (`open`: a record whose `at` passed while nothing ran is a missed fire,
//!   pending with its original `at`). The host drains it (`take_pending`)
//!   into the app as `wake` events. A listed record is `missed` while its
//!   fire waits.
//! - A record's `exact` as the app reads it is what the arm got
//!   (`Record::armed_exact`), never a promise.
//! - The file is rewritten whole on every change. Two processes of one app
//!   share it last-writer-wins: the desktop windowless and GUI runs of one
//!   app are not expected to run at once (on Android the receiver and the
//!   activity share one process, so one schedule).
//!
//! Per platform:
//! - Android: AlarmManager through `SolidRTContext.wakeSet`/`wakeCancel`
//!   (application context, so a windowless process schedules too):
//!   `setExactAndAllowWhileIdle` when exact was asked and the exact-wake
//!   permission (`crate::permission::Permission::ExactWake`) is granted,
//!   else `setAndAllowWhileIdle`. The PendingIntent targets the app's own
//!   non-exported wake receiver; its request code is `request_code(id)`.
//!   AlarmManager forgets everything at a reboot: the boot broadcast
//!   re-arms (`rearm`). `set` with `exact` asked and the permission not
//!   granted arms inexact at once, asks for it (the settings screen), and
//!   re-arms exact in the answer.
//! - The desktops: no OS scheduler. A timer thread (`ore-wake`) fires the
//!   records while the process runs (always exact); nothing fires while it
//!   is down, and the next start delivers what was missed (`open`).
//! - iOS: no arm yet (`Unavailable`). Its arm will submit a
//!   `BGAppRefreshTaskRequest` with `earliestBeginDate = at`, record
//!   `armed_exact = false` (the OS picks the time; the exact-wake
//!   permission reads denied there), and report the fire through `fired`
//!   in the app's own process. Nothing in the record, the fire or the file
//!   is Android-shaped: the request code is derived, never stored.
//!
//! Availability (`availability`): Available on Android and the desktops
//! (with the desktop meaning above), Unavailable where no arm exists.
//!
//! Internal wakes: a wake whose id starts with `crate::notify::WAKE_PREFIX`
//! belongs to ore itself (a timed notification's delivery). The app cannot
//! set or clear one (`Invalid`), `list` hides them, and their fires never
//! reach the pending queue: every call that fires them (`fired`, `open`,
//! `rearm`, the desktop timer) hands them to `crate::notify::due` once this
//! module's lock is released (`route_internal`). They share everything else
//! with the app's wakes: the arm, the file, the re-arm at a boot, the
//! missed rule. A tap on a notification is pushed into the pending queue
//! with the same prefix (`push_fire`), so it reaches the host as a fire.
//!
//! `Session` is the session an embedder keeps per engine (the
//! `link::Session` shape): a session set to record only keeps a schedule of
//! its own in memory, arms nothing, writes nothing, and answers every set
//! with `exact` as asked, as a test host's engine does.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::availability::{self, Availability, Facility};
use crate::permission::{self, Permission, PermissionState};

mod schedule;

#[cfg(target_os = "android")]
mod android;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;

#[cfg(target_os = "android")]
use android as arm;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use desktop as arm;

#[cfg(test)]
pub(crate) use schedule::next_at;
pub(crate) use schedule::Schedule;
pub use schedule::{request_code, Fire, Record, ScheduledWake};

/// The schedule's file in the dir the host names.
const FILE_NAME: &str = "wakes.json";
/// Where a schedule file that does not parse is moved, beside it.
const BROKEN_FILE_NAME: &str = "wakes.json.broken";
/// The file a write goes to before it replaces the schedule's, with the
/// process id between the two parts, so two processes never write the same
/// temp file.
const TEMP_FILE_PREFIX: &str = "wakes.json.";
const TEMP_FILE_SUFFIX: &str = ".tmp";

/// Why a wake call did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WakeError {
  /// This platform has no wake arm.
  Unavailable,
  /// No host opened a schedule in this process (no storage).
  NotOpen,
  /// The wake is not well-formed; the text says what.
  Invalid(String),
  /// The platform refused or failed.
  Failed(String),
}

impl std::fmt::Display for WakeError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      WakeError::Unavailable => f.write_str("no wakes on this platform"),
      WakeError::NotOpen => f.write_str("no wake schedule is open in this process"),
      WakeError::Invalid(message) | WakeError::Failed(message) => f.write_str(message),
    }
  }
}

/// What a set is answered through, once, from the thread it finished on.
pub type WakeResponder = Box<dyn FnOnce(Result<Record, WakeError>) + Send>;

/// What a set runs once the caller no longer waits on the schedule (see
/// `set`), from the thread that got there.
pub type WakeStored = Box<dyn FnOnce() + Send>;

/// The process schedule and the dir its file is in.
struct Store {
  dir: PathBuf,
  schedule: Schedule,
}

static STATE: Mutex<Option<Store>> = Mutex::new(None);

/// What the host runs when fires are pending (`on_fire`).
type Sink = Arc<dyn Fn() + Send + Sync>;

static SINK: Mutex<Option<Sink>> = Mutex::new(None);

fn state() -> MutexGuard<'static, Option<Store>> {
  STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this platform schedules wakes (see the module doc).
pub fn availability() -> Availability {
  availability::of(Facility::Wake)
}

/// The first answer, run once by `crate::availability`.
pub(crate) fn probe() -> Availability {
  if cfg!(target_os = "ios") {
    Availability::Unavailable
  } else {
    Availability::Available
  }
}

/// The wall clock in epoch ms, the contract's time.
pub(crate) fn now_ms() -> i64 {
  SystemTime::now().duration_since(UNIX_EPOCH).map(|since| since.as_millis() as i64).unwrap_or(0)
}

/// Open the schedule at `dir/wakes.json` (a host concern, before any JS):
/// load it (a file that does not parse is moved aside, logged, and the
/// schedule starts empty), turn every record due now into a pending fire
/// (advanced or removed), arm every record on the platform, persist. Then,
/// when fires wait, signal the sink (`on_fire`). A second open of the same
/// dir only signals the sink when fires wait (a host that starts after a
/// run in the same process requeued them); another dir replaces the
/// schedule. The error is the
/// file's read error; nothing is open then.
pub fn open(dir: &Path) -> Result<(), String> {
  open_with(dir, true)
}

/// `open` without the sink's signal: for a caller about to drain the
/// queue itself (the Android receiver's trigger takes every waiting fire
/// into its own wake), so the fires that wait ride that one wake instead
/// of a second delivery.
pub fn open_quiet(dir: &Path) -> Result<(), String> {
  open_with(dir, false)
}

fn open_with(dir: &Path, signal_pending: bool) -> Result<(), String> {
  let (pending, internal) = {
    let mut state = state();
    if let Some(store) = state.as_ref().filter(|store| store.dir == dir) {
      // Already open (the Android receiver and the activity share one
      // process): what waits now (a run that yielded requeued its fires)
      // goes to the host that opens it again.
      (store.schedule.has_pending(), Vec::new())
    } else {
      let path = dir.join(FILE_NAME);
      let schedule = match std::fs::read_to_string(&path) {
        Ok(text) => Schedule::decode(&text).unwrap_or_else(|e| {
          let aside = dir.join(BROKEN_FILE_NAME);
          log::warn!("[ore] The wake schedule {} does not parse ({e}); moved to {}", path.display(), aside.display());
          if let Err(e) = std::fs::rename(&path, &aside) {
            log::warn!("[ore] The broken wake schedule could not be moved: {e}");
          }
          Schedule::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Schedule::default(),
        Err(e) => return Err(format!("the wake schedule {} cannot be read: {e}", path.display())),
      };
      let mut store = Store { dir: dir.to_path_buf(), schedule };
      store.schedule.fire_due(now_ms());
      arm_all(&mut store.schedule);
      persist(&store);
      let pending = store.schedule.has_pending();
      let internal = store.schedule.take_internal();
      *state = Some(store);
      (pending, internal)
    }
  };
  route_internal(internal);
  if pending && signal_pending {
    signal();
  }
  Ok(())
}

/// Set `wake` in the process schedule. `stored` runs once, when the
/// caller no longer waits on the schedule: the wake is stored and armed,
/// or the set failed (then before `respond`). `respond` answers with the
/// record as stored, `armed_exact` what the arm got: validated first
/// (`Invalid`, the internal prefix included), refused where wakes are
/// `Unavailable` and with no schedule open (`NotOpen`).
///
/// With `exact` asked and the exact-wake permission not granted, the
/// wake is stored and armed inexact at once (`stored` runs), then the
/// permission is asked for. The answer re-reads the record by id, so the
/// latest set wins: when that record still asks for exact and the answer
/// is granted, it is re-armed exact; `respond` answers with the record as
/// it is then, or with `Failed` when a clear removed it meanwhile (the
/// clear won, as `list` shows). Android answers at the next return to the
/// foreground; a process that ends before it never answers, and the wake
/// stays stored and armed inexact.
pub fn set(wake: ScheduledWake, stored: WakeStored, respond: WakeResponder) {
  let id = wake.id.clone();
  let first = refuse_internal(&id).and_then(|()| store_now(wake));
  stored();
  match first {
    Err(e) => respond(Err(e)),
    Ok((record, false)) => respond(Ok(record)),
    Ok((_, true)) => ask_exact(id, respond),
  }
}

/// Set an internal wake (`crate::notify`'s): `set` without the prefix
/// refusal, answered with the record as stored now. When it asks for exact
/// and the exact-wake permission is not granted, it is armed inexact, and
/// with `may_ask` the permission is asked for as `set` does; a grant
/// re-arms it exact, and nobody waits on that answer. Without `may_ask`
/// nothing is asked: the caller has another screen up and sets the wake
/// again with `may_ask` once that one is answered.
pub(crate) fn set_internal(wake: ScheduledWake, may_ask: bool) -> Result<Record, WakeError> {
  let id = wake.id.clone();
  let (record, asks_exact) = store_now(wake)?;
  if asks_exact && may_ask {
    let answer_id = id.clone();
    ask_exact(
      id,
      Box::new(move |answer| {
        if let Err(e) = answer {
          log::warn!("[ore] Internal wake \"{answer_id}\" was not re-armed exact: {e}");
        }
      }),
    );
  }
  Ok(record)
}

/// Validate `wake`, then store and arm it: exact when it asks and the
/// exact-wake permission is granted, else inexact. The record as stored,
/// and whether the exact-wake permission is still to be asked for.
fn store_now(wake: ScheduledWake) -> Result<(Record, bool), WakeError> {
  validate(&wake)?;
  if availability() == Availability::Unavailable {
    return Err(WakeError::Unavailable);
  }
  if state().is_none() {
    return Err(WakeError::NotOpen);
  }
  let exact_allowed = !wake.exact || permission::state(Permission::ExactWake) == PermissionState::Granted;
  let record = arm_and_store(wake, exact_allowed)?;
  Ok((record, !exact_allowed))
}

/// Ask for the exact-wake permission for the record `id`, and answer
/// `respond` with the record as the answer leaves it (`answer_exact`).
fn ask_exact(id: String, respond: WakeResponder) {
  // The answer runs once; the slot lets the path below answer when the
  // request could not be made at all.
  let waiting = Arc::new(Mutex::new(Some(respond)));
  let answered = waiting.clone();
  let answer_id = id.clone();
  let asked = permission::request(Permission::ExactWake, move |state| {
    if let Some(respond) = answered.lock().unwrap_or_else(PoisonError::into_inner).take() {
      respond(answer_exact(&answer_id, state == PermissionState::Granted));
    }
  });
  if let Err(e) = asked {
    log::warn!("[ore] The exact-wake permission could not be asked for ({e}); wake \"{id}\" stays inexact");
    if let Some(respond) = waiting.lock().unwrap_or_else(PoisonError::into_inner).take() {
      respond(answer_exact(&id, false));
    }
  }
}

/// The exact-wake answer for the record `id` of the process schedule
/// (see `settle_exact`).
fn answer_exact(id: &str, granted: bool) -> Result<Record, WakeError> {
  let mut state = state();
  let Some(store) = state.as_mut() else {
    return Err(WakeError::NotOpen);
  };
  let answer = settle_exact(&mut store.schedule, id, granted, arm::arm);
  persist(store);
  answer
}

/// The exact-wake permission answered for the record `id`: the record as
/// it is now (the latest set wins), re-armed through `arm` when it still
/// asks for exact and the answer is granted; `Failed` when a clear removed
/// it meanwhile.
pub(crate) fn settle_exact(
  schedule: &mut Schedule,
  id: &str,
  granted: bool,
  arm: impl Fn(&ScheduledWake) -> Result<bool, String>,
) -> Result<Record, WakeError> {
  let Some(stored) = schedule.get(id) else {
    return Err(WakeError::Failed(format!("wake \"{id}\" was cleared while the exact-wake permission was asked")));
  };
  let wake = stored.wake.clone();
  if granted && wake.exact {
    match arm(&wake) {
      Ok(armed_exact) => schedule.note_armed(id, armed_exact),
      Err(e) => log::warn!("[ore] Scheduled wake \"{id}\" could not be re-armed exact: {e}"),
    }
  }
  schedule.record(id).ok_or_else(|| WakeError::Failed("the wake was not stored".to_string()))
}

/// Remove the record `id` and cancel it on the platform: true when there
/// was one. A fire of it that waits still reaches the app. An id with the
/// internal prefix is refused (`Invalid`).
pub fn clear(id: &str) -> Result<bool, WakeError> {
  refuse_internal(id)?;
  clear_internal(id)
}

/// `clear` without the prefix refusal: for `crate::notify`'s internal
/// wakes.
pub(crate) fn clear_internal(id: &str) -> Result<bool, WakeError> {
  let mut state = state();
  let Some(store) = state.as_mut() else {
    return Err(WakeError::NotOpen);
  };
  let Some(wake) = store.schedule.clear(id) else {
    return Ok(false);
  };
  arm::disarm(&wake);
  persist(store);
  Ok(true)
}

/// Every record the app set, in the order they were first set (the
/// internal wakes are not listed).
pub fn list() -> Result<Vec<Record>, WakeError> {
  state().as_ref().map(|store| store.schedule.records_visible()).ok_or(WakeError::NotOpen)
}

/// The internal wake `id` as stored now (its `at` advanced past a fire),
/// or None when there is none.
pub(crate) fn internal_wake(id: &str) -> Option<ScheduledWake> {
  state().as_ref().and_then(|store| store.schedule.get(id)).map(|stored| stored.wake.clone())
}

/// The OS says `id` fired, due at `at` (the Android intent): the fire is
/// pushed (an internal one routed to its owner), a repeat advanced and
/// re-armed, a once wake removed, the file written. A second report of the
/// same fire changes nothing.
pub fn fired(id: &str, at: i64) {
  let internal = {
    let mut state = state();
    let Some(store) = state.as_mut() else {
      log::warn!("[ore] Scheduled wake \"{id}\" fired with no schedule open; it is not recorded");
      return;
    };
    // An OS that fires a moment early still fires this `at`.
    let now = now_ms().max(at);
    if let Some(next) = store.schedule.fired(id, now) {
      arm_one(&mut store.schedule, &next);
    }
    persist(store);
    store.schedule.take_internal()
  };
  route_internal(internal);
}

/// Re-arm every record (a boot, the exact-wake permission changed); the
/// exact-wake permission is read afresh, and the records due now become
/// pending fires first.
pub fn rearm() {
  // The exact-wake permission may be what changed: its state is read
  // afresh before the arms read it.
  permission::refresh(Permission::ExactWake);
  let internal = {
    let mut state = state();
    let Some(store) = state.as_mut() else {
      log::warn!("[ore] No wake schedule is open; nothing to re-arm");
      return;
    };
    store.schedule.fire_due(now_ms());
    arm_all(&mut store.schedule);
    persist(store);
    store.schedule.take_internal()
  };
  route_internal(internal);
}

/// The fires that wait, oldest first, taken (and the file written).
pub fn take_pending() -> Vec<Fire> {
  let mut state = state();
  let Some(store) = state.as_mut() else {
    return Vec::new();
  };
  let fires = store.schedule.take_pending();
  if !fires.is_empty() {
    persist(store);
  }
  fires
}

/// Whether a fire waits.
pub fn has_pending() -> bool {
  state().as_ref().is_some_and(|store| store.schedule.has_pending())
}

/// Put `fires` back in front of what waits: a delivery that no host took.
/// With no schedule open they cannot be kept, which is logged.
pub fn requeue(fires: Vec<Fire>) {
  if fires.is_empty() {
    return;
  }
  let mut state = state();
  let Some(store) = state.as_mut() else {
    log::warn!("[ore] {} wake fires cannot wait: no schedule is open", fires.len());
    return;
  };
  store.schedule.requeue(fires);
  persist(store);
}

/// Push `fire` behind what waits, write the file and signal the sink: a
/// fire no record made (a tap on a notification, `crate::notify::tapped`).
/// With no schedule open it cannot wait, which is logged.
pub(crate) fn push_fire(fire: Fire) {
  {
    let mut state = state();
    let Some(store) = state.as_mut() else {
      log::warn!("[ore] The fire \"{}\" cannot wait: no wake schedule is open", fire.id);
      return;
    };
    store.schedule.push(fire);
    persist(store);
  }
  signal();
}

/// Close the process schedule (its file stays): for an embedder's tests,
/// which open one in a temp dir and must leave the process as they found
/// it. No host calls this.
#[doc(hidden)]
pub fn close() {
  *state() = None;
}

/// What runs when fires are pending: the desktop timer's fires, and an
/// `open` that found missed ones. Set once per process by the host; a
/// later call replaces it. Runs on the thread that found the fires, with
/// no lock of this module held.
pub fn on_fire(sink: impl Fn() + Send + Sync + 'static) {
  *SINK.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(sink));
}

/// Hand the fires of internal wakes to their owner, with no lock of this
/// module held (the owner reads the schedule again).
fn route_internal(fires: Vec<Fire>) {
  for fire in fires {
    crate::notify::due(fire);
  }
}

/// Whether `id` is an internal wake's (see the module doc).
pub(crate) fn is_internal(id: &str) -> bool {
  id.starts_with(crate::notify::WAKE_PREFIX)
}

/// `Invalid` for an app's id with the internal prefix.
fn refuse_internal(id: &str) -> Result<(), WakeError> {
  if is_internal(id) {
    return Err(WakeError::Invalid(format!("the id prefix \"{}\" is reserved", crate::notify::WAKE_PREFIX)));
  }
  Ok(())
}

/// Run the sink, if one is set.
fn signal() {
  let sink = SINK.lock().unwrap_or_else(PoisonError::into_inner).clone();
  if let Some(sink) = sink {
    sink();
  }
}

/// The desktop timer's turn: every record due now fires, repeats are
/// re-armed, the file written, and the sink signalled when fires wait.
#[cfg_attr(any(target_os = "android", target_os = "ios"), allow(dead_code))]
pub(crate) fn fire_due_now() {
  let (pending, internal) = {
    let mut state = state();
    let Some(store) = state.as_mut() else {
      return;
    };
    let advanced = store.schedule.fire_due(now_ms());
    let internal = store.schedule.take_internal();
    let fired = !advanced.is_empty() || !internal.is_empty() || store.schedule.has_pending();
    for wake in &advanced {
      arm_one(&mut store.schedule, wake);
    }
    if fired {
      persist(store);
    }
    (store.schedule.has_pending(), internal)
  };
  route_internal(internal);
  if pending {
    signal();
  }
}

/// The earliest `at` of the open schedule, for the desktop timer.
#[cfg_attr(any(target_os = "android", target_os = "ios"), allow(dead_code))]
pub(crate) fn next_due() -> Option<i64> {
  state().as_ref().and_then(|store| store.schedule.next_due())
}

/// The wake's shape: a non-empty id, `at` not before the epoch, a repeat
/// above zero.
fn validate(wake: &ScheduledWake) -> Result<(), WakeError> {
  if wake.id.is_empty() {
    return Err(WakeError::Invalid("the id must not be empty".to_string()));
  }
  if wake.at < 0 {
    return Err(WakeError::Invalid("at must not be before the epoch".to_string()));
  }
  if wake.every.is_some_and(|every| every <= 0) {
    return Err(WakeError::Invalid("every must be above zero".to_string()));
  }
  Ok(())
}

/// Arm `wake` on the platform (exact only when it asks and `allow_exact`)
/// and store it, `exact` as asked, with what the arm got; the stored
/// record, or the arm's refusal (the schedule unchanged).
fn arm_and_store(wake: ScheduledWake, allow_exact: bool) -> Result<Record, WakeError> {
  let mut state = state();
  let Some(store) = state.as_mut() else {
    return Err(WakeError::NotOpen);
  };
  let armed = ScheduledWake { exact: wake.exact && allow_exact, ..wake.clone() };
  let armed_exact = arm::arm(&armed).map_err(WakeError::Failed)?;
  let id = wake.id.clone();
  // The same id is the same PendingIntent: the arm above replaced the
  // previous one, so nothing is left to cancel.
  store.schedule.set(wake, armed_exact);
  persist(store);
  store.schedule.record(&id).ok_or_else(|| WakeError::Failed("the wake was not stored".to_string()))
}

/// Arm every record, noting what each arm got; a refusal is logged and
/// leaves the record as it was.
fn arm_all(schedule: &mut Schedule) {
  for wake in schedule.wakes() {
    arm_one(schedule, &wake);
  }
}

fn arm_one(schedule: &mut Schedule, wake: &ScheduledWake) {
  match arm::arm(wake) {
    Ok(armed_exact) => schedule.note_armed(&wake.id, armed_exact),
    Err(e) => log::warn!("[ore] Scheduled wake \"{}\" could not be armed: {e}", wake.id),
  }
}

/// Write the schedule to its file: a temp file, then a rename over the
/// old one. A failure is logged; the schedule in memory stays.
fn persist(store: &Store) {
  let temp = store.dir.join(format!("{TEMP_FILE_PREFIX}{}{TEMP_FILE_SUFFIX}", std::process::id()));
  let written = std::fs::create_dir_all(&store.dir)
    .and_then(|()| std::fs::write(&temp, store.schedule.encode()))
    .and_then(|()| std::fs::rename(&temp, store.dir.join(FILE_NAME)));
  if let Err(e) = written {
    log::warn!("[ore] The wake schedule could not be written to {}: {e}", store.dir.display());
  }
}

/// The wake session of one engine (see the module doc).
pub struct Session {
  record_only: AtomicBool,
  private: Mutex<Schedule>,
}

impl Session {
  pub fn new() -> Arc<Session> {
    Arc::new(Session { record_only: AtomicBool::new(false), private: Mutex::new(Schedule::default()) })
  }

  /// Never reach the platform or the file in this session: the wakes live
  /// in a schedule of the session's own, armed nowhere, each answered with
  /// `exact` as asked (a test host's engine, a render).
  pub fn set_record_only(&self) {
    self.record_only.store(true, Ordering::Relaxed);
  }

  pub fn is_record_only(&self) -> bool {
    self.record_only.load(Ordering::Relaxed)
  }

  fn private(&self) -> MutexGuard<'_, Schedule> {
    self.private.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Set `wake` (see `set`); a record-only session stores it in its own
  /// schedule and answers at once.
  pub fn set(&self, wake: ScheduledWake, stored: WakeStored, respond: WakeResponder) {
    if !self.is_record_only() {
      return set(wake, stored, respond);
    }
    stored();
    if let Err(e) = refuse_internal(&wake.id).and_then(|()| validate(&wake)) {
      return respond(Err(e));
    }
    let id = wake.id.clone();
    let exact = wake.exact;
    let record = {
      let mut private = self.private();
      private.set(wake, exact);
      private.record(&id)
    };
    respond(record.ok_or_else(|| WakeError::Failed("the wake was not stored".to_string())))
  }

  /// Remove the record `id` (see `clear`).
  pub fn clear(&self, id: &str) -> Result<bool, WakeError> {
    if !self.is_record_only() {
      return clear(id);
    }
    refuse_internal(id)?;
    Ok(self.private().clear(id).is_some())
  }

  /// Every record the app set (see `list`).
  pub fn list(&self) -> Result<Vec<Record>, WakeError> {
    if !self.is_record_only() {
      return list();
    }
    Ok(self.private().records_visible())
  }
}

/// No arm on iOS yet: it comes with the iOS target (see the module doc).
#[cfg(target_os = "ios")]
mod arm {
  pub(super) fn arm(_wake: &super::ScheduledWake) -> Result<bool, String> {
    Err(super::WakeError::Unavailable.to_string())
  }
  pub(super) fn disarm(_wake: &super::ScheduledWake) {}
}

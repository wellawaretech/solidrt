//! Notifications: what the OS shows the person on the app's behalf, now or
//! at a time, once or repeating, and the tap that comes back. `crate::wake`
//! is the OS running the app's code; this is the OS presenting something.
//! One contract, the records as data (`store.rs`), kept in a file the host
//! names (`open`), and one arm per platform that posts and cancels.
//!
//! - A notification has an app-chosen `id` (a second `set` with the same
//!   id replaces it, and a shown one is updated in place), a `title`, a
//!   `body`, an optional time `at` (epoch ms; absent posts now) and repeat
//!   `every` (ms, the wake's arithmetic: the phase holds, the periods that
//!   passed are skipped), a `sound` from a vocabulary (`Sound`), up to
//!   `MAX_ACTIONS` actions, a `kind` and `quiet`.
//! - Timed delivery is an internal wake (`crate::wake`, the id prefixed
//!   with `WAKE_PREFIX`): its fire is routed here (`due`), which posts and
//!   then drops a once record or follows a repeat's next `at`. So a
//!   notification shares the wake's arm, file, re-arm at a boot and missed
//!   rule: one missed while nothing ran posts once, late, at the next start
//!   or boot. Only a timed notification is stored; one with no `at` posts
//!   at once and leaves nothing behind. A shown notification is not
//!   tracked: `list` holds what waits for its time, and `clear` always
//!   takes a shown one down too.
//! - A tap on the body or an action is pushed into the wake's pending
//!   queue as a fire (`tapped`: the id with the prefix, the action id as
//!   the data, empty for the body), so it reaches the app through the
//!   wake's delivery and every guard it has.
//! - `kind` alarm is an alarm clock where the platform grants it: the
//!   record's `kind` is what the platform presents now
//!   (`presented_kind`): an alarm only with the alarm permission
//!   (`crate::permission::Permission::Alarm`, the lock-screen presentation)
//!   and the exact-wake permission (the alarm clock's arm) both granted,
//!   else a notification. A degraded alarm keeps its sound and, on
//!   Android, the alarm channel. A notification set with `ask_alarm`
//!   false (the project does not declare the permissions) never asks for
//!   either and is presented degraded.
//! - At most one system screen is up per answer: while the alarm
//!   permission is asked for, the alarm's internal wake is armed without
//!   asking for exact; a grant re-arms it, and that asks for the
//!   exact-wake permission when it is not granted. A refusal leaves it
//!   inexact until a later set.
//! - `quiet` suppresses a notification due while the app is in the
//!   foreground, which ore learns from the lifecycle transitions
//!   (`on_lifecycle`). Only Android and iOS report them: on the desktops
//!   `quiet` does nothing, and an app that wants it there skips the call
//!   while its window has focus, which it knows. Before the first
//!   transition ore reads background.
//! - The `notify` permission (`crate::permission::Permission::Notify`):
//!   `set` asks for it when it reads `Prompt` and answers `NotAllowed` when
//!   it reads `Denied` then; nothing is stored or posted.
//! - The file is rewritten whole on every change, last-writer-wins between
//!   two processes of one app, as the wake schedule's.
//!
//! Per platform:
//! - Android: NotificationManager, one channel per kind and sound, the
//!   alarm clock (`setAlarmClock`) for a presented alarm and its
//!   full-screen intent; the tap reaches the wake receiver or the activity.
//!   Available.
//! - Linux and the BSDs: `org.freedesktop.Notifications` on the session
//!   bus, from a thread of its own (`linux.rs`). `Unknown` until its first
//!   connection settles it: `Available` when a notification server
//!   answers, `Unavailable` on a session without one (a server). Timed
//!   notifications post while the process runs (the wake's desktop timer).
//! - iOS (no arm yet, `Unavailable`): `UNUserNotificationCenter`, whose
//!   authorization is the `notify` permission; a calendar or interval
//!   trigger schedules itself; the actions are a category; a tap arrives
//!   in the app's own process and calls `tapped`. The alarm kind is
//!   AlarmKit (iOS 26), whose authorization is the `alarm` permission.
//! - macOS (no arm yet, `Unavailable`): `UNUserNotificationCenter` needs a
//!   bundle identity, which a bare executable has not.
//! - Windows (no arm yet, `Unavailable`): toasts need an AUMID and a COM
//!   activator for the actions, which come with a packed identity.
//!
//! `Session` is the session an embedder keeps per engine (the
//! `link::Session` shape): every notification set through it is logged
//! (`requested`), and a session set to record only keeps a store of its
//! own in memory, posts nothing, arms nothing, writes nothing, and answers
//! every set with `kind` as asked (`Notification::asked_kind`), as a test
//! host's engine does.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::availability::{self, Availability, Facility};
use crate::lifecycle::Lifecycle;
use crate::permission::{self, Permission, PermissionState};
use crate::wake::{self, Fire, ScheduledWake, WakeError};

mod store;

// The unit tests post through a recording arm (`test_arm`); the Linux
// arm's thread is still what `probe` starts.
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "android", target_os = "ios")))]
#[cfg_attr(test, allow(dead_code))]
mod linux;

#[cfg(all(
  not(test),
  not(any(target_os = "windows", target_os = "macos", target_os = "android", target_os = "ios"))
))]
use linux as arm;

#[cfg(target_os = "android")]
#[cfg_attr(test, allow(dead_code))]
mod android;

#[cfg(all(not(test), target_os = "android"))]
use android as arm;

#[cfg(test)]
use test_arm as arm;

pub(crate) use store::{presented_kind, validate, Store};
pub use store::{Action, Kind, Notification, Record, Sound, MAX_ACTIONS};

/// The id prefix of the internal wakes that deliver timed notifications,
/// and of the fires a tap pushes into the wake queue: reserved, so no app
/// wake and no notification id carries it.
pub const WAKE_PREFIX: &str = "notify:";

/// How many notifications a session's log keeps, the newest last: what a
/// test or an agent reads back, without an app that notifies often growing
/// it.
pub(crate) const REQUESTED_LOG_CAP: usize = 64;

/// The store's file in the dir the host names.
const FILE_NAME: &str = "notifications.json";
/// Where a store file that does not parse is moved, beside it.
const BROKEN_FILE_NAME: &str = "notifications.json.broken";
/// The file a write goes to before it replaces the store's, with the
/// process id between the two parts, so two processes never write the same
/// temp file.
const TEMP_FILE_PREFIX: &str = "notifications.json.";
const TEMP_FILE_SUFFIX: &str = ".tmp";

/// Why a notification call did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotifyError {
  /// This platform has no notification arm, or its server is gone.
  Unavailable,
  /// The person denied the `notify` permission.
  NotAllowed,
  /// No host opened a store in this process (no storage).
  NotOpen,
  /// The notification is not well-formed; the text says what.
  Invalid(String),
  /// The platform refused or failed.
  Failed(String),
}

impl std::fmt::Display for NotifyError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      NotifyError::Unavailable => f.write_str("no notifications on this platform"),
      NotifyError::NotAllowed => f.write_str("the notify permission is denied"),
      NotifyError::NotOpen => f.write_str("no notification store is open in this process"),
      NotifyError::Invalid(message) | NotifyError::Failed(message) => f.write_str(message),
    }
  }
}

impl From<WakeError> for NotifyError {
  fn from(error: WakeError) -> NotifyError {
    match error {
      WakeError::Unavailable => NotifyError::Unavailable,
      WakeError::NotOpen => NotifyError::NotOpen,
      WakeError::Invalid(message) => NotifyError::Invalid(message),
      WakeError::Failed(message) => NotifyError::Failed(message),
    }
  }
}

/// What a set is answered through, once, from the thread it finished on.
pub type NotifyResponder = Box<dyn FnOnce(Result<Record, NotifyError>) + Send>;

/// What a set runs once the caller no longer waits on the store (see
/// `set`), from the thread that got there.
pub type NotifyStored = Box<dyn FnOnce() + Send>;

/// The process store and the dir its file is in.
struct Open {
  dir: PathBuf,
  store: Store,
}

static STATE: Mutex<Option<Open>> = Mutex::new(None);

/// Whether the app is in the foreground, as the lifecycle transitions
/// last said (see the module doc).
static FOREGROUND: AtomicBool = AtomicBool::new(false);

fn state() -> MutexGuard<'static, Option<Open>> {
  STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this platform shows notifications (see the module doc).
pub fn availability() -> Availability {
  availability::of(Facility::Notify)
}

/// The first answer, run once by `crate::availability`: Android
/// `Available`; Linux and the BSDs `Unknown`, and the notification thread
/// started to settle it; `Unavailable` where no arm exists.
pub(crate) fn probe() -> Availability {
  #[cfg(target_os = "android")]
  {
    Availability::Available
  }
  #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "android", target_os = "ios")))]
  {
    linux::start();
    Availability::Unknown
  }
  #[cfg(any(target_os = "windows", target_os = "macos", target_os = "ios"))]
  {
    Availability::Unavailable
  }
}

/// Open the store at `dir/notifications.json` (a host concern, before any
/// JS, and before the wake schedule opens: a missed fire the wake's open
/// routes here needs the store). A file that does not parse is moved
/// aside, logged, and the store starts empty. The internal wakes are the
/// wake schedule's (its file keeps them and its open re-arms them), so
/// nothing is armed here. A second open of the same dir changes nothing;
/// another dir replaces the store. The error is the file's read error;
/// nothing is open then.
pub fn open(dir: &Path) -> Result<(), String> {
  let mut state = state();
  if state.as_ref().is_some_and(|open| open.dir == dir) {
    return Ok(());
  }
  let path = dir.join(FILE_NAME);
  let store = match std::fs::read_to_string(&path) {
    Ok(text) => Store::decode(&text).unwrap_or_else(|e| {
      let aside = dir.join(BROKEN_FILE_NAME);
      log::warn!("[ore] The notification store {} does not parse ({e}); moved to {}", path.display(), aside.display());
      if let Err(e) = std::fs::rename(&path, &aside) {
        log::warn!("[ore] The broken notification store could not be moved: {e}");
      }
      Store::default()
    }),
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Store::default(),
    Err(e) => return Err(format!("the notification store {} cannot be read: {e}", path.display())),
  };
  *state = Some(Open { dir: dir.to_path_buf(), store });
  Ok(())
}

/// Close the process store (its file stays): for an embedder's tests,
/// which open one in a temp dir and must leave the process as they found
/// it. No host calls this.
#[doc(hidden)]
pub fn close() {
  *state() = None;
}

/// Set `notification`: post it now (no `at`) or store it and set its
/// internal wake. `stored` runs once, when the caller no longer waits on
/// the store: the notification is posted or stored and armed, the set
/// failed (then before `respond`), or a permission is being asked for.
/// `respond` answers with the record, `kind` as presented: validated first
/// (`Invalid`), refused where notifications are `Unavailable`, with no
/// store open (`NotOpen`), and with the `notify` permission denied
/// (`NotAllowed`).
///
/// The `notify` permission reading `Prompt` is asked for first; a grant
/// goes on, anything else answers `NotAllowed` with nothing stored. A
/// request that cannot be made (no activity) answers by the state then.
///
/// With `kind` alarm and the alarm permission not granted, the
/// notification is delivered degraded at once, then the permission is
/// asked for. For a timed one the answer re-reads the record by id, so the
/// latest set wins: a grant re-arms its internal wake as the alarm clock,
/// and `respond` answers with the record as it is then, or with `Failed`
/// when a clear removed it meanwhile. One with no `at` was posted
/// degraded, and is answered as posted. The internal wake of an alarm asks
/// for exact, and with it the exact-wake permission, through
/// `crate::wake`'s own flow, once no alarm permission is being asked for
/// (see the module doc).
pub fn set(notification: Notification, stored: NotifyStored, respond: NotifyResponder) {
  let fail = |stored: NotifyStored, respond: NotifyResponder, error: NotifyError| {
    stored();
    respond(Err(error));
  };
  if let Err(e) = validate(&notification) {
    return fail(stored, respond, e);
  }
  if availability() == Availability::Unavailable {
    return fail(stored, respond, NotifyError::Unavailable);
  }
  if state().is_none() {
    return fail(stored, respond, NotifyError::NotOpen);
  }
  match permission::state(Permission::Notify) {
    PermissionState::Granted => set_allowed(notification, stored, respond),
    PermissionState::Denied => fail(stored, respond, NotifyError::NotAllowed),
    PermissionState::Prompt => {
      // Nothing is stored before the answer: the caller stops waiting now,
      // and the answer goes on or refuses.
      stored();
      let waiting = Arc::new(Mutex::new(Some((notification, respond))));
      let answered = waiting.clone();
      let asked = permission::request(Permission::Notify, move |state| {
        if let Some((notification, respond)) = answered.lock().unwrap_or_else(PoisonError::into_inner).take() {
          go_on_if_granted(notification, respond, state);
        }
      });
      if let Err(e) = asked {
        log::warn!("[ore] The notify permission could not be asked for ({e})");
        if let Some((notification, respond)) = waiting.lock().unwrap_or_else(PoisonError::into_inner).take() {
          go_on_if_granted(notification, respond, permission::state(Permission::Notify));
        }
      }
    }
  }
}

/// The `notify` permission answered: a grant goes on, anything else is
/// `NotAllowed`.
fn go_on_if_granted(notification: Notification, respond: NotifyResponder, state: PermissionState) {
  if state == PermissionState::Granted {
    set_allowed(notification, Box::new(|| {}), respond);
  } else {
    respond(Err(NotifyError::NotAllowed));
  }
}

/// `set` past the `notify` permission: deliver, then ask for the alarm
/// permission when an alarm lacks it (see `set`).
fn set_allowed(notification: Notification, stored: NotifyStored, respond: NotifyResponder) {
  let asks_alarm =
    notification.asked_kind() == Kind::Alarm && permission::state(Permission::Alarm) != PermissionState::Granted;
  // One system screen at a time: the exact-wake one waits for this answer.
  let delivered = deliver(notification, !asks_alarm);
  stored();
  let posted = match delivered {
    Ok(record) if asks_alarm => record,
    answer => return respond(answer),
  };
  let waiting = Arc::new(Mutex::new(Some(respond)));
  let answered = waiting.clone();
  let answer_posted = posted.clone();
  let asked = permission::request(Permission::Alarm, move |state| {
    if let Some(respond) = answered.lock().unwrap_or_else(PoisonError::into_inner).take() {
      respond(answer_alarm(answer_posted, state == PermissionState::Granted));
    }
  });
  if let Err(e) = asked {
    log::warn!(
      "[ore] The alarm permission could not be asked for ({e}); \"{}\" stays a notification",
      posted.notification.id
    );
    if let Some(respond) = waiting.lock().unwrap_or_else(PoisonError::into_inner).take() {
      respond(answer_alarm(posted, false));
    }
  }
}

/// The alarm permission answered for `posted` (see `set`).
fn answer_alarm(posted: Record, granted: bool) -> Result<Record, NotifyError> {
  if posted.notification.at.is_none() {
    return Ok(posted);
  }
  let id = posted.notification.id;
  let Some(notification) = state().as_ref().and_then(|open| open.store.get(&id).cloned()) else {
    return Err(NotifyError::Failed(format!(
      "notification \"{id}\" was cancelled while the alarm permission was asked"
    )));
  };
  if granted && notification.asked_kind() == Kind::Alarm {
    // The alarm screen is answered: the exact-wake one may come now.
    if let Err(e) = wake::set_internal(internal_wake(&notification), true) {
      log::warn!("[ore] Notification \"{id}\" could not be re-armed as an alarm: {e}");
    }
  }
  Ok(Record { kind: presented(&notification), notification })
}

/// Post `notification` now or store it and set its internal wake, which
/// asks for the exact-wake permission only with `ask_exact`; the record
/// with the kind presented now.
fn deliver(notification: Notification, ask_exact: bool) -> Result<Record, NotifyError> {
  let kind = presented(&notification);
  if notification.at.is_none() {
    // A timed one of the same id is replaced by this post: it no longer
    // waits for its time.
    if with_store(|store| store.remove(&notification.id))?.is_some() {
      clear_wake(&notification.id);
    }
    arm::post(&notification, kind)?;
    return Ok(Record { notification, kind });
  }
  with_store(|store| store.set(notification.clone()))?;
  if let Err(e) = wake::set_internal(internal_wake(&notification), ask_exact) {
    // Never to fire: the record goes again, unless a later set replaced it.
    let _ = with_store(|store| {
      if store.get(&notification.id) == Some(&notification) {
        store.remove(&notification.id);
      }
    });
    return Err(e.into());
  }
  Ok(Record { notification, kind })
}

/// The internal wake that delivers `notification` at its time: exact for
/// the alarm kind as asked (`asked_kind`), the alarm clock when the alarm
/// permission is granted too. The wake's arm sets the alarm clock only
/// where exact is allowed, so an exact-wake grant that comes later re-arms
/// it as one.
fn internal_wake(notification: &Notification) -> ScheduledWake {
  let alarm = notification.asked_kind() == Kind::Alarm;
  ScheduledWake {
    id: wake_id(&notification.id),
    at: notification.at.unwrap_or_default(),
    every: notification.every,
    data: String::new(),
    exact: alarm,
    alarm_clock: alarm && permission::state(Permission::Alarm) == PermissionState::Granted,
  }
}

/// The internal wake id of the notification `id`.
fn wake_id(id: &str) -> String {
  format!("{WAKE_PREFIX}{id}")
}

/// The kind the platform presents for `notification` now.
fn presented(notification: &Notification) -> Kind {
  presented_kind(notification, permission::state(Permission::Alarm), permission::state(Permission::ExactWake))
}

/// Run `f` on the open store and write the file; `NotOpen` with none.
fn with_store<T>(f: impl FnOnce(&mut Store) -> T) -> Result<T, NotifyError> {
  let mut state = state();
  let open = state.as_mut().ok_or(NotifyError::NotOpen)?;
  let result = f(&mut open.store);
  persist(open);
  Ok(result)
}

/// Clear the internal wake of the notification `id`; a failure is logged.
fn clear_wake(id: &str) {
  if let Err(e) = wake::clear_internal(&wake_id(id)) {
    log::warn!("[ore] The wake of notification \"{id}\" could not be cleared: {e}");
  }
}

/// Remove the record `id`, clear its internal wake and take a shown one
/// down: true when a record existed.
pub fn clear(id: &str) -> Result<bool, NotifyError> {
  let existed = with_store(|store| store.remove(id))?.is_some();
  if existed {
    clear_wake(id);
  }
  arm::cancel(id);
  Ok(existed)
}

/// Every record, in the order they were first set, `kind` as presented
/// now.
pub fn list() -> Result<Vec<Record>, NotifyError> {
  let records = state().as_ref().map(|open| open.store.records()).ok_or(NotifyError::NotOpen)?;
  Ok(records.into_iter().map(|notification| Record { kind: presented(&notification), notification }).collect())
}

/// The internal wake of a notification fired (`crate::wake` routes it,
/// with no lock of its held): post it, or suppress it when it is `quiet`
/// and the app is in the foreground; then drop a once record, or move a
/// repeat to the `at` its wake advanced to.
pub(crate) fn due(fire: Fire) {
  let Some(id) = fire.id.strip_prefix(WAKE_PREFIX) else {
    return;
  };
  {
    // The record is read and posted under the store's lock. A clear
    // removes the record under it, then takes a shown one down: either it
    // comes after this post and takes it down, or this finds no record and
    // posts nothing.
    let state = state();
    let Some(notification) = state.as_ref().and_then(|open| open.store.get(id)) else {
      log::warn!("[ore] Notification \"{id}\" is due with no record (or no store open); it is not shown");
      return;
    };
    if notification.quiet && FOREGROUND.load(Ordering::Acquire) {
      log::info!("[ore] Notification \"{id}\" is quiet and the app is in the foreground; not shown");
    } else if let Err(e) = arm::post(notification, presented(notification)) {
      log::warn!("[ore] Notification \"{id}\" could not be shown: {e}");
    }
  }
  let next = wake::internal_wake(&fire.id).map(|wake| wake.at);
  let followed = with_store(|store| match next {
    Some(at) => store.advance(id, at),
    None => {
      store.remove(id);
    }
  });
  if let Err(e) = followed {
    log::warn!("[ore] Notification \"{id}\" was shown with no store open: {e}");
  }
}

/// The person tapped the notification `id`, on its body (`action` None)
/// or on an action: a fire into the wake's pending queue, the id with
/// `WAKE_PREFIX`, the action id as the data (empty for the body). Android:
/// the receiver or the activity, through the host; Linux: the server's
/// `ActionInvoked`.
pub fn tapped(id: &str, action: Option<&str>) {
  wake::push_fire(Fire { id: wake_id(id), at: wake::now_ms(), data: action.unwrap_or_default().to_string() });
}

/// ore's lifecycle hook (`crate::platform::Platform::on_lifecycle`): the
/// foreground fact `quiet` reads.
pub(crate) fn on_lifecycle(lifecycle: &Lifecycle) {
  match lifecycle {
    Lifecycle::DidForeground => set_foreground(true),
    Lifecycle::WillBackground(_) => set_foreground(false),
    Lifecycle::DidBackground | Lifecycle::Terminating => {}
  }
}

/// Note whether the app is in the foreground (`on_lifecycle`, and the
/// tests).
pub(crate) fn set_foreground(foreground: bool) {
  FOREGROUND.store(foreground, Ordering::Release);
}

/// Write the store to its file: a temp file, then a rename over the old
/// one. A failure is logged; the store in memory stays.
fn persist(open: &Open) {
  let temp = open.dir.join(format!("{TEMP_FILE_PREFIX}{}{TEMP_FILE_SUFFIX}", std::process::id()));
  let written = std::fs::create_dir_all(&open.dir)
    .and_then(|()| std::fs::write(&temp, open.store.encode()))
    .and_then(|()| std::fs::rename(&temp, open.dir.join(FILE_NAME)));
  if let Err(e) = written {
    log::warn!("[ore] The notification store could not be written to {}: {e}", open.dir.display());
  }
}

/// The notification session of one engine (see the module doc).
pub struct Session {
  record_only: AtomicBool,
  private: Mutex<Store>,
  requested: Mutex<VecDeque<Notification>>,
}

impl Session {
  pub fn new() -> Arc<Session> {
    Arc::new(Session {
      record_only: AtomicBool::new(false),
      private: Mutex::new(Store::default()),
      requested: Mutex::new(VecDeque::new()),
    })
  }

  /// Never reach the platform or the file in this session: the timed
  /// notifications live in a store of the session's own, nothing is posted
  /// or armed, and each set is answered with `kind` as asked (a test host's
  /// engine, a render).
  pub fn set_record_only(&self) {
    self.record_only.store(true, Ordering::Relaxed);
  }

  pub fn is_record_only(&self) -> bool {
    self.record_only.load(Ordering::Relaxed)
  }

  fn private(&self) -> MutexGuard<'_, Store> {
    self.private.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Every notification set through this session that was well-formed,
  /// oldest first, at most `REQUESTED_LOG_CAP`.
  pub fn requested(&self) -> Vec<Notification> {
    self.requested.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect()
  }

  fn note_requested(&self, notification: &Notification) {
    let mut requested = self.requested.lock().unwrap_or_else(PoisonError::into_inner);
    if requested.len() == REQUESTED_LOG_CAP {
      requested.pop_front();
    }
    requested.push_back(notification.clone());
  }

  /// Set `notification` (see `set`), logging it; a record-only session
  /// stores a timed one in its own store and answers at once.
  pub fn set(&self, notification: Notification, stored: NotifyStored, respond: NotifyResponder) {
    if validate(&notification).is_ok() {
      self.note_requested(&notification);
    }
    if !self.is_record_only() {
      return set(notification, stored, respond);
    }
    stored();
    if let Err(e) = validate(&notification) {
      return respond(Err(e));
    }
    let kind = notification.asked_kind();
    {
      let mut private = self.private();
      if notification.at.is_some() {
        private.set(notification.clone());
      } else {
        private.remove(&notification.id);
      }
    }
    respond(Ok(Record { notification, kind }))
  }

  /// Remove the record `id` (see `clear`).
  pub fn clear(&self, id: &str) -> Result<bool, NotifyError> {
    if !self.is_record_only() {
      return clear(id);
    }
    Ok(self.private().remove(id).is_some())
  }

  /// Every record (see `list`); a record-only session's with `kind` as
  /// asked.
  pub fn list(&self) -> Result<Vec<Record>, NotifyError> {
    if !self.is_record_only() {
      return list();
    }
    let records = self.private().records();
    Ok(records.into_iter().map(|notification| Record { kind: notification.asked_kind(), notification }).collect())
  }
}

/// No arm here yet: each comes with its platform (see the module doc).
#[cfg(all(not(test), any(target_os = "windows", target_os = "macos", target_os = "ios")))]
mod arm {
  use super::{Kind, Notification, NotifyError};

  pub(super) fn post(_notification: &Notification, _kind: Kind) -> Result<(), NotifyError> {
    Err(NotifyError::Unavailable)
  }

  pub(super) fn cancel(_id: &str) {}
}

/// The unit tests' arm: every post and cancel is recorded, nothing is
/// shown, every post works.
#[cfg(test)]
pub(crate) mod test_arm {
  use std::sync::{Mutex, PoisonError};

  use super::{Kind, Notification, NotifyError};

  /// What the arm was asked, oldest first.
  #[derive(Clone, Debug, PartialEq, Eq)]
  pub(crate) enum Call {
    Post(String, Kind),
    Cancel(String),
  }

  static CALLS: Mutex<Vec<Call>> = Mutex::new(Vec::new());

  fn note(call: Call) {
    CALLS.lock().unwrap_or_else(PoisonError::into_inner).push(call);
  }

  /// The calls so far, oldest first; the log starts empty again.
  pub(crate) fn take() -> Vec<Call> {
    std::mem::take(&mut *CALLS.lock().unwrap_or_else(PoisonError::into_inner))
  }

  pub(super) fn post(notification: &Notification, kind: Kind) -> Result<(), NotifyError> {
    note(Call::Post(notification.id.clone(), kind));
    Ok(())
  }

  pub(super) fn cancel(id: &str) {
    note(Call::Cancel(id.to_string()));
  }
}

//! The notifications as data: the record, its validation, the kind the
//! platform presents and the file format. No platform, no I/O, no statics:
//! `crate::notify` owns the process store and its file.

use serde::{Deserialize, Serialize};

use super::{NotifyError, WAKE_PREFIX};
use crate::permission::PermissionState;

/// How the platform presents a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
  /// A notification in the shade.
  Notification,
  /// An alarm clock: ahead of time in the status bar, over the lock screen
  /// at its time, on the alarm sound.
  Alarm,
}

impl Kind {
  /// Every kind.
  pub const ALL: [Kind; 2] = [Kind::Notification, Kind::Alarm];

  /// The kind's name in the app-facing API: "notification" or "alarm".
  pub fn name(self) -> &'static str {
    match self {
      Kind::Notification => "notification",
      Kind::Alarm => "alarm",
    }
  }

  /// The kind `name` names, if any.
  pub fn from_name(name: &str) -> Option<Kind> {
    Kind::ALL.into_iter().find(|kind| kind.name() == name)
  }
}

/// The sound a notification plays: a vocabulary of the platform's sounds,
/// never a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sound {
  /// The platform's notification sound.
  Default,
  /// The platform's alarm sound.
  Alarm,
  /// Silent.
  None,
}

impl Sound {
  /// Every sound.
  pub const ALL: [Sound; 3] = [Sound::Default, Sound::Alarm, Sound::None];

  /// The sound's name in the app-facing API: "default", "alarm" or "none".
  pub fn name(self) -> &'static str {
    match self {
      Sound::Default => "default",
      Sound::Alarm => "alarm",
      Sound::None => "none",
    }
  }

  /// The sound `name` names, if any.
  pub fn from_name(name: &str) -> Option<Sound> {
    Sound::ALL.into_iter().find(|sound| sound.name() == name)
  }
}

/// A button on a notification: its `id` comes back with the tap, `label`
/// is what the person reads, and `opens` starts or foregrounds the window
/// (else the tap runs the background entry).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
  pub id: String,
  pub label: String,
  pub opens: bool,
}

/// A notification as the app sets it: `at` in epoch ms (None: now),
/// `every` the repeat in ms from the previous `at`, `kind` as asked.
/// `ask_alarm` false (a project that does not declare the alarm or the
/// exact-wake permission) never asks for either: an alarm is then
/// presented as a notification, on the alarm channel with its sound.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
  pub id: String,
  pub title: String,
  pub body: String,
  pub at: Option<i64>,
  pub every: Option<i64>,
  pub sound: Sound,
  pub actions: Vec<Action>,
  pub kind: Kind,
  pub quiet: bool,
  pub ask_alarm: bool,
}

impl Notification {
  /// The kind as asked where the alarm may ask for its permissions
  /// (`ask_alarm`), else a notification: what a record-only session
  /// answers.
  pub(crate) fn asked_kind(&self) -> Kind {
    if self.ask_alarm {
      self.kind
    } else {
      Kind::Notification
    }
  }
}

/// What the app reads back: the notification and the kind the platform
/// presents it as, given what it grants now (`presented_kind`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
  pub notification: Notification,
  pub kind: Kind,
}

/// How many actions a notification carries: what Android shows.
pub const MAX_ACTIONS: usize = 3;

/// The notifications that wait for their time (and the repeats), as the
/// file holds them, in the order they were first set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Store {
  records: Vec<Notification>,
}

impl Store {
  /// The store `json` holds; the parser's text when it is not one, and
  /// what is wrong when a record is not one `set` would take, so what the
  /// file brings in is held to the same rules.
  pub(crate) fn decode(json: &str) -> Result<Store, String> {
    let store: Store = serde_json::from_str(json).map_err(|e| e.to_string())?;
    for notification in &store.records {
      if let Err(e) = validate(notification) {
        return Err(format!("the record {:?} is not a valid notification: {e}", notification.id));
      }
    }
    Ok(store)
  }

  /// The store as the file holds it.
  pub(crate) fn encode(&self) -> String {
    serde_json::to_string(self).expect("a store of strings, integers and booleans encodes")
  }

  /// Replace the record with the notification's id, or insert it; returns
  /// the slot's previous notification.
  pub(crate) fn set(&mut self, notification: Notification) -> Option<Notification> {
    match self.records.iter_mut().find(|slot| slot.id == notification.id) {
      Some(slot) => Some(std::mem::replace(slot, notification)),
      None => {
        self.records.push(notification);
        None
      }
    }
  }

  /// Remove the record `id`; returns it.
  pub(crate) fn remove(&mut self, id: &str) -> Option<Notification> {
    let index = self.records.iter().position(|slot| slot.id == id)?;
    Some(self.records.remove(index))
  }

  /// The record `id`.
  pub(crate) fn get(&self, id: &str) -> Option<&Notification> {
    self.records.iter().find(|slot| slot.id == id)
  }

  /// Every record, in the order they were first set.
  pub(crate) fn records(&self) -> Vec<Notification> {
    self.records.clone()
  }

  /// Move the record `id`'s `at` to `at` (a repeat past a fire).
  pub(crate) fn advance(&mut self, id: &str, at: i64) {
    if let Some(slot) = self.records.iter_mut().find(|slot| slot.id == id) {
      slot.at = Some(at);
    }
  }
}

/// The notification's shape: a non-empty id without the internal wake
/// prefix, a non-empty title, `at` not before the epoch, a repeat above
/// zero that has an `at`, at most `MAX_ACTIONS` actions with non-empty
/// labels and non-empty, distinct ids.
pub(crate) fn validate(notification: &Notification) -> Result<(), NotifyError> {
  let invalid = |message: &str| Err(NotifyError::Invalid(message.to_string()));
  if notification.id.is_empty() {
    return invalid("the id must not be empty");
  }
  if notification.id.starts_with(WAKE_PREFIX) {
    return Err(NotifyError::Invalid(format!("the id prefix \"{WAKE_PREFIX}\" is reserved")));
  }
  if notification.title.is_empty() {
    return invalid("the title must not be empty");
  }
  if notification.at.is_some_and(|at| at < 0) {
    return invalid("at must not be before the epoch");
  }
  if let Some(every) = notification.every {
    if every <= 0 {
      return invalid("every must be above zero");
    }
    if notification.at.is_none() {
      return invalid("every needs at");
    }
  }
  if notification.actions.len() > MAX_ACTIONS {
    return Err(NotifyError::Invalid(format!("a notification carries at most {MAX_ACTIONS} actions")));
  }
  for (index, action) in notification.actions.iter().enumerate() {
    if action.id.is_empty() {
      return invalid("an action id must not be empty");
    }
    if action.label.is_empty() {
      return invalid("an action label must not be empty");
    }
    if notification.actions[..index].iter().any(|earlier| earlier.id == action.id) {
      return Err(NotifyError::Invalid(format!("the action id \"{}\" is used twice", action.id)));
    }
  }
  Ok(())
}

/// The kind the platform presents for `notification`: an alarm only when
/// it asks for one, may ask for its permissions (`ask_alarm`), and the
/// alarm permission (the lock-screen presentation) and the exact-wake
/// permission (the alarm clock's arm) both read `Granted`; else a
/// notification.
pub(crate) fn presented_kind(notification: &Notification, alarm: PermissionState, exact: PermissionState) -> Kind {
  if notification.asked_kind() == Kind::Alarm && alarm == PermissionState::Granted && exact == PermissionState::Granted
  {
    Kind::Alarm
  } else {
    Kind::Notification
  }
}

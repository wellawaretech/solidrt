use std::sync::{Arc, Mutex, PoisonError};

use crate::notify::{
  presented_kind, validate, Action, Kind, Notification, NotifyError, Session, Sound, Store, MAX_ACTIONS,
};
use crate::permission::PermissionState;

fn plain(id: &str) -> Notification {
  Notification {
    id: id.to_string(),
    title: format!("{id} title"),
    body: String::new(),
    at: None,
    every: None,
    sound: Sound::Default,
    actions: Vec::new(),
    kind: Kind::Notification,
    quiet: false,
    ask_alarm: true,
  }
}

fn timed(id: &str, at: i64) -> Notification {
  Notification { at: Some(at), ..plain(id) }
}

fn action(id: &str) -> Action {
  Action { id: id.to_string(), label: format!("{id} label"), opens: false }
}

fn is_invalid(notification: &Notification) -> bool {
  matches!(validate(notification), Err(NotifyError::Invalid(_)))
}

#[test]
fn validate_holds_the_contract() {
  assert!(validate(&plain("a")).is_ok());
  assert!(validate(&Notification { every: Some(1), ..timed("a", 0) }).is_ok());
  let full: Vec<Action> = (0..MAX_ACTIONS).map(|index| action(&format!("action-{index}"))).collect();
  assert!(validate(&Notification { actions: full.clone(), ..plain("a") }).is_ok());

  assert!(is_invalid(&plain("")));
  assert!(is_invalid(&plain("notify:a")));
  assert!(is_invalid(&Notification { title: String::new(), ..plain("a") }));
  assert!(is_invalid(&timed("a", -1)));
  assert!(is_invalid(&Notification { every: Some(0), ..timed("a", 0) }));
  assert!(is_invalid(&Notification { every: Some(-5), ..timed("a", 0) }));
  assert!(is_invalid(&Notification { every: Some(100), ..plain("a") }));
  let mut too_many = full;
  too_many.push(action("one-more"));
  assert!(is_invalid(&Notification { actions: too_many, ..plain("a") }));
  assert!(is_invalid(&Notification { actions: vec![action("")], ..plain("a") }));
  let unlabelled = Action { label: String::new(), ..action("x") };
  assert!(is_invalid(&Notification { actions: vec![unlabelled], ..plain("a") }));
  assert!(is_invalid(&Notification { actions: vec![action("x"), action("x")], ..plain("a") }));
}

#[test]
fn presented_kind_degrades_without_either_grant_or_the_project_declaring_them() {
  use PermissionState::{Denied, Granted, Prompt};
  let alarm_kind = Notification { kind: Kind::Alarm, ..plain("a") };
  assert_eq!(presented_kind(&alarm_kind, Granted, Granted), Kind::Alarm);
  for (alarm, exact) in [(Denied, Granted), (Granted, Denied), (Prompt, Granted), (Granted, Prompt), (Denied, Denied)] {
    assert_eq!(presented_kind(&alarm_kind, alarm, exact), Kind::Notification, "alarm {alarm:?}, exact {exact:?}");
  }
  let undeclared = Notification { ask_alarm: false, ..alarm_kind };
  assert_eq!(presented_kind(&undeclared, Granted, Granted), Kind::Notification);
  assert_eq!(presented_kind(&plain("a"), Granted, Granted), Kind::Notification);
}

#[test]
fn the_names_round_trip() {
  for kind in Kind::ALL {
    assert_eq!(Kind::from_name(kind.name()), Some(kind));
  }
  for sound in Sound::ALL {
    assert_eq!(Sound::from_name(sound.name()), Some(sound));
  }
  assert_eq!(Kind::from_name("bell"), None);
  assert_eq!(Sound::from_name("chime"), None);
}

#[test]
fn a_set_with_the_same_id_replaces() {
  let mut store = Store::default();
  assert_eq!(store.set(timed("a", 1000)), None);
  assert_eq!(store.set(timed("b", 2000)), None);
  assert_eq!(store.set(timed("a", 3000)), Some(timed("a", 1000)));
  let ids: Vec<(String, Option<i64>)> = store.records().into_iter().map(|n| (n.id, n.at)).collect();
  assert_eq!(ids, vec![("a".to_string(), Some(3000)), ("b".to_string(), Some(2000))]);
  store.advance("b", 4000);
  assert_eq!(store.get("b").and_then(|n| n.at), Some(4000));
  assert_eq!(store.remove("a"), Some(timed("a", 3000)));
  assert_eq!(store.remove("a"), None);
}

#[test]
fn the_file_round_trips() {
  let mut store = Store::default();
  store.set(Notification {
    every: Some(60_000),
    sound: Sound::Alarm,
    actions: vec![Action { opens: true, ..action("snooze") }],
    kind: Kind::Alarm,
    quiet: true,
    body: "body".to_string(),
    ..timed("ring", 1000)
  });
  store.set(Notification { sound: Sound::None, ..timed("once", 5000) });
  let decoded = Store::decode(&store.encode()).expect("the encoded store decodes");
  assert_eq!(decoded, store);
}

#[test]
fn a_broken_file_is_an_error_not_a_panic() {
  let record = |id: &str, title: &str, sound: &str| {
    format!(
      r#"{{"records": [{{"id": "{id}", "title": "{title}", "body": "", "at": 1000, "every": null, "sound": "{sound}", "actions": [], "kind": "notification", "quiet": false, "ask_alarm": true}}]}}"#
    )
  };
  assert!(Store::decode(&record("ok", "title", "default")).is_ok());
  for broken in [
    String::new(),
    "{".to_string(),
    "[]".to_string(),
    r#"{"records": 3}"#.to_string(),
    record("", "title", "default"),
    record("ok", "", "default"),
    record("notify:ok", "title", "default"),
    record("ok", "title", "chime"),
  ] {
    assert!(Store::decode(&broken).is_err(), "{broken:?} decoded");
  }
}

#[test]
fn a_record_only_session_posts_nothing_logs_the_request_and_answers_kind_as_asked() {
  let session = Session::new();
  session.set_record_only();
  let answers = Arc::new(Mutex::new(Vec::new()));
  for notification in [Notification { kind: Kind::Alarm, ..timed("ring", 1000) }, plain("now"), plain("")] {
    let answers = answers.clone();
    session.set(
      notification,
      Box::new(|| {}),
      Box::new(move |answer| answers.lock().unwrap_or_else(PoisonError::into_inner).push(answer)),
    );
  }
  let answers = std::mem::take(&mut *answers.lock().unwrap_or_else(PoisonError::into_inner));
  assert_eq!(answers.len(), 3);
  assert_eq!(answers[0].as_ref().map(|record| record.kind), Ok(Kind::Alarm));
  assert_eq!(answers[1].as_ref().map(|record| record.kind), Ok(Kind::Notification));
  assert!(matches!(answers[2], Err(NotifyError::Invalid(_))));

  // Every well-formed request is logged; only the timed one is stored.
  let requested: Vec<String> = session.requested().into_iter().map(|n| n.id).collect();
  assert_eq!(requested, vec!["ring".to_string(), "now".to_string()]);
  let listed = session.list().expect("a record-only session lists");
  assert_eq!(listed.len(), 1);
  assert_eq!(listed[0].kind, Kind::Alarm);
  assert_eq!(session.clear("ring"), Ok(true));
  assert_eq!(session.clear("ring"), Ok(false));
}

// A tap is a fire in the wake queue, the id with the prefix and the action
// as the data. The process schedule is global: the facts lock keeps the
// other test that opens one out.
#[test]
fn tapped_pushes_a_prefixed_fire_into_the_wake_queue() {
  use crate::{notify, wake};

  let _facts = super::facts_lock();
  let dir = std::env::temp_dir().join(format!("ore-notify-tap-test-{}", std::process::id()));
  std::fs::create_dir_all(&dir).expect("a temp dir");
  wake::open(&dir).expect("the schedule opens");
  notify::tapped("reminder", Some("snooze"));
  notify::tapped("reminder", None);
  let fires: Vec<(String, String)> = wake::take_pending().into_iter().map(|fire| (fire.id, fire.data)).collect();
  assert_eq!(
    fires,
    vec![("notify:reminder".to_string(), "snooze".to_string()), ("notify:reminder".to_string(), String::new())]
  );
  wake::close();
  let _ = std::fs::remove_dir_all(&dir);
}

// A timed notification is stored and rides an internal wake the app does
// not list; a clear takes both; a past one fires through the desktop timer
// and its once record leaves the store.
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "android", target_os = "ios")))]
#[test]
fn a_timed_notification_rides_an_internal_wake() {
  use std::sync::mpsc;
  use std::time::{Duration, Instant};

  use crate::notify::test_arm::{self, Call};
  use crate::notify::{self, Record};
  use crate::wake;

  // How far out the far notification is set.
  const FAR_MS: i64 = 3_600_000;
  // How long the test waits for the timer to fire the past one, and how
  // often it looks.
  const FIRE_WAIT: Duration = Duration::from_secs(5);
  const LOOK_EVERY: Duration = Duration::from_millis(10);

  let _facts = super::facts_lock();
  test_arm::take();
  let dir = std::env::temp_dir().join(format!("ore-notify-timed-test-{}", std::process::id()));
  std::fs::create_dir_all(&dir).expect("a temp dir");
  notify::open(&dir).expect("the store opens");
  wake::open(&dir).expect("the schedule opens");
  let set = |notification: Notification| -> Result<Record, NotifyError> {
    let (tx, rx) = mpsc::channel();
    notify::set(
      notification,
      Box::new(|| {}),
      Box::new(move |answer| {
        let _ = tx.send(answer);
      }),
    );
    rx.recv_timeout(FIRE_WAIT).expect("the set answers")
  };

  let far = set(timed("far", wake::now_ms() + FAR_MS)).expect("the far one is stored");
  assert_eq!(far.kind, Kind::Notification);
  assert_eq!(notify::list().expect("the store lists").len(), 1);
  assert_eq!(wake::list().expect("the schedule lists"), Vec::new());
  assert!(wake::internal_wake("notify:far").is_some());
  assert_eq!(notify::clear("far"), Ok(true));
  assert!(wake::internal_wake("notify:far").is_none());
  assert_eq!(notify::clear("far"), Ok(false));

  set(timed("past", wake::now_ms() - 1)).expect("the past one is stored");
  let deadline = Instant::now() + FIRE_WAIT;
  while !notify::list().expect("the store lists").is_empty() {
    assert!(Instant::now() < deadline, "the past notification never fired");
    std::thread::sleep(LOOK_EVERY);
  }
  assert!(wake::internal_wake("notify:past").is_none());
  // The fire went to notify, never to the queue a host drains.
  assert!(wake::take_pending().is_empty());

  // Each clear takes a shown one down, the second too.
  let cancel = Call::Cancel("far".to_string());
  assert_eq!(test_arm::take(), vec![cancel.clone(), cancel, Call::Post("past".to_string(), Kind::Notification)]);

  wake::close();
  notify::close();
  let _ = std::fs::remove_dir_all(&dir);
}

// The flows below run against the process store and schedule, the
// recording arm and held permission requests, on the platforms whose
// probe reads notifications as not unavailable (the desktop timer arms).
#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "android", target_os = "ios")))]
mod flow {
  use std::sync::mpsc;
  use std::time::Duration;

  use super::{plain, timed};
  use crate::notify::test_arm::{self, Call};
  use crate::notify::{self, Kind, Notification, NotifyError, Record};
  use crate::permission::{self, held, Permission, PermissionState};
  use crate::wake::{self, Fire};

  // How far out the notifications are set: never due while a test runs.
  const FAR_MS: i64 = 3_600_000;
  // The repeat's period.
  const EVERY_MS: i64 = 60_000;
  // How long a test waits for an answer that is due now.
  const ANSWER_WAIT: Duration = Duration::from_secs(5);

  /// The process store, schedule and permission states for one test, put
  /// back as they were when it ends. Hold the facts lock first.
  struct Fixture {
    dir: std::path::PathBuf,
    before: Vec<(Permission, PermissionState)>,
  }

  impl Fixture {
    fn new(name: &str) -> Fixture {
      let dir = std::env::temp_dir().join(format!("ore-notify-{name}-{}", std::process::id()));
      let _ = std::fs::remove_dir_all(&dir);
      std::fs::create_dir_all(&dir).expect("a temp dir");
      notify::open(&dir).expect("the store opens");
      wake::open(&dir).expect("the schedule opens");
      let before = [Permission::Notify, Permission::Alarm, Permission::ExactWake]
        .into_iter()
        .map(|permission| (permission, permission::state(permission)))
        .collect();
      permission::record(Permission::Notify, PermissionState::Granted);
      test_arm::take();
      held::start();
      Fixture { dir, before }
    }
  }

  impl Drop for Fixture {
    fn drop(&mut self) {
      held::release();
      for (permission, state) in &self.before {
        permission::record(*permission, *state);
      }
      permission::drain();
      notify::set_foreground(false);
      test_arm::take();
      wake::take_pending();
      wake::close();
      notify::close();
      let _ = std::fs::remove_dir_all(&self.dir);
    }
  }

  /// Set `notification`; the receiver its answer arrives on.
  fn set(notification: Notification) -> mpsc::Receiver<Result<Record, NotifyError>> {
    let (tx, rx) = mpsc::channel();
    notify::set(
      notification,
      Box::new(|| {}),
      Box::new(move |answer| {
        let _ = tx.send(answer);
      }),
    );
    rx
  }

  fn answered(rx: &mpsc::Receiver<Result<Record, NotifyError>>) -> Result<Record, NotifyError> {
    rx.recv_timeout(ANSWER_WAIT).expect("the set answers")
  }

  /// The permissions asked for so far, with their answers.
  fn asked() -> Vec<(Permission, held::Answer)> {
    held::take()
  }

  fn alarm_at(id: &str, at: i64) -> Notification {
    Notification { kind: Kind::Alarm, ..timed(id, at) }
  }

  // The alarm permission and the exact-wake one are two settings screens on
  // Android: one is up at a time. The exact one is asked for only once the
  // alarm one is answered with a grant; a granted pair asks nothing.
  #[test]
  fn an_alarm_asks_one_screen_per_answer() {
    let _facts = super::super::facts_lock();
    let _fixture = Fixture::new("screens");
    permission::record(Permission::Alarm, PermissionState::Prompt);
    permission::record(Permission::ExactWake, PermissionState::Denied);

    let rx = set(alarm_at("ring", wake::now_ms() + FAR_MS));
    let mut first = asked();
    assert_eq!(first.iter().map(|(p, _)| *p).collect::<Vec<_>>(), vec![Permission::Alarm]);
    assert!(rx.try_recv().is_err(), "the set waits for the alarm answer");
    let wake = wake::internal_wake("notify:ring").expect("the alarm is armed meanwhile");
    assert!(wake.exact && !wake.alarm_clock);

    permission::record(Permission::Alarm, PermissionState::Granted);
    let (_, answer) = first.remove(0);
    answer(PermissionState::Granted);
    assert_eq!(answered(&rx).map(|record| record.kind), Ok(Kind::Notification));
    let mut second = asked();
    assert_eq!(second.iter().map(|(p, _)| *p).collect::<Vec<_>>(), vec![Permission::ExactWake]);
    assert!(wake::internal_wake("notify:ring").is_some_and(|wake| wake.alarm_clock));

    permission::record(Permission::ExactWake, PermissionState::Granted);
    let (_, answer) = second.remove(0);
    answer(PermissionState::Granted);
    assert!(asked().is_empty());
    let listed = notify::list().expect("the store lists");
    assert_eq!(listed.iter().map(|record| record.kind).collect::<Vec<_>>(), vec![Kind::Alarm]);

    // Both granted: nothing is asked, the answer comes at once.
    let rx = set(alarm_at("pair", wake::now_ms() + FAR_MS));
    assert_eq!(answered(&rx).map(|record| record.kind), Ok(Kind::Alarm));
    assert!(asked().is_empty());

    // A project that does not declare the permissions never asks.
    permission::record(Permission::Alarm, PermissionState::Prompt);
    permission::record(Permission::ExactWake, PermissionState::Denied);
    let rx = set(Notification { ask_alarm: false, ..alarm_at("undeclared", wake::now_ms() + FAR_MS) });
    assert_eq!(answered(&rx).map(|record| record.kind), Ok(Kind::Notification));
    assert!(asked().is_empty());
    assert!(wake::internal_wake("notify:undeclared").is_some_and(|wake| !wake.exact && !wake.alarm_clock));
  }

  // A clear while the alarm permission is asked for wins: the answer is
  // Failed and nothing is re-armed or asked.
  #[test]
  fn an_alarm_answer_after_a_clear_fails_and_rearms_nothing() {
    let _facts = super::super::facts_lock();
    let _fixture = Fixture::new("cleared");
    permission::record(Permission::Alarm, PermissionState::Prompt);
    permission::record(Permission::ExactWake, PermissionState::Denied);

    let rx = set(alarm_at("ring", wake::now_ms() + FAR_MS));
    let mut first = asked();
    assert_eq!(first.len(), 1);
    assert_eq!(notify::clear("ring"), Ok(true));
    permission::record(Permission::Alarm, PermissionState::Granted);
    let (_, answer) = first.remove(0);
    answer(PermissionState::Granted);
    assert!(matches!(answered(&rx), Err(NotifyError::Failed(_))));
    assert!(wake::internal_wake("notify:ring").is_none());
    assert!(asked().is_empty());
  }

  // A due notification that is quiet while the app is in the foreground
  // is not posted, and its once record goes; a repeat is posted and its
  // record follows the wake's next `at`.
  #[test]
  fn due_suppresses_a_quiet_one_in_the_foreground_and_follows_a_repeat() {
    let _facts = super::super::facts_lock();
    let _fixture = Fixture::new("due");
    let at = wake::now_ms() + FAR_MS;
    answered(&set(Notification { quiet: true, ..timed("quiet", at) })).expect("the quiet one is stored");
    answered(&set(Notification { every: Some(EVERY_MS), ..timed("repeat", at) })).expect("the repeat is stored");

    notify::set_foreground(true);
    wake::fired("notify:quiet", at);
    assert_eq!(test_arm::take(), Vec::new());
    assert!(notify::list().expect("the store lists").iter().all(|record| record.notification.id != "quiet"));

    notify::set_foreground(false);
    wake::fired("notify:repeat", at);
    assert_eq!(test_arm::take(), vec![Call::Post("repeat".to_string(), Kind::Notification)]);
    let next = wake::internal_wake("notify:repeat").expect("the repeat stays armed").at;
    assert_eq!(next, at + EVERY_MS);
    let listed = notify::list().expect("the store lists");
    assert_eq!(listed.iter().map(|record| record.notification.at).collect::<Vec<_>>(), vec![Some(next)]);
    // The fires went to notify, never to the queue a host drains.
    assert_eq!(wake::take_pending(), Vec::<Fire>::new());
  }

  // A post now with the id of a timed one replaces it: the record and its
  // wake go.
  #[test]
  fn a_post_now_replaces_a_timed_one_and_its_wake() {
    let _facts = super::super::facts_lock();
    let _fixture = Fixture::new("replace");
    answered(&set(timed("same", wake::now_ms() + FAR_MS))).expect("the timed one is stored");
    assert!(wake::internal_wake("notify:same").is_some());
    answered(&set(plain("same"))).expect("the post now works");
    assert_eq!(test_arm::take(), vec![Call::Post("same".to_string(), Kind::Notification)]);
    assert_eq!(notify::list().expect("the store lists"), Vec::new());
    assert!(wake::internal_wake("notify:same").is_none());
  }
}

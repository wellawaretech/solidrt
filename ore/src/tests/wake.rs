use std::sync::{Arc, Mutex, PoisonError};

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::wake::{next_at, request_code, settle_exact, Fire, Schedule, ScheduledWake, Session, WakeError};

fn once(id: &str, at: i64) -> ScheduledWake {
  ScheduledWake { id: id.to_string(), at, every: None, data: format!("{id}-data"), exact: false, alarm_clock: false }
}

fn repeat(id: &str, at: i64, every: i64) -> ScheduledWake {
  ScheduledWake { every: Some(every), ..once(id, at) }
}

#[test]
fn next_at_keeps_the_phase_and_skips_what_passed() {
  assert_eq!(next_at(1000, 100, 1050), 1100);
  assert_eq!(next_at(1000, 100, 1399), 1400);
  assert_eq!(next_at(1000, 100, 1400), 1500);
  assert_eq!(next_at(1000, 100, 999), 1100);
}

#[test]
fn a_set_with_the_same_id_replaces_and_returns_the_previous() {
  let mut schedule = Schedule::default();
  assert_eq!(schedule.set(once("a", 1000), false), None);
  assert_eq!(schedule.set(once("b", 2000), true), None);
  assert_eq!(schedule.set(repeat("a", 3000, 100), true), Some(once("a", 1000)));
  let records = schedule.records();
  assert_eq!(records.len(), 2);
  assert_eq!(records[0].wake, repeat("a", 3000, 100));
  assert!(records[0].armed_exact);
  assert_eq!(schedule.clear("a"), Some(repeat("a", 3000, 100)));
  assert_eq!(schedule.clear("a"), None);
  assert_eq!(schedule.records().len(), 1);
}

#[test]
fn fired_pushes_the_fire_removes_a_once_wake_and_advances_a_repeat() {
  let mut schedule = Schedule::default();
  schedule.set(once("once", 1000), false);
  schedule.set(repeat("daily", 1000, 100), false);

  // Not due yet: nothing fires.
  assert_eq!(schedule.fired("once", 999), None);
  assert!(!schedule.has_pending());

  assert_eq!(schedule.fired("once", 1010), None);
  assert!(schedule.get("once").is_none());
  assert_eq!(schedule.fired("daily", 1250), Some(repeat("daily", 1300, 100)));
  assert_eq!(schedule.get("daily").map(|stored| stored.wake.at), Some(1300));
  // A second report of the same fire is no second fire.
  assert_eq!(schedule.fired("daily", 1250), None);
  assert_eq!(schedule.fired("once", 1250), None);

  assert_eq!(
    schedule.take_pending(),
    vec![
      Fire { id: "once".to_string(), at: 1000, data: "once-data".to_string() },
      Fire { id: "daily".to_string(), at: 1000, data: "daily-data".to_string() },
    ]
  );
  assert!(schedule.take_pending().is_empty());
}

#[test]
fn fire_due_marks_every_past_record_missed_once() {
  let mut schedule = Schedule::default();
  schedule.set(once("past", 1000), false);
  schedule.set(repeat("tick", 500, 1000), false);
  schedule.set(once("future", 9000), false);

  assert_eq!(schedule.fire_due(2000), vec![repeat("tick", 2500, 1000)]);
  let missed: Vec<(String, bool)> =
    schedule.records().into_iter().map(|record| (record.wake.id, record.missed)).collect();
  assert_eq!(missed, vec![("tick".to_string(), true), ("future".to_string(), false)]);
  // The once wake left the records; its fire still waits.
  assert!(schedule.get("past").is_none());
  // Due again at the same time: nothing more fires.
  assert!(schedule.fire_due(2000).is_empty());
  assert_eq!(schedule.next_due(), Some(2500));

  let fires = schedule.take_pending();
  assert_eq!(
    fires.iter().map(|fire| (fire.id.as_str(), fire.at)).collect::<Vec<_>>(),
    vec![("past", 1000), ("tick", 500)]
  );
  assert!(schedule.records().iter().all(|record| !record.missed));
}

#[test]
fn a_requeue_goes_in_front_of_what_waits() {
  let mut schedule = Schedule::default();
  schedule.set(once("late", 2000), false);
  schedule.fire_due(3000);
  let early = Fire { id: "early".to_string(), at: 1000, data: String::new() };
  schedule.requeue(vec![early.clone()]);
  let ids: Vec<String> = schedule.take_pending().into_iter().map(|fire| fire.id).collect();
  assert_eq!(ids, vec!["early".to_string(), "late".to_string()]);
}

#[test]
fn the_file_round_trips() {
  let mut schedule = Schedule::default();
  schedule.set(repeat("daily", 1000, 100), true);
  schedule.set(once("once", 5000), false);
  schedule.fired("daily", 1000);
  let decoded = Schedule::decode(&schedule.encode()).expect("the encoded schedule decodes");
  assert_eq!(decoded, schedule);
  assert!(decoded.has_pending());
}

#[test]
fn a_broken_file_is_an_error_not_a_panic() {
  for broken in ["", "{", "[]", r#"{"records": 3, "pending": []}"#, r#"{"records": [{"wake": {}}], "pending": []}"#] {
    assert!(Schedule::decode(broken).is_err(), "{broken:?} decoded");
  }
}

// What the file brings in is held to the rules `set` holds: a record with
// an empty id, an `at` before the epoch or a repeat not above zero is a
// broken file, not a record a repeat's arithmetic runs on.
#[test]
fn a_file_record_that_set_would_refuse_is_a_broken_file() {
  let record = |id: &str, at: i64, every: &str| {
    format!(
      r#"{{"records": [{{"wake": {{"id": "{id}", "at": {at}, "every": {every}, "data": "", "exact": false}}, "armed_exact": false}}], "pending": []}}"#
    )
  };
  assert!(Schedule::decode(&record("ok", 1000, "100")).is_ok());
  assert!(Schedule::decode(&record("ok", 1000, "null")).is_ok());
  assert!(Schedule::decode(&record("", 1000, "null")).is_err());
  assert!(Schedule::decode(&record("min", i64::MIN, "null")).is_err());
  assert!(Schedule::decode(&record("zero", 1000, "0")).is_err());
  assert!(Schedule::decode(&record("negative", 1000, "-5")).is_err());
}

// A file written before the alarm-clock flag existed reads it false, and
// the flag round-trips.
#[test]
fn the_file_round_trips_the_alarm_clock_flag_and_defaults_it() {
  let mut schedule = Schedule::default();
  schedule.set(ScheduledWake { alarm_clock: true, exact: true, ..once("notify:ring", 1000) }, true);
  let decoded = Schedule::decode(&schedule.encode()).expect("the encoded schedule decodes");
  assert_eq!(decoded, schedule);
  assert!(decoded.get("notify:ring").expect("the record is there").wake.alarm_clock);

  let old = r#"{"records": [{"wake": {"id": "a", "at": 1000, "every": null, "data": "", "exact": true}, "armed_exact": true}], "pending": []}"#;
  let decoded = Schedule::decode(old).expect("a file without the flag decodes");
  assert!(!decoded.get("a").expect("the record is there").wake.alarm_clock);
}

// A fire of an internal wake goes to its owner, never to the queue a host
// drains; a fire of an app wake due at the same time waits for the host.
#[test]
fn an_internal_fire_is_routed_not_pended() {
  let mut schedule = Schedule::default();
  schedule.set(once("notify:reminder", 1000), false);
  schedule.set(once("sync", 1000), false);
  schedule.fire_due(2000);
  let internal: Vec<String> = schedule.take_internal().into_iter().map(|fire| fire.id).collect();
  assert_eq!(internal, vec!["notify:reminder".to_string()]);
  assert!(schedule.take_internal().is_empty());
  let pending: Vec<String> = schedule.take_pending().into_iter().map(|fire| fire.id).collect();
  assert_eq!(pending, vec!["sync".to_string()]);
}

// The app cannot set or clear a wake with the internal prefix, and the
// internal wakes are not listed.
#[test]
fn an_internal_prefix_is_refused_from_the_app_and_hidden_from_list() {
  let mut schedule = Schedule::default();
  schedule.set(once("notify:reminder", 1000), false);
  schedule.set(once("sync", 1000), false);
  let visible: Vec<String> = schedule.records_visible().into_iter().map(|record| record.wake.id).collect();
  assert_eq!(visible, vec!["sync".to_string()]);
  assert_eq!(schedule.records().len(), 2);

  let session = Session::new();
  session.set_record_only();
  let refused = Arc::new(Mutex::new(None));
  let answered = refused.clone();
  session.set(
    once("notify:x", 1000),
    Box::new(|| {}),
    Box::new(move |answer| *answered.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer)),
  );
  assert!(matches!(*refused.lock().unwrap_or_else(PoisonError::into_inner), Some(Err(WakeError::Invalid(_)))));
  assert!(matches!(session.clear("notify:x"), Err(WakeError::Invalid(_))));
  assert!(matches!(crate::wake::clear("notify:x"), Err(WakeError::Invalid(_))));
}

#[test]
fn next_at_saturates_instead_of_overflowing() {
  assert_eq!(next_at(0, 1, i64::MAX), i64::MAX);
  assert_eq!(next_at(i64::MIN, 1, i64::MAX), i64::MAX);
}

// The exact-wake answer re-reads the record: the latest set wins, an
// exact record is re-armed only on a grant, and a clear meanwhile wins.
#[test]
fn an_exact_answer_rearms_the_latest_set_and_a_clear_wins() {
  let arms = AtomicUsize::new(0);
  let exact_arm = |wake: &ScheduledWake| {
    arms.fetch_add(1, Ordering::Relaxed);
    Ok(wake.exact)
  };
  let mut schedule = Schedule::default();
  schedule.set(ScheduledWake { exact: true, ..once("sync", 1000) }, false);

  let refused = settle_exact(&mut schedule, "sync", false, exact_arm).expect("the record is there");
  assert!(!refused.armed_exact);
  assert_eq!(arms.load(Ordering::Relaxed), 0);

  let granted = settle_exact(&mut schedule, "sync", true, exact_arm).expect("the record is there");
  assert!(granted.armed_exact);
  assert!(granted.wake.exact);
  assert_eq!(arms.load(Ordering::Relaxed), 1);

  // A later set that asks for no exact wins over the answer.
  schedule.set(once("sync", 2000), false);
  let latest = settle_exact(&mut schedule, "sync", true, exact_arm).expect("the record is there");
  assert_eq!(latest.wake, once("sync", 2000));
  assert!(!latest.armed_exact);
  assert_eq!(arms.load(Ordering::Relaxed), 1);

  schedule.clear("sync");
  assert!(matches!(settle_exact(&mut schedule, "sync", true, exact_arm), Err(WakeError::Failed(_))));
}

// SolidRTContext.requestCode computes the same values over the same bytes.
#[test]
fn request_code_is_stable_and_differs_for_different_ids() {
  assert_eq!(request_code("a"), -468965076);
  assert_eq!(request_code("daily-sync"), 841927910);
  assert_ne!(request_code("a"), request_code("b"));
}

#[test]
fn a_record_only_session_arms_nothing_and_answers_exact_as_asked() {
  let session = Session::new();
  session.set_record_only();
  let answers = Arc::new(Mutex::new(Vec::new()));
  for wake in [ScheduledWake { exact: true, ..once("exact", 1000) }, once("plain", 2000)] {
    let answers = answers.clone();
    session.set(
      wake,
      Box::new(|| {}),
      Box::new(move |answer| answers.lock().unwrap_or_else(PoisonError::into_inner).push(answer)),
    );
  }
  let answers = std::mem::take(&mut *answers.lock().unwrap_or_else(PoisonError::into_inner));
  let exact: Vec<bool> =
    answers.iter().map(|answer| answer.as_ref().expect("a record-only set answers").armed_exact).collect();
  assert_eq!(exact, vec![true, false]);
  assert_eq!(session.list().expect("a record-only session lists").len(), 2);
  assert_eq!(session.clear("exact"), Ok(true));
  assert_eq!(session.clear("exact"), Ok(false));

  // Validation holds in a record-only session too.
  let refused = Arc::new(Mutex::new(None));
  let answered = refused.clone();
  session.set(
    once("", 1000),
    Box::new(|| {}),
    Box::new(move |answer| *answered.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer)),
  );
  assert!(matches!(*refused.lock().unwrap_or_else(PoisonError::into_inner), Some(Err(WakeError::Invalid(_)))));
}

// The desktop arm: a schedule opened in a temp dir, a wake a moment out,
// the sink a channel. The process schedule and the sink are global; this is
// the one test that opens one.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[test]
fn the_timer_fires_a_near_wake_and_signals_the_sink() {
  use std::sync::mpsc;
  use std::time::Duration;

  use crate::wake;

  // How far out the wake is set, and how long the test waits for its fire.
  const NEAR_MS: i64 = 50;
  const FIRE_WAIT: Duration = Duration::from_secs(5);
  // How long the test listens for a signal a quiet open must not send.
  const QUIET_WAIT: Duration = Duration::from_millis(100);

  let _facts = super::facts_lock();
  let dir = std::env::temp_dir().join(format!("ore-wake-test-{}", std::process::id()));
  std::fs::create_dir_all(&dir).expect("a temp dir");
  let (tx, rx) = mpsc::channel();
  let tx = Mutex::new(tx);
  wake::on_fire(move || {
    let _ = tx.lock().unwrap_or_else(PoisonError::into_inner).send(());
  });
  wake::open(&dir).expect("the schedule opens");
  let (answer_tx, answer_rx) = mpsc::channel();
  wake::set(
    once("near", wake::now_ms() + NEAR_MS),
    Box::new(|| {}),
    Box::new(move |answer| {
      let _ = answer_tx.send(answer);
    }),
  );
  let record = answer_rx.recv_timeout(FIRE_WAIT).expect("the set answers").expect("the set works");
  assert!(record.armed_exact);
  rx.recv_timeout(FIRE_WAIT).expect("the sink is signalled");
  let fires = wake::take_pending();
  assert_eq!(fires.len(), 1);
  assert_eq!(fires[0].id, "near");
  assert_eq!(wake::list().expect("the schedule lists"), Vec::new());
  // The file holds what the process holds.
  let file = std::fs::read_to_string(dir.join("wakes.json")).expect("the schedule is written");
  assert_eq!(Schedule::decode(&file).expect("the file decodes"), Schedule::default());
  // A host that opens the open schedule again (the Android activity after
  // the receiver's run, in one process) is signalled the fires that wait.
  wake::requeue(fires);
  wake::open(&dir).expect("the schedule is open");
  rx.recv_timeout(FIRE_WAIT).expect("the second open signals the sink");
  let fires = wake::take_pending();
  assert_eq!(fires.len(), 1);
  // A quiet open (the Android receiver, whose trigger drains the queue
  // itself) signals nothing; the fires still wait for that drain.
  wake::requeue(fires);
  wake::open_quiet(&dir).expect("the schedule is open");
  assert!(rx.recv_timeout(QUIET_WAIT).is_err(), "a quiet open signalled the sink");
  assert_eq!(wake::take_pending().len(), 1);
  wake::close();
  let _ = std::fs::remove_dir_all(&dir);
}

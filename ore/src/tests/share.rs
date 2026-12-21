use std::sync::mpsc;

use crate::share::{Session, ShareError, ShareRequest, SharedFile, Slot, REQUESTED_LOG_CAP};

// The sheet claim is one per process: the tests that claim it run one at
// a time.
static SHEET_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn text(text: &str) -> ShareRequest {
  ShareRequest { text: Some(text.to_string()), ..Default::default() }
}

#[test]
fn a_record_only_session_logs_the_share_and_resolves_without_a_sheet() {
  let session = Session::new();
  session.set_record_only();
  let request = ShareRequest {
    title: Some("Board".to_string()),
    text: Some("My board".to_string()),
    url: None,
    files: vec![SharedFile {
      location: "share/board.png".to_string(),
      name: "board.png".to_string(),
      mime: "image/png".to_string(),
    }],
  };
  let (tx, rx) = mpsc::channel();
  session.share(
    session.reserve(),
    request.clone(),
    Box::new(move |result, claim: Option<Slot>| {
      tx.send((result, claim.map(|claim| claim.id()))).expect("send result");
    }),
  );
  // The record-only claim comes back with the answer, holding no sheet.
  assert_eq!(rx.try_recv().expect("answered at once"), (Ok(()), Some(None)));
  assert_eq!(session.requested(), vec![request]);
}

#[test]
fn the_log_keeps_the_newest_shares() {
  let session = Session::new();
  session.set_record_only();
  let total = REQUESTED_LOG_CAP * 2;
  for i in 0..total {
    session.share(session.reserve(), text(&i.to_string()), Box::new(|_, _| {}));
  }
  let requested = session.requested();
  assert_eq!(requested.len(), REQUESTED_LOG_CAP);
  assert_eq!(requested.first(), Some(&text(&(total - REQUESTED_LOG_CAP).to_string())));
  assert_eq!(requested.last(), Some(&text(&(total - 1).to_string())));
}

#[cfg(not(target_os = "android"))]
#[test]
fn a_platform_without_a_sheet_rejects_and_still_logs() {
  let session = Session::new();
  // Refused before anything is prepared for it, and still logged.
  let slot = session.reserve();
  assert_eq!(slot.as_ref().err(), Some(&ShareError::Unavailable));
  let (tx, rx) = mpsc::channel();
  session.share(
    slot,
    text("hello"),
    Box::new(move |result, claim: Option<Slot>| {
      tx.send((result, claim.map(|claim| claim.id()))).expect("send result");
    }),
  );
  // A refused claim has none to hand back.
  assert_eq!(rx.try_recv().expect("answered at once"), (Err(ShareError::Unavailable), None));
  assert_eq!(session.requested(), vec![text("hello")]);
}

#[test]
fn the_sheet_is_claimed_one_share_at_a_time_and_freed_with_its_claim() {
  let _serial = SHEET_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
  // A opens the sheet; B, while it is open, is refused before its files
  // are prepared; C, after A's sheet closed, gets it.
  let a = Slot::claim().expect("A claims the sheet");
  assert_eq!(Slot::claim().err(), Some(ShareError::Busy));
  drop(a);
  let c = Slot::claim().expect("C claims the sheet once A's closed");
  assert!(c.id().is_some());
}

#[test]
fn a_record_only_session_claims_no_sheet() {
  let session = Session::new();
  session.set_record_only();
  let first = session.reserve().expect("first");
  let second = session.reserve().expect("second, while the first is held");
  assert_eq!((first.id(), second.id()), (None, None));
}

#[test]
fn a_claim_handed_back_holds_the_sheet_until_it_is_dropped() {
  let _serial = SHEET_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
  // The answer hands the claim back: the sheet stays taken while the
  // caller finishes with the share (removes a cancelled share's files).
  let claim = Slot::claim().expect("claim the sheet");
  let respond: crate::share::ShareResponder = Box::new(|_, claim| {
    assert_eq!(Slot::claim().err(), Some(ShareError::Busy));
    drop(claim);
    assert!(Slot::claim().is_ok());
  });
  respond(Err(ShareError::Cancelled), Some(claim));
}

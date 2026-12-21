// forge::status: the Fetch standard's status rules.

use crate::status::{is_null_body, is_ok, is_reason_phrase, is_redirect, CONSTRUCTIBLE, DEFAULT_REDIRECT};

#[test]
fn the_status_sets_are_the_standards() {
  for status in [101, 103, 204, 205, 304] {
    assert!(is_null_body(status), "{status} has no body");
  }
  assert!(!is_null_body(200) && !is_null_body(100) && !is_null_body(404));
  for status in [301, 302, 303, 307, 308] {
    assert!(is_redirect(status), "{status} redirects");
  }
  assert!(!is_redirect(300) && !is_redirect(304) && !is_redirect(306));
  assert!(is_redirect(DEFAULT_REDIRECT));
  assert!(is_ok(200) && is_ok(299));
  assert!(!is_ok(199) && !is_ok(300));
  assert!(CONSTRUCTIBLE.contains(&200) && CONSTRUCTIBLE.contains(&599));
  assert!(!CONSTRUCTIBLE.contains(&199) && !CONSTRUCTIBLE.contains(&600));
}

#[test]
fn a_reason_phrase_is_tab_space_visible_ascii_and_latin1() {
  assert!(is_reason_phrase(""));
  assert!(is_reason_phrase("Not Found"));
  assert!(is_reason_phrase("a\tb ~"));
  assert!(is_reason_phrase("caf\u{E9}\u{FF}"));
  assert!(!is_reason_phrase("a\nb"));
  assert!(!is_reason_phrase("a\u{7F}"));
  assert!(!is_reason_phrase("\u{100}"));
}

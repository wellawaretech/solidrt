//! The Fetch standard's rules for an HTTP status, engine-free and in every
//! build (the Fetch types exist without the `http` feature): the statuses a
//! constructed `Response` may have, the null body statuses, the redirect
//! statuses, `ok`, and a reason phrase. What flux's `Response` checks, and
//! what the fetch client follows redirects by.

use std::ops::RangeInclusive;

/// The statuses a constructed response may have.
pub const CONSTRUCTIBLE: RangeInclusive<u16> = 200..=599;
/// The statuses whose response has no body (the standard's null body
/// status).
const NULL_BODY: [u16; 5] = [101, 103, 204, 205, 304];
/// The redirect statuses: what `Response.redirect` takes and what a fetch
/// follows.
const REDIRECT: [u16; 5] = [301, 302, 303, 307, 308];
/// The status `Response.redirect` has without one.
pub const DEFAULT_REDIRECT: u16 = 302;
/// The statuses `ok` is true for.
const OK: RangeInclusive<u16> = 200..=299;

/// Whether a response of `status` has no body.
pub fn is_null_body(status: u16) -> bool {
  NULL_BODY.contains(&status)
}

/// Whether `status` is a redirect status.
pub fn is_redirect(status: u16) -> bool {
  REDIRECT.contains(&status)
}

/// Whether `status` is an ok status (200 to 299), the `ok` attribute.
pub fn is_ok(status: u16) -> bool {
  OK.contains(&status)
}

/// Whether `text` is a reason phrase: tabs, spaces, visible ASCII and the
/// code points U+0080 to U+00FF (a byte each on the wire), nothing else.
pub fn is_reason_phrase(text: &str) -> bool {
  text
    .chars()
    .all(|c| c == '\t' || c == ' ' || ('\u{21}'..='\u{7E}').contains(&c) || ('\u{80}'..='\u{FF}').contains(&c))
}

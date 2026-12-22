//! The request-stream scan behind the header bound (`http_head`): a head is
//! open from its first byte to its end, wherever it falls in the stream; a
//! body, a chunked body with its trailers, and the empty lines between
//! requests open none.

use crate::http_head::{HeadClock, HeadIo};

/// A scan of its own, and its clock.
fn scan() -> (HeadIo<()>, HeadClock) {
  let clock = HeadClock::new();
  (HeadIo::new((), clock.clone()), clock)
}

#[test]
fn a_head_is_open_from_its_first_byte_to_its_end() {
  let (mut io, clock) = scan();
  assert!(!clock.is_open());
  io.feed(b"GET / HTTP/1.1\r\nHo");
  assert!(clock.is_open());
  io.feed(b"st: x\r\n");
  assert!(clock.is_open());
  io.feed(b"\r\n");
  assert!(!clock.is_open());
}

#[test]
fn a_body_of_a_known_length_opens_no_head() {
  let (mut io, clock) = scan();
  io.feed(b"POST / HTTP/1.1\r\nContent-Length: 10\r\n\r\nhello");
  assert!(!clock.is_open());
  io.feed(b"world");
  assert!(!clock.is_open(), "the body's bytes are no head");
  io.feed(b"G");
  assert!(clock.is_open(), "the next request's first byte");
}

#[test]
fn a_chunked_body_and_its_trailers_open_no_head() {
  let (mut io, clock) = scan();
  io.feed(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5;ext=1\r\nhel");
  assert!(!clock.is_open());
  io.feed(b"lo\r\n0\r\nX-Sum: 1\r\n");
  assert!(!clock.is_open());
  io.feed(b"\r\n");
  assert!(!clock.is_open());
  io.feed(b"POST / HTTP/1.1\r\nTransfer-Encoding: gzip, chunked\r\n\r\n0\r\n\r\n");
  assert!(!clock.is_open(), "no trailers");
  io.feed(b"G");
  assert!(clock.is_open());
}

#[test]
fn empty_lines_between_requests_open_no_head() {
  let (mut io, clock) = scan();
  io.feed(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n\r\n");
  assert!(!clock.is_open());
  io.feed(b"\r\n\n");
  assert!(!clock.is_open());
}

#[test]
fn a_pipelined_head_is_open_from_its_first_byte_in_the_same_read() {
  let (mut io, clock) = scan();
  io.feed(b"GET /a HTTP/1.1\r\nHost: x\r\n\r\nGET /b HTTP/1.1\r\n");
  assert!(clock.is_open(), "the second head, behind the first");
  let (first, _) = clock.start();
  io.feed(b"Host: x\r\n\r\nGET /c");
  assert!(clock.is_open());
  assert_ne!(clock.start().0, first, "a newer head has a start of its own");
}

#[test]
fn a_stream_that_breaks_the_framing_stops_the_scan() {
  let (mut io, clock) = scan();
  io.feed(b"\x16\x03\x01 not http\r\n\r\n");
  assert!(!clock.is_open());
  io.feed(b"GET / HTTP/1.1\r\n");
  assert!(!clock.is_open(), "stopped: hyper refuses the stream itself");
  let (mut io, clock) = scan();
  io.feed(b"POST / HTTP/1.1\r\nTransfer-Encoding: gzip\r\n\r\n");
  assert!(!clock.is_open());
  io.feed(b"GET");
  assert!(!clock.is_open(), "a request coding that is not chunked last stops it");
}

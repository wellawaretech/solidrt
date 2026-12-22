//! Where an HTTP/1 server connection's request stream stands: inside a
//! request head, inside a body, or between requests. `HeadIo` sits on the
//! stream hyper reads (above TLS) and follows the framing of every byte that
//! passes (httparse, hyper's own head parser, for the heads and the chunk
//! sizes), so the first byte of a head is seen when it is read, whether the
//! previous request is still in flight (pipelined) or not. `HeadClock` holds
//! what it saw: whether a head is open and since when. It is what the header
//! bound (`http::drive`) and the idle test (`InFlight::idle`) read. A stream
//! that breaks the framing stops the scan: hyper refuses it on its own.

use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

/// The most bytes a head (or a chunk-size line, or a trailer block) is
/// scanned for: hyper's own read buffer bound (`max_buf_size`'s default); a
/// head past it is hyper's to refuse, and the scan stops.
const SCAN_MAX_BYTES: usize = 8192 + 4096 * 100;

/// The most headers a scanned head may hold: hyper's own default.
const HEAD_MAX_HEADERS: usize = 100;

/// The end of a line, and of a trailer block.
const CRLF: &[u8] = b"\r\n";
const BLANK_LINE: &[u8] = b"\r\n\r\n";

/// Whether a head is open on a connection, and since when: shared by its
/// `HeadIo` (which opens and closes it) and its watchers.
#[derive(Clone)]
pub(crate) struct HeadClock(Arc<ClockInner>);

struct ClockInner {
  base: tokio::time::Instant,
  open: AtomicBool,
  /// Nanoseconds from `base` to the first byte of the open (or last) head.
  start: AtomicU64,
  /// Notified when a head opens.
  opened: tokio::sync::Notify,
}

impl HeadClock {
  pub(crate) fn new() -> HeadClock {
    HeadClock(Arc::new(ClockInner {
      base: tokio::time::Instant::now(),
      open: AtomicBool::new(false),
      start: AtomicU64::new(0),
      opened: tokio::sync::Notify::new(),
    }))
  }

  fn open(&self) {
    let at = u64::try_from(self.0.base.elapsed().as_nanos()).unwrap_or(u64::MAX);
    self.0.start.store(at, Ordering::Release);
    self.0.open.store(true, Ordering::Release);
    self.0.opened.notify_one();
  }

  fn close(&self) {
    self.0.open.store(false, Ordering::Release);
  }

  /// Whether a head is open: some of it read, not all.
  pub(crate) fn is_open(&self) -> bool {
    self.0.open.load(Ordering::Acquire)
  }

  /// The first byte of the latest head, as an id (it differs per head) and
  /// as an instant.
  pub(crate) fn start(&self) -> (u64, tokio::time::Instant) {
    let at = self.0.start.load(Ordering::Acquire);
    (at, self.0.base + Duration::from_nanos(at))
  }

  /// Resolves when a head opens (or opened since the last wait).
  pub(crate) async fn opened(&self) {
    self.0.opened.notified().await;
  }
}

/// Where the scan is in the request stream.
enum Scan {
  /// Between requests (empty) or inside a head (the bytes of it so far).
  Head(Vec<u8>),
  /// Inside a body of a known length: the bytes of it still to come.
  Body(u64),
  /// Inside a chunked body: the chunk-size line so far.
  ChunkSize(Vec<u8>),
  /// Inside a chunk: its bytes still to come, then its line end.
  ChunkData(u64),
  ChunkEnd(usize),
  /// The trailer block after the last chunk, so far.
  Trailers(Vec<u8>),
  /// The stream broke the framing (or is no HTTP any more): not followed.
  Stopped,
}

/// A request stream that reports its heads to a `HeadClock`; the bytes pass
/// through unchanged.
pub(crate) struct HeadIo<T> {
  inner: T,
  scan: Scan,
  clock: HeadClock,
}

impl<T> HeadIo<T> {
  pub(crate) fn new(inner: T, clock: HeadClock) -> HeadIo<T> {
    HeadIo { inner, scan: Scan::Head(Vec::new()), clock }
  }

  /// Follow `data`, the next bytes of the stream.
  fn follow(&mut self, mut data: &[u8]) {
    while !data.is_empty() {
      let scan = std::mem::replace(&mut self.scan, Scan::Stopped);
      let (next, rest) = self.step(scan, data);
      self.scan = next;
      data = rest;
    }
  }

  /// One step of the scan over `data`: the next state and what is left.
  fn step<'a>(&self, scan: Scan, data: &'a [u8]) -> (Scan, &'a [u8]) {
    match scan {
      Scan::Stopped => (Scan::Stopped, &[]),
      Scan::Head(mut head) => {
        if head.is_empty() {
          // Empty lines before a request line are no request (RFC 9112 2.2).
          let skipped = data.iter().take_while(|b| **b == b'\r' || **b == b'\n').count();
          let data = &data[skipped..];
          if data.is_empty() {
            return (Scan::Head(head), data);
          }
          self.clock.open();
          // The common case: the whole head in this read, parsed in place.
          return match parse_head(data) {
            Parsed::Complete(len, framing) => (self.after_head(framing), &data[len..]),
            Parsed::Partial => (bounded(Scan::Head(data.to_vec()), data.len()), &[]),
            Parsed::Broken => (self.stop(), &[]),
          };
        }
        let had = head.len();
        head.extend_from_slice(data);
        match parse_head(&head) {
          Parsed::Complete(len, framing) => (self.after_head(framing), &data[len - had..]),
          Parsed::Partial => {
            let len = head.len();
            (bounded(Scan::Head(head), len), &[])
          }
          Parsed::Broken => (self.stop(), &[]),
        }
      }
      Scan::Body(left) => {
        let take = usize::try_from(left).unwrap_or(usize::MAX).min(data.len());
        let left = left - take as u64;
        (if left == 0 { Scan::Head(Vec::new()) } else { Scan::Body(left) }, &data[take..])
      }
      Scan::ChunkSize(mut line) => {
        let had = line.len();
        line.extend_from_slice(data);
        match httparse::parse_chunk_size(&line) {
          Ok(httparse::Status::Complete((len, 0))) => (Scan::Trailers(Vec::new()), &data[len - had..]),
          Ok(httparse::Status::Complete((len, size))) => (Scan::ChunkData(size), &data[len - had..]),
          Ok(httparse::Status::Partial) => {
            let len = line.len();
            (bounded(Scan::ChunkSize(line), len), &[])
          }
          Err(_) => (self.stop(), &[]),
        }
      }
      Scan::ChunkData(left) => {
        let take = usize::try_from(left).unwrap_or(usize::MAX).min(data.len());
        let left = left - take as u64;
        (if left == 0 { Scan::ChunkEnd(CRLF.len()) } else { Scan::ChunkData(left) }, &data[take..])
      }
      Scan::ChunkEnd(left) => {
        let take = left.min(data.len());
        let left = left - take;
        (if left == 0 { Scan::ChunkSize(Vec::new()) } else { Scan::ChunkEnd(left) }, &data[take..])
      }
      Scan::Trailers(mut block) => {
        let had = block.len();
        block.extend_from_slice(data);
        // No trailers: the line end right away; else up to a blank line.
        let end = match block.starts_with(CRLF) {
          true => Some(CRLF.len()),
          false => block.windows(BLANK_LINE.len()).position(|w| w == BLANK_LINE).map(|at| at + BLANK_LINE.len()),
        };
        match end {
          Some(end) => (Scan::Head(Vec::new()), &data[end - had..]),
          None => {
            let len = block.len();
            (bounded(Scan::Trailers(block), len), &[])
          }
        }
      }
    }
  }

  /// A head ended: its body next, or the next head.
  fn after_head(&self, framing: Framing) -> Scan {
    self.clock.close();
    match framing {
      Framing::Chunked => Scan::ChunkSize(Vec::new()),
      Framing::Length(0) | Framing::None => Scan::Head(Vec::new()),
      Framing::Length(len) => Scan::Body(len),
    }
  }

  fn stop(&self) -> Scan {
    self.clock.close();
    Scan::Stopped
  }
}

/// `scan`, or `Stopped` once what it holds (`len` bytes) is past
/// `SCAN_MAX_BYTES`.
fn bounded(scan: Scan, len: usize) -> Scan {
  match len > SCAN_MAX_BYTES {
    true => Scan::Stopped,
    false => scan,
  }
}

/// How a request's body is framed (RFC 9112 6.3): chunked when its last
/// transfer coding is, else by its length, else it has none.
enum Framing {
  Chunked,
  Length(u64),
  None,
}

enum Parsed {
  Complete(usize, Framing),
  Partial,
  Broken,
}

/// The head at the start of `bytes`: its length and its body's framing.
fn parse_head(bytes: &[u8]) -> Parsed {
  let mut headers = [httparse::EMPTY_HEADER; HEAD_MAX_HEADERS];
  let mut request = httparse::Request::new(&mut headers);
  let len = match request.parse(bytes) {
    Ok(httparse::Status::Complete(len)) => len,
    Ok(httparse::Status::Partial) => return Parsed::Partial,
    Err(_) => return Parsed::Broken,
  };
  let mut framing = Framing::None;
  for header in request.headers.iter() {
    if header.name.eq_ignore_ascii_case("transfer-encoding") {
      let last = header.value.rsplit(|b| *b == b',').next().unwrap_or_default();
      match last.trim_ascii().eq_ignore_ascii_case(b"chunked") {
        true => framing = Framing::Chunked,
        // A request whose last coding is not chunked: hyper refuses it.
        false => return Parsed::Broken,
      }
    } else if header.name.eq_ignore_ascii_case("content-length") && !matches!(framing, Framing::Chunked) {
      match std::str::from_utf8(header.value).ok().and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(length) => framing = Framing::Length(length),
        None => return Parsed::Broken,
      }
    }
  }
  Parsed::Complete(len, framing)
}

impl<T: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for HeadIo<T> {
  fn poll_read(
    self: Pin<&mut Self>,
    cx: &mut Context<'_>,
    buf: &mut tokio::io::ReadBuf<'_>,
  ) -> Poll<std::io::Result<()>> {
    let this = self.get_mut();
    let before = buf.filled().len();
    let read = Pin::new(&mut this.inner).poll_read(cx, buf);
    if matches!(read, Poll::Ready(Ok(()))) && !matches!(this.scan, Scan::Stopped) {
      this.follow(&buf.filled()[before..]);
    }
    read
  }
}

impl<T: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for HeadIo<T> {
  fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<std::io::Result<usize>> {
    Pin::new(&mut self.inner).poll_write(cx, data)
  }

  fn poll_write_vectored(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
    bufs: &[std::io::IoSlice<'_>],
  ) -> Poll<std::io::Result<usize>> {
    Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
  }

  fn is_write_vectored(&self) -> bool {
    self.inner.is_write_vectored()
  }

  fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
    Pin::new(&mut self.inner).poll_flush(cx)
  }

  fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
    Pin::new(&mut self.inner).poll_shutdown(cx)
  }
}

#[cfg(test)]
impl<T> HeadIo<T> {
  /// Follow `data` as if read, for a test of the scan.
  pub(crate) fn feed(&mut self, data: &[u8]) {
    self.follow(data);
  }
}

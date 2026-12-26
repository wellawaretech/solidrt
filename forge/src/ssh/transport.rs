//! The stream under russh, with a switch that ends it.
//!
//! russh's loop can wait for a peer that never answers, for the app's own
//! function and for a slow channel, and a loop that waits does not see that
//! it should end. So ending a session never asks russh: the `Switch` takes
//! the stream away, every read and write of russh's then fails, and the
//! peer sees the socket close.
//!
//! A session that this side closes ends more slowly: russh says goodbye, and
//! the stream lingers for a moment so the goodbye arrives.
//!
//! The transport also does what russh leaves out during a write: it reads
//! ahead, so two sides that write at once do not wait for each other, and it
//! ends a session whose write makes no progress. While russh waits for the
//! app, `peer_left` reads ahead, so a server that goes is seen then too.

use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::sync::watch;
use tokio::time::Sleep;

use super::error::{SshError, SshErrorCode, CONNECTION_CLOSED};
use super::SSH_AHEAD_BASE_BYTES;

/// How much one read ahead asks the stream for; on the stack. A stream that
/// lingers is read in the same parts.
const AHEAD_CHUNK_BYTES: usize = 16 * 1024;

/// What a session runs over: a socket, a TLS stream, a channel of another
/// session.
pub(crate) trait Duplex: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Duplex for T {}

/// Why a session ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum End {
  /// This side closed it.
  Closed,
  /// The time for connecting and logging in passed.
  Timeout,
  /// A write made no progress for as long as the keepalive allows.
  Stalled,
  /// The server did not answer the keepalive.
  KeepAlive,
  Failed(SshError),
  /// russh's loop ended and gave no reason.
  Gone,
}

impl End {
  /// What a caller that waits for the session gets. `phase` as in
  /// `SshError::from_russh`.
  pub(crate) fn into_error(self, phase: &str) -> SshError {
    let (code, text) = match self {
      End::Closed => (SshErrorCode::Disconnected, "the session was closed"),
      End::Timeout => (SshErrorCode::Timeout, "no answer in the given time"),
      End::Stalled => (SshErrorCode::Disconnected, "the server takes no more data"),
      End::KeepAlive => (SshErrorCode::Disconnected, "the server does not answer"),
      End::Gone => (SshErrorCode::Disconnected, CONNECTION_CLOSED),
      End::Failed(error) => return error,
    };
    SshError::new(code, format!("{phase}: {text}"))
  }
}

/// The stream, and who waits for it.
#[derive(Default)]
struct Line {
  stream: Option<Box<dyn Duplex>>,
  /// The stream after a goodbye: russh has it no more, and `linger` reads it
  /// to its end.
  parting: Option<Box<dyn Duplex>>,
  read: Option<Waker>,
  write: Option<Waker>,
  /// What was read while russh did not.
  ahead: VecDeque<u8>,
  /// What came after `ahead`: the end of the stream, or an error.
  after: Option<io::Result<()>>,
}

impl Line {
  /// Takes what the peer sent, up to `most` bytes that russh did not read
  /// yet. Returns whether there is something new for the reader.
  fn read_ahead(&mut self, most: usize, cx: &mut Context<'_>) -> bool {
    let Some(stream) = &mut self.stream else { return false };
    let mut new = false;
    while self.after.is_none() && self.ahead.len() < most {
      let mut chunk = [0u8; AHEAD_CHUNK_BYTES];
      let mut buf = ReadBuf::new(&mut chunk);
      match Pin::new(&mut *stream).poll_read(cx, &mut buf) {
        Poll::Pending => break,
        Poll::Ready(Ok(())) if !buf.filled().is_empty() => self.ahead.extend(buf.filled()),
        Poll::Ready(end) => self.after = Some(end),
      }
      new = true;
    }
    new
  }

  /// The reader that has to ask again after a `read_ahead` with `cx`: the
  /// stream now wakes the task of `cx`, or there is something new.
  fn passed_over(&mut self, new: bool, cx: &Context<'_>) -> Option<Waker> {
    self.read.take().filter(|reader| new || !reader.will_wake(cx.waker()))
  }
}

#[derive(Default)]
struct Status {
  end: Option<End>,
  /// The stream lingers when russh lets go of it. Set by `close` alone: only
  /// its caller waits to end the lingering.
  lingers: bool,
  /// The stream was taken away; none is connected after that.
  cut: bool,
}

struct SwitchInner {
  line: Mutex<Line>,
  status: watch::Sender<Status>,
  credit: AtomicUsize,
}

/// Ends a session from any thread, in every phase: also before there is a
/// stream.
#[derive(Clone)]
pub(crate) struct Switch(Arc<SwitchInner>);

impl Switch {
  pub(crate) fn new() -> Switch {
    Switch(Arc::new(SwitchInner {
      line: Mutex::default(),
      status: watch::Sender::default(),
      credit: AtomicUsize::new(0),
    }))
  }

  fn line(&self) -> MutexGuard<'_, Line> {
    self.0.line.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Puts `stream` under the switch. On a switch that is cut already the
  /// stream is dropped, and the transport's reads and writes fail.
  /// `stall`: how long a write may go without progress.
  pub(crate) fn connect(&self, stream: Box<dyn Duplex>, stall: Option<Duration>) -> Transport {
    let mut line = self.line();
    if !self.0.status.borrow().cut {
      line.stream = Some(stream);
    }
    drop(line);
    Transport { switch: self.clone(), stall, armed: None }
  }

  /// Ends the session: records `end`, unless a reason is there already, and
  /// cuts. The first reason wins.
  pub(crate) fn trip(&self, end: End) {
    self.record(end, false);
    self.cut();
  }

  /// Records `end` and leaves the stream alone. Returns whether it is the
  /// first reason.
  fn record(&self, end: End, lingers: bool) -> bool {
    self.0.status.send_if_modified(|status| {
      let first = status.end.is_none();
      if first {
        status.end = Some(end);
        status.lingers = lingers;
      }
      first
    })
  }

  /// Ends the session as this side's own wish, and leaves the stream for a
  /// goodbye: whoever calls this calls `linger` next. Returns `false` for a
  /// session that ended already.
  pub(crate) fn close(&self) -> bool {
    self.record(End::Closed, true)
  }

  /// Takes the stream away: it closes, and what waits for it fails. A stream
  /// that lingers goes on.
  pub(crate) fn cut(&self) {
    self.take_away(false);
  }

  /// `cut`, or with `parts` and after a `close` the begin of the lingering.
  fn take_away(&self, parts: bool) {
    let (stream, _unread, wakers) = {
      let mut line = self.line();
      let line = &mut *line;
      let mut lingers = false;
      // Under the lock, so `connect` puts no stream here afterwards.
      self.0.status.send_if_modified(|status| {
        lingers = parts && status.lingers;
        !std::mem::replace(&mut status.cut, true)
      });
      let mut stream = line.stream.take();
      if lingers && stream.is_some() {
        line.parting = stream.take();
      }
      (stream, std::mem::take(&mut line.ahead), [line.read.take(), line.write.take()])
    };
    // Outside the lock: a stream's drop and a waker run code of others.
    drop(stream);
    for waker in wakers.into_iter().flatten() {
      waker.wake();
    }
  }

  /// The end of a `close`: sends `goodbye`, ends this side of the stream,
  /// and reads what the peer still sends to the end of its side. A socket
  /// that closes with unread bytes is reset, and the reset overtakes the
  /// goodbye. After `grace` the stream closes however far this came.
  pub(crate) async fn linger(&self, grace: Duration, goodbye: impl Future<Output = bool>) {
    let parting = async {
      if !goodbye.await {
        return;
      }
      self.gone().await;
      let Some(mut stream) = self.line().parting.take() else { return };
      // A peer that is gone ends the reads too.
      let _ = stream.shutdown().await;
      let mut unread = vec![0; AHEAD_CHUNK_BYTES];
      while matches!(stream.read(&mut unread).await, Ok(1..)) {}
    };
    let _ = tokio::time::timeout(grace, parting).await;
    self.cut();
    let late = self.line().parting.take();
    drop(late);
  }

  /// Resolves with the reason once the session ended. Every wait of
  /// `forge::ssh` for the server selects on it: russh does not wake each of
  /// them.
  pub(crate) fn ended(&self) -> impl Future<Output = End> + Send + 'static {
    let mut status = self.0.status.subscribe();
    async move {
      match status.wait_for(|status| status.end.is_some()).await {
        Ok(status) => status.end.clone().unwrap_or(End::Gone),
        Err(_) => End::Gone,
      }
    }
  }

  /// How far a waiting write reads ahead beside `SSH_AHEAD_BASE_BYTES`: a
  /// window for each open channel. A peer cannot have more under way than
  /// it was given, so a write always goes on in the end.
  pub(crate) fn credit(&self) -> &AtomicUsize {
    &self.0.credit
  }

  /// The most that is read ahead.
  fn ahead_max(&self) -> usize {
    SSH_AHEAD_BASE_BYTES + self.0.credit.load(Ordering::Relaxed)
  }

  /// Resolves when the peer closed its side, or the stream is gone. For a
  /// time in which russh reads nothing; what comes in stays for it. A peer
  /// that sends more than `ahead_max` in that time is not watched further.
  pub(crate) async fn peer_left(&self) {
    std::future::poll_fn(|cx| {
      let mut line = self.line();
      let new = line.read_ahead(self.ahead_max(), cx);
      let left = line.stream.is_none() || line.after.is_some();
      let reader = line.passed_over(new, cx);
      drop(line);
      if let Some(reader) = reader {
        reader.wake();
      }
      if left {
        Poll::Ready(())
      } else {
        Poll::Pending
      }
    })
    .await
  }

  /// Resolves once the stream is gone.
  pub(crate) async fn gone(&self) {
    // Fails only without a sender, which `self` holds.
    let _ = self.0.status.subscribe().wait_for(|status| status.cut).await;
  }
}

/// The stream as russh sees it.
pub(crate) struct Transport {
  switch: Switch,
  stall: Option<Duration>,
  /// Runs while a write waits.
  armed: Option<Pin<Box<Sleep>>>,
}

fn cut_error() -> io::Error {
  io::Error::new(io::ErrorKind::BrokenPipe, "The session ended")
}

impl Transport {
  /// One write or flush: polls `io`, and reads ahead while it waits.
  fn poll_out<T>(
    &mut self,
    cx: &mut Context<'_>,
    io: impl FnOnce(Pin<&mut (dyn Duplex + 'static)>, &mut Context<'_>) -> Poll<io::Result<T>>,
  ) -> Poll<io::Result<T>> {
    let switch = self.switch.clone();
    let mut guard = switch.line();
    let line = &mut *guard;
    let Some(stream) = line.stream.as_deref_mut() else { return Poll::Ready(Err(cut_error())) };
    if let Poll::Ready(result) = io(Pin::new(&mut *stream), cx) {
      self.armed = None;
      return Poll::Ready(result);
    }
    // A peer that writes before it reads would otherwise wait for this side
    // as this side waits for it.
    let new = line.read_ahead(switch.ahead_max(), cx);
    let reader = line.passed_over(new, cx);
    line.write = Some(cx.waker().clone());
    drop(guard);
    if let Some(reader) = reader {
      reader.wake();
    }
    let Some(stall) = self.stall else { return Poll::Pending };
    let timer = self.armed.get_or_insert_with(|| Box::pin(tokio::time::sleep(stall)));
    if timer.as_mut().poll(cx).is_pending() {
      return Poll::Pending;
    }
    self.switch.trip(End::Stalled);
    Poll::Ready(Err(cut_error()))
  }
}

impl Drop for Transport {
  /// However russh lets go of it, the stream closes, or lingers after a
  /// `close`.
  fn drop(&mut self) {
    self.switch.take_away(true);
  }
}

impl AsyncRead for Transport {
  fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
    let mut line = self.switch.line();
    let line = &mut *line;
    let Some(stream) = line.stream.as_deref_mut() else { return Poll::Ready(Err(cut_error())) };
    if !line.ahead.is_empty() {
      let (front, _) = line.ahead.as_slices();
      let taken = front.len().min(buf.remaining());
      buf.put_slice(&front[..taken]);
      line.ahead.drain(..taken);
      if line.ahead.is_empty() {
        // Gives back what a large read-ahead held.
        line.ahead = VecDeque::new();
      }
      return Poll::Ready(Ok(()));
    }
    match &mut line.after {
      Some(Ok(())) => return Poll::Ready(Ok(())),
      // The error once, the end of the stream from then on.
      Some(error) => return Poll::Ready(std::mem::replace(error, Ok(()))),
      None => {}
    }
    let read = Pin::new(stream).poll_read(cx, buf);
    if read.is_pending() {
      line.read = Some(cx.waker().clone());
    }
    read
  }
}

impl AsyncWrite for Transport {
  fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
    self.poll_out(cx, |stream, cx| stream.poll_write(cx, data))
  }

  fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    self.poll_out(cx, |stream, cx| stream.poll_flush(cx))
  }

  /// One attempt, then the stream goes as in `drop`, and always `Ok`: russh
  /// gives the reason a session ended only after a shutdown that succeeds. So
  /// no reason is recorded here.
  fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    let this = &mut *self;
    if let Some(stream) = this.switch.line().stream.as_deref_mut() {
      let _ = Pin::new(stream).poll_shutdown(cx);
    }
    this.switch.take_away(true);
    Poll::Ready(Ok(()))
  }
}

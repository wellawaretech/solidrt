//! The channels of a session: remote programs and connections from the
//! server, their streams and their end.
//!
//! Each channel has a task on the forge I/O runtime, its pump. It takes the
//! channel's messages out of russh's queue, which is what gives the server
//! new window, and puts the data into two buffers that the host reads:
//!
//! - stdout holds the pump back once it is full, so the remote program
//!   waits. Other channels go on, since each has a queue of its own.
//! - stderr holds stdout back once, for `SSH_STDERR_WAIT_MS` without a read.
//!   Then it fails, and what comes later is dropped.
//! - The exit does not come through the queue: russh's callbacks give it
//!   (`Channels`), so a program's end is known while its stdout is held.
//!
//! Nothing here waits for russh alone. A wait ends with the session, whose
//! `Switch` works while russh's loop is stuck, and with the channel. The
//! host's side holds buffers, tokens and watches only. When its last handle
//! is dropped, the channel closes.
//!
//! A program can live on after its channel. `kill`, a timeout and an output
//! that is too large ask the server for a SIGKILL before the close. A drop
//! does not, so a program that is to go on without a handle can.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::io;
use std::pin::{pin, Pin};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{ready, Context, Poll, Waker};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use futures_core::Stream;
use russh::client::Msg;
use russh::{Channel, ChannelId, ChannelMsg, ChannelOpenFailure, ChannelReadHalf, ChannelWriteHalf, Sig};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{oneshot, watch, Notify, OwnedMutexGuard};
use tokio::task::JoinHandle;
use tokio::time::{timeout_at, Instant};
use tokio_util::sync::CancellationToken;

use super::client::{peer_name, Link, SessionGuard};
use super::error::{clip, SshError, SshErrorCode};
use super::transport::{End, Switch};
use super::{
  SSH_ADJUST_BACKLOG, SSH_ORIGIN, SSH_OUTPUT_MAX_BYTES, SSH_STDIN_CHUNK_BYTES, SSH_TERM, SSH_UNREAD_MAX_BYTES,
  SSH_WINDOW_BYTES,
};
use crate::io_runtime;
use crate::stream::{read_to_end, ByteStream, ReadToEndError};
use crate::value::Value;

/// The kind of extended data that is stderr (RFC 4254, 5.2); it has no
/// other.
const STDERR: u32 = 1;

/// A message smaller than this joins the one before it in a buffer. An entry
/// of a buffer costs about as much as 64 bytes of data, so many small
/// messages would take far more memory than their bytes.
const JOIN_BELOW_BYTES: usize = 8 * 1024;

/// The most that small messages join to: a larger buffer is copied when it
/// grows.
const JOINED_MAX_BYTES: usize = 64 * 1024;

// ---- Options -----------------------------------------------------------------

/// How much unread output a channel holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnreadLimits {
  stdout: usize,
  stderr: usize,
}

impl UnreadLimits {
  /// `None` is the default, `SSH_UNREAD_MAX_BYTES`.
  pub fn new(stdout: Option<usize>, stderr: Option<usize>) -> Result<UnreadLimits, String> {
    for (name, limit) in [("maxUnreadStdout", stdout), ("maxUnreadStderr", stderr)] {
      if limit == Some(0) {
        return Err(format!("{name} must be more than 0"));
      }
    }
    Ok(UnreadLimits { stdout: stdout.unwrap_or(SSH_UNREAD_MAX_BYTES), stderr: stderr.unwrap_or(SSH_UNREAD_MAX_BYTES) })
  }
}

impl Default for UnreadLimits {
  fn default() -> UnreadLimits {
    UnreadLimits { stdout: SSH_UNREAD_MAX_BYTES, stderr: SSH_UNREAD_MAX_BYTES }
  }
}

/// A terminal for the remote program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pty {
  cols: u32,
  rows: u32,
  term: String,
}

impl Pty {
  /// `term`: the value of the program's `TERM`, `SSH_TERM` without one.
  pub fn new(cols: u32, rows: u32, term: Option<&str>) -> Result<Pty, String> {
    check_size(cols, rows)?;
    let term = term.unwrap_or(SSH_TERM);
    check_text("pty.term", term)?;
    Ok(Pty { cols, rows, term: term.to_string() })
  }
}

fn check_size(cols: u32, rows: u32) -> Result<(), String> {
  if cols == 0 || rows == 0 {
    return Err("A terminal has at least 1 column and 1 row".into());
  }
  Ok(())
}

/// The server reads `text` as a C string, so a NUL would cut it.
fn check_text(name: &str, text: &str) -> Result<(), String> {
  if text.contains('\0') {
    return Err(format!("{name} must not hold a NUL character"));
  }
  Ok(())
}

/// What a shell and a command start with. Without `Debug`, as all that holds
/// a variable, a line or stdin: they can be secret.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ShellOptions {
  env: Vec<(String, String)>,
  pty: Option<Pty>,
  limits: UnreadLimits,
}

impl ShellOptions {
  pub fn new(env: Vec<(String, String)>, pty: Option<Pty>, limits: UnreadLimits) -> Result<ShellOptions, String> {
    for (name, value) in &env {
      if name.is_empty() || name.contains(['=', '\0']) {
        return Err(format!("env: \"{}\" is no name of a variable", clip(name)));
      }
      check_text(&format!("env.{name}"), value)?;
    }
    Ok(ShellOptions { env, pty, limits })
  }
}

#[derive(Clone, PartialEq, Eq)]
pub struct CommandOptions {
  pub shell: ShellOptions,
  /// Goes to the program first. `spawn` leaves stdin open after it.
  pub stdin: Option<Vec<u8>>,
  /// `output` counts from its call, so with the time to open the channel and
  /// to start the program, and then fails. `spawn` counts from when the
  /// program runs. Both then do what `Child::kill` does.
  pub timeout: Option<Duration>,
  /// Of `output()`, for stdout and for stderr. Over it, `output` does what
  /// `Child::kill` does, and fails.
  pub max_output: u64,
}

impl Default for CommandOptions {
  fn default() -> CommandOptions {
    CommandOptions { shell: ShellOptions::default(), stdin: None, timeout: None, max_output: SSH_OUTPUT_MAX_BYTES }
  }
}

/// The signals of RFC 4254, 6.10. A server takes no other name.
pub(crate) const SIGNALS: [&str; 13] = [
  "SIGABRT", "SIGALRM", "SIGFPE", "SIGHUP", "SIGILL", "SIGINT", "SIGKILL", "SIGPIPE", "SIGQUIT", "SIGSEGV", "SIGTERM",
  "SIGUSR1", "SIGUSR2",
];
const SIGNAL_PREFIX: &str = "SIG";
/// What `Child::kill` asks for.
const KILL: &str = "SIGKILL";

/// `name` of `SIGNALS` for russh, which puts the text on the wire as it is.
fn to_russh(name: &str) -> Sig {
  Sig::Custom(name.trim_start_matches(SIGNAL_PREFIX).to_string())
}

pub(super) fn signal_name(signal: &Sig) -> String {
  let name = match signal {
    Sig::ABRT => "ABRT",
    Sig::ALRM => "ALRM",
    Sig::FPE => "FPE",
    Sig::HUP => "HUP",
    Sig::ILL => "ILL",
    Sig::INT => "INT",
    Sig::KILL => "KILL",
    Sig::PIPE => "PIPE",
    Sig::QUIT => "QUIT",
    Sig::SEGV => "SEGV",
    Sig::TERM => "TERM",
    Sig::USR1 => "USR1",
    Sig::Custom(name) => &clip(name),
  };
  format!("{SIGNAL_PREFIX}{name}")
}

/// How a remote program ended. Both are `None` when the server did not say,
/// after `Child::kill`, and after the `CommandOptions::timeout` of a `spawn`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exit {
  pub code: Option<u32>,
  pub signal: Option<String>,
}

impl Exit {
  pub fn success(&self) -> bool {
    self.code == Some(0)
  }
}

impl Exit {
  fn fields(self) -> Vec<(&'static str, Value)> {
    let success = self.success();
    vec![("code", Value::from(self.code)), ("signal", Value::from(self.signal)), ("success", Value::from(success))]
  }
}

/// `{ code, signal, success }`.
impl From<Exit> for Value {
  fn from(exit: Exit) -> Value {
    Value::map(exit.fields())
  }
}

// ---- The buffers ---------------------------------------------------------------

/// What a stderr fails with that was full and not read for
/// `SSH_STDERR_WAIT_MS`. It is inside the `io::Error` of the stream: the
/// caller's own bound, so no `SshError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StderrOverflow {
  /// The bound, of `UnreadLimits`.
  pub max: usize,
}

impl std::fmt::Display for StderrOverflow {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "Over {} bytes of stderr (maxUnreadStderr) were not read: the rest is lost", self.max)
  }
}

impl std::error::Error for StderrOverflow {}

/// Why a stream of a channel ends.
#[derive(Clone, Debug, PartialEq, Eq)]
enum StreamEnd {
  Eof,
  Unread(StderrOverflow),
  Session(SshError),
  /// `ChannelStream::abort`, with its reason.
  Aborted(String),
}

/// Data between the pump and the host.
#[derive(Default)]
pub(crate) struct Buffer {
  whole: VecDeque<Bytes>,
  /// Small messages behind `whole`, joined.
  joined: BytesMut,
  held: usize,
  /// Nobody will: new data is dropped.
  discards: bool,
  end: Option<StreamEnd>,
  reader: Option<Waker>,
  /// The number of the view that may read. A later one ends those before.
  view: u64,
}

impl Buffer {
  pub(crate) fn push(&mut self, data: Bytes) {
    if self.discards || self.end.is_some() {
      return;
    }
    self.held += data.len();
    if data.len() < JOIN_BELOW_BYTES && self.joined.len() < JOINED_MAX_BYTES {
      self.joined.extend_from_slice(&data);
      return;
    }
    self.join();
    self.whole.push_back(data);
  }

  fn join(&mut self) {
    if !self.joined.is_empty() {
      self.whole.push_back(std::mem::take(&mut self.joined).freeze());
    }
  }

  pub(crate) fn pop(&mut self) -> Option<Bytes> {
    if self.whole.is_empty() {
      self.join();
    }
    let data = self.whole.pop_front()?;
    self.held -= data.len();
    Some(data)
  }
}

/// One output stream between the pump and the host.
struct Side {
  buffer: Mutex<Buffer>,
  max: usize,
  /// Tells the pump that the host took data or gave the stream up.
  moved: Notify,
}

impl Side {
  fn new(max: usize) -> Side {
    Side { buffer: Mutex::default(), max, moved: Notify::new() }
  }

  fn buffer(&self) -> MutexGuard<'_, Buffer> {
    self.buffer.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Whether new data has to wait. One that ended or is discarded drops it.
  fn is_full(&self) -> bool {
    let buffer = self.buffer();
    buffer.held >= self.max && !buffer.discards && buffer.end.is_none()
  }

  /// Whether a new view would get nothing.
  fn is_over(&self) -> bool {
    let buffer = self.buffer();
    buffer.discards || (buffer.end.is_some() && buffer.held == 0)
  }

  /// Resolves when there is room. One message may go past the bound.
  async fn has_room(&self) {
    while self.is_full() {
      self.moved.notified().await;
    }
  }

  fn push(&self, data: Bytes) {
    self.change(|buffer| buffer.push(data));
  }

  /// Ends the stream after what it holds. The first end wins.
  fn end(&self, end: StreamEnd) {
    self.change(|buffer| {
      buffer.end.get_or_insert(end);
    });
  }

  fn change(&self, change: impl FnOnce(&mut Buffer)) {
    let mut buffer = self.buffer();
    change(&mut buffer);
    let reader = buffer.reader.take();
    drop(buffer);
    if let Some(reader) = reader {
      reader.wake();
    }
  }
}

/// Which output stream of a channel.
#[derive(Clone, Copy)]
enum Output {
  Stdout,
  Stderr,
}

/// A stream as the host reads it. Its drop gives the stream up: what the
/// server still sends is dropped, and takes no window from the other one.
struct View {
  held: Arc<Held>,
  output: Output,
  number: u64,
}

impl View {
  fn new(held: &Arc<Held>, output: Output) -> View {
    let mut number = 0;
    held.state.side(output).change(|buffer| {
      buffer.view += 1;
      number = buffer.view;
    });
    View { held: held.clone(), output, number }
  }
}

impl Stream for View {
  type Item = io::Result<Bytes>;

  fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<io::Result<Bytes>>> {
    let side = self.held.state.side(self.output);
    let mut buffer = side.buffer();
    if buffer.view != self.number {
      return Poll::Ready(None);
    }
    if let Some(data) = buffer.pop() {
      drop(buffer);
      side.moved.notify_one();
      return Poll::Ready(Some(Ok(data)));
    }
    // The error once, the end of the stream from then on.
    let error = match buffer.end.replace(StreamEnd::Eof) {
      None => {
        buffer.end = None;
        buffer.reader = Some(cx.waker().clone());
        return Poll::Pending;
      }
      Some(StreamEnd::Eof) => return Poll::Ready(None),
      Some(StreamEnd::Unread(overflow)) => io::Error::other(overflow),
      Some(StreamEnd::Session(error)) => io::Error::other(error),
      Some(StreamEnd::Aborted(reason)) => io::Error::other(reason),
    };
    Poll::Ready(Some(Err(error)))
  }
}

impl Drop for View {
  fn drop(&mut self) {
    let side = self.held.state.side(self.output);
    let mut buffer = side.buffer();
    if buffer.view != self.number {
      return;
    }
    buffer.discards = true;
    let unread = (std::mem::take(&mut buffer.whole), std::mem::take(&mut buffer.joined));
    buffer.held = 0;
    drop(buffer);
    drop(unread);
    side.moved.notify_one();
  }
}

// ---- The state of a channel ----------------------------------------------------

/// Window adjusts in russh's queue that the pump did not take yet.
#[derive(Default)]
pub(crate) struct Backlog {
  count: AtomicUsize,
  moved: Notify,
}

impl Backlog {
  pub(crate) fn one_more(&self) {
    self.count.fetch_add(1, Ordering::Relaxed);
  }

  pub(crate) fn one_less(&self) {
    // Fails at 0: the server can adjust a channel before it is in `Channels`.
    let _ = self.count.try_update(Ordering::Relaxed, Ordering::Relaxed, |count| count.checked_sub(1));
    self.moved.notify_one();
  }

  /// The queue is empty. russh drops an adjust that finds no slot, so the
  /// count can be too high.
  pub(crate) fn none(&self) {
    if self.count.swap(0, Ordering::Relaxed) > 0 {
      self.moved.notify_one();
    }
  }

  /// Resolves when no more than `most` wait.
  pub(crate) async fn at_most(&self, most: usize) {
    while self.count.load(Ordering::Relaxed) > most {
      self.moved.notified().await;
    }
  }
}

/// Signals that were not sent yet, in order, and each one once: a process
/// cannot have the same one pending twice either.
#[derive(Default)]
struct Signals {
  names: Mutex<Vec<&'static str>>,
  more: Notify,
  /// Held by the one that sends, so nothing goes out twice.
  sending: tokio::sync::Mutex<()>,
}

impl Signals {
  fn names(&self) -> MutexGuard<'_, Vec<&'static str>> {
    self.names.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn add(&self, name: &'static str) {
    let mut names = self.names();
    if !names.contains(&name) {
      names.push(name);
    }
    drop(names);
    self.more.notify_one();
  }

  /// Sends what waits. A name leaves the queue once it is sent, so dropped
  /// midway this leaves the rest to the next one that sends.
  async fn send(&self, write: &ChannelWriteHalf<Msg>) {
    let _sending = self.sending.lock().await;
    loop {
      let Some(name) = self.names().first().copied() else { return };
      if write.signal(to_russh(name)).await.is_err() {
        // The end of the session, which the pump sees.
        return;
      }
      self.names().retain(|other| *other != name);
    }
  }
}

/// One channel, shared by its task, russh's callbacks and the host's handles.
pub(crate) struct ChannelState {
  stdout: Side,
  stderr: Side,
  exit: watch::Sender<Option<Exit>>,
  adjusts: Backlog,
  signals: Signals,
  /// Whether the server was asked to run the program. Before that a signal
  /// has nobody to go to.
  asked: AtomicBool,
  /// When this side killed the program.
  killed: OnceLock<Instant>,
  /// The server reported the end of the program, or closed the channel.
  /// `exit` can also say that this side let go of it.
  ended: CancellationToken,
  /// It opens no channel yet: programs that were killed before it are not
  /// gone.
  waits: AtomicBool,
  /// The channel has no task any more.
  gone: CancellationToken,
  /// The size of the terminal, `None` without one.
  size: Option<watch::Sender<(u32, u32)>>,
  /// Whether it is a connection, and no program with an stdin.
  connects: bool,
  /// Whether stdin takes writes. The lock keeps them in order.
  stdin: Arc<tokio::sync::Mutex<bool>>,
  /// There once the server confirmed the channel.
  write: OnceLock<ChannelWriteHalf<Msg>>,
  /// This side wants the channel closed.
  closing: CancellationToken,
  /// The channel takes no more data, whichever side closed it. `closing`
  /// implies it.
  over: CancellationToken,
}

impl ChannelState {
  pub(crate) fn new(plan: &Plan) -> ChannelState {
    let connects = matches!(plan.start, Start::Connect { .. });
    let stderr = Side::new(plan.shell.limits.stderr);
    // A connection has no stderr, and nobody could read what a server sends
    // as one.
    stderr.buffer().discards = connects;
    ChannelState {
      stdout: Side::new(plan.shell.limits.stdout),
      stderr,
      exit: watch::Sender::new(None),
      adjusts: Backlog::default(),
      signals: Signals::default(),
      asked: AtomicBool::new(false),
      killed: OnceLock::new(),
      ended: CancellationToken::new(),
      waits: AtomicBool::new(false),
      gone: CancellationToken::new(),
      size: plan.shell.pty.as_ref().map(|pty| watch::Sender::new((pty.cols, pty.rows))),
      connects,
      stdin: Arc::new(tokio::sync::Mutex::new(true)),
      write: OnceLock::new(),
      closing: CancellationToken::new(),
      over: CancellationToken::new(),
    }
  }

  fn side(&self, output: Output) -> &Side {
    match output {
      Output::Stdout => &self.stdout,
      Output::Stderr => &self.stderr,
    }
  }

  /// The first report wins.
  fn exited(&self, exit: Exit) {
    self.exit.send_if_modified(|known| {
      let first = known.is_none();
      if first {
        *known = Some(exit);
      }
      first
    });
  }

  /// The server reported the end of the program.
  pub(crate) fn exit_reported(&self, exit: Exit) {
    // First: whoever sees the exit can kill, and that asks for no signal.
    self.ended.cancel();
    self.exited(exit);
  }

  /// The server closed the channel. Its data can still be in the queue.
  fn closed_by_server(&self) {
    self.exit_reported(Exit::default());
    self.over.cancel();
  }

  /// A write that waits or comes later fails from here on: its bytes would
  /// not arrive.
  pub(crate) fn close(&self) {
    self.exited(Exit::default());
    self.over.cancel();
    self.closing.cancel();
  }

  /// `close`, after the server is asked to end the program. A program that
  /// ended gets no signal: its process number can be another's by now.
  pub(crate) fn kill(&self) {
    if !self.ended.is_cancelled() && self.killed.set(Instant::now()).is_ok() {
      // In this order: what starts when it sees the exit waits for this
      // program, and the answer to the signal comes too late to be the exit.
      self.exited(Exit::default());
      self.signals.add(KILL);
    }
    self.close();
  }

  /// When this side killed a program that the server was asked to run.
  fn killed_at(&self) -> Option<Instant> {
    self.killed.get().copied().filter(|_| self.asked.load(Ordering::Relaxed))
  }

  /// The signals that wait.
  #[cfg(test)]
  pub(crate) fn signals(&self) -> Vec<&'static str> {
    self.signals.names().clone()
  }

  /// Sends the signals that wait, if there is a program that can get them.
  pub(crate) async fn send_signals(&self) {
    if let (Some(write), true) = (self.write.get(), self.asked.load(Ordering::Relaxed)) {
      self.signals.send(write).await;
    }
  }

  /// Sends `data`, in parts so stdin can wait between them.
  async fn send(&self, link: &Link, mut data: Bytes) -> Result<(), SshError> {
    let mut ended = pin!(link.switch.ended());
    while !data.is_empty() {
      let part = data.split_to(data.len().min(SSH_STDIN_CHUNK_BYTES));
      let sending = async {
        // Each adjust that the server answers a write with takes a slot of
        // a queue that a held stdout does not empty. A full queue stops
        // russh's loop, and every channel with it.
        self.adjusts.at_most(SSH_ADJUST_BACKLOG).await;
        match self.write.get() {
          Some(write) => write.data_bytes(part).await,
          None => Err(russh::Error::Inconsistent),
        }
      };
      // russh wakes a write that waits for window neither when the channel
      // closes nor when the session ends.
      tokio::select! {
        biased;
        end = &mut ended => return Err(link.error(end)),
        () = self.over.cancelled() => {
          let what = if self.connects { "connection" } else { "channel" };
          return Err(link.refused(&format!("the {what} is closed")));
        }
        sent = sending => link.sent(sent).await?,
      }
    }
    Ok(())
  }

  async fn write(&self, link: &Link, data: Bytes) -> Result<(), SshError> {
    let open = self.stdin.lock().await;
    if !*open {
      let what = if self.connects { "the write side of the connection" } else { "stdin" };
      return Err(link.refused(&format!("{what} is closed")));
    }
    self.send(link, data).await
  }

  /// Ends stdin after the writes before it. Nothing to do on a channel that
  /// is closed.
  async fn close_stdin(&self, link: &Link) -> Result<(), SshError> {
    let mut open = self.stdin.lock().await;
    if !std::mem::replace(&mut *open, false) {
      return Ok(());
    }
    self.send_eof(link).await
  }

  async fn send_eof(&self, link: &Link) -> Result<(), SshError> {
    match self.write.get() {
      Some(write) if !self.over.is_cancelled() => link.sent(write.eof().await).await,
      _ => Ok(()),
    }
  }
}

/// The channels of a session, for russh's callbacks. They run in russh's
/// loop, so nothing in them waits.
#[derive(Default)]
pub(crate) struct Channels {
  open: Mutex<HashMap<ChannelId, Arc<ChannelState>>>,
  /// The channels whose program ended, as the server reported it. A channel
  /// can be here before it is in `open`, and after it.
  reported: Mutex<HashSet<ChannelId>>,
  /// The server's text for each refusal that its opener did not take yet.
  /// russh gives the text with an id that it never tells the opener, and
  /// the refusals in the order that the openers get them.
  refusals: Mutex<VecDeque<(ChannelOpenFailure, String)>>,
}

impl Channels {
  fn open(&self) -> MutexGuard<'_, HashMap<ChannelId, Arc<ChannelState>>> {
    self.open.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn get(&self, id: ChannelId) -> Option<Arc<ChannelState>> {
    self.open().get(&id).cloned()
  }

  /// The channels that have a task now.
  pub(crate) fn states(&self) -> Vec<Arc<ChannelState>> {
    self.open().values().cloned().collect()
  }

  /// Resolves when the programs that were killed until now are gone, and at
  /// the latest `wait` after the last kill. A program that starts sooner can
  /// be refused: the others still have their places (`MaxSessions` of
  /// OpenSSH), and Dropbear 2022.83 closes a channel whose program it did not
  /// start yet when another program ends.
  ///
  /// Gone is more than ended. OpenSSH frees the place after this side closed
  /// the channel too, once it handled all that came with the close. The
  /// answer to the ping behind the close shows that.
  async fn killed_are_gone(&self, wait: Duration) {
    for state in self.states() {
      if let Some(killed) = state.killed_at() {
        // The end of the time is an end of the wait too.
        let _ = timeout_at(killed + wait, state.gone.cancelled()).await;
      }
    }
  }

  /// What is kept of channels: their tasks, and the reports of their end.
  #[cfg(test)]
  pub(crate) fn count(&self) -> usize {
    self.open().len() + self.reported().len()
  }

  fn reported(&self) -> MutexGuard<'_, HashSet<ChannelId>> {
    self.reported.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub(crate) fn exit_status(&self, id: ChannelId, code: u32) -> Result<(), &'static str> {
    self.exited(id, Exit { code: Some(code), signal: None })
  }

  pub(crate) fn exit_signal(&self, id: ChannelId, signal: &Sig) -> Result<(), &'static str> {
    self.exited(id, Exit { code: None, signal: Some(signal_name(signal)) })
  }

  /// Fails on a second report for a channel, which has to end the session.
  /// russh puts each report into the queue of the channel before it calls
  /// this, with texts of the server that no window counts and that can fill
  /// a packet. In every slot of a queue that nobody empties they are
  /// gigabytes. Every other message there is small, or counts for the window.
  fn exited(&self, id: ChannelId, exit: Exit) -> Result<(), &'static str> {
    if !self.reported().insert(id) {
      return Err("the server reported the end of a program twice");
    }
    if let Some(state) = self.get(id) {
      state.exit_reported(exit);
    }
    Ok(())
  }

  pub(crate) fn window_adjusted(&self, id: ChannelId) {
    if let Some(state) = self.get(id) {
      state.adjusts.one_more();
    }
  }

  pub(crate) fn closed(&self, id: ChannelId) {
    // russh passes on nothing more for it.
    self.reported().remove(&id);
    if let Some(state) = self.get(id) {
      state.closed_by_server();
    }
  }

  fn refusals(&self) -> MutexGuard<'_, VecDeque<(ChannelOpenFailure, String)>> {
    self.refusals.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub(crate) fn refused(&self, reason: ChannelOpenFailure, text: &str) {
    self.refusals().push_back((reason, clip(text)));
  }

  /// The server's words for a refusal with `reason`.
  fn refusal(&self, reason: &ChannelOpenFailure) -> String {
    let mut refusals = self.refusals();
    let first = refusals.iter().position(|(other, _)| other == reason);
    let text = first.and_then(|first| refusals.remove(first)).map(|(_, text)| text).unwrap_or_default();
    if !text.trim().is_empty() {
      return text;
    }
    match reason {
      ChannelOpenFailure::AdministrativelyProhibited => "not allowed".into(),
      ChannelOpenFailure::ConnectFailed => "the connection failed".into(),
      ChannelOpenFailure::UnknownChannelType => "the server does not know this kind of channel".into(),
      ChannelOpenFailure::ResourceShortage => "the server has no room for it".into(),
      ChannelOpenFailure::Other { code, .. } => format!("reason {code}"),
    }
  }
}

// ---- Opening -------------------------------------------------------------------

/// What runs in a channel.
#[derive(Clone)]
pub(crate) enum Start {
  Command(String),
  Shell,
  Subsystem(String),
  /// Nothing: the server connects the channel.
  Connect {
    host: String,
    port: u16,
  },
}

impl Start {
  /// Its name in a message. The line of a command can hold a secret.
  fn name(&self) -> String {
    match self {
      Start::Command(_) => "the command".into(),
      Start::Shell => "the shell".into(),
      Start::Subsystem(name) => format!("the subsystem {}", clip(name)),
      Start::Connect { host, port } => format!("the connection to {}", peer_name(&clip(host), *port)),
    }
  }
}

/// A channel to open.
#[derive(Clone)]
pub(crate) struct Plan {
  pub(crate) start: Start,
  pub(crate) shell: ShellOptions,
  stdin: Option<Bytes>,
  /// Whether stdin ends after `stdin`.
  closes_stdin: bool,
  /// `kill` after this time.
  timeout: Option<Duration>,
}

impl Plan {
  pub(crate) fn new(start: Start, shell: ShellOptions) -> Plan {
    Plan { start, shell, stdin: None, closes_stdin: false, timeout: None }
  }
}

/// Keeps a channel open, and its session. The host's handles share it.
struct Held {
  state: Arc<ChannelState>,
  session: Arc<SessionGuard>,
}

impl Drop for Held {
  fn drop(&mut self) {
    self.state.close();
  }
}

impl Held {
  #[cfg(test)]
  fn unread(&self) -> (usize, usize) {
    (self.state.stdout.buffer().held, self.state.stderr.buffer().held)
  }

  fn write(self: &Arc<Held>, data: Vec<u8>) -> impl Future<Output = Result<(), SshError>> + Send + 'static {
    let (held, link) = (self.clone(), self.session.link().clone());
    async move {
      // The task holds no `Held`: a write that waits for ever does not keep
      // the channel open.
      let (state, over) = (held.state.clone(), link.clone());
      complete(link, async move { state.write(&over, data.into()).await }).await
    }
  }

  fn close_stdin(self: &Arc<Held>) -> impl Future<Output = Result<(), SshError>> + Send + 'static {
    let (held, link) = (self.clone(), self.session.link().clone());
    async move {
      let (state, over) = (held.state.clone(), link.clone());
      complete(link, async move { state.close_stdin(&over).await }).await
    }
  }
}

/// Opens a channel as `plan` says. The future resolves when the program runs.
fn launch(session: Arc<SessionGuard>, plan: Plan) -> (Arc<Held>, impl Future<Output = Result<(), SshError>>) {
  let state = Arc::new(ChannelState::new(&plan));
  let link = session.link().clone();
  let held = Arc::new(Held { state: state.clone(), session });
  let (ready, opened) = oneshot::channel();
  io_runtime::handle().spawn(serve(link.clone(), state, plan, ready));
  // The task answers before it ends.
  let runs = async move { opened.await.unwrap_or_else(|_| Err(link.refused("the channel ended"))) };
  (held, runs)
}

/// Opens a channel as `plan` says, and resolves when the program runs.
/// Dropped before that, it closes the channel.
async fn open(session: Arc<SessionGuard>, plan: Plan) -> Result<Arc<Held>, SshError> {
  let (held, runs) = launch(session, plan);
  runs.await.map(|()| held)
}

/// The channel's part of the read-ahead, for as long as the server can send.
struct Credit(Switch);

impl Credit {
  fn new(switch: &Switch) -> Credit {
    switch.credit().fetch_add(SSH_WINDOW_BYTES as usize, Ordering::Relaxed);
    Credit(switch.clone())
  }
}

impl Drop for Credit {
  fn drop(&mut self) {
    self.0.credit().fetch_sub(SSH_WINDOW_BYTES as usize, Ordering::Relaxed);
  }
}

type Ready = oneshot::Sender<Result<(), SshError>>;

/// The task of a channel: opens it, runs its pump, and closes it.
async fn serve(link: Link, state: Arc<ChannelState>, plan: Plan, ready: Ready) {
  let mut ready = Some(ready);
  let mut answer = |result| {
    if let Some(ready) = ready.take() {
      // The caller is gone, and its `Held` closed the channel.
      let _ = ready.send(result);
    }
  };
  let timeout = |what: &str| {
    let text = format!("{}: no answer to {what} in {} ms", link.phase(), link.open_timeout.as_millis());
    SshError::new(SshErrorCode::Timeout, text)
  };

  if !matches!(plan.start, Start::Connect { .. }) {
    state.waits.store(true, Ordering::Relaxed);
    tokio::select! {
      biased;
      end = link.switch.ended() => return answer(Err(link.error(end))),
      // Nobody wants the program any more, so no channel opens for it.
      () = state.closing.cancelled() => return,
      () = link.channels().killed_are_gone(link.kill_wait) => {}
    }
    state.waits.store(false, Ordering::Relaxed);
  }

  // The time of the server starts here: the wait above is not its own.
  let mut late = pin!(tokio::time::sleep(link.open_timeout));
  let mut credit = Some(Credit::new(&link.switch));
  // After the timeout it still waits: a channel that is confirmed late has
  // to be closed.
  let mut waits = true;
  let channel = {
    let mut opening = pin!(async {
      match &plan.start {
        Start::Connect { host, port } => {
          let (from, from_port) = SSH_ORIGIN;
          link.handle.channel_open_direct_tcpip(host, (*port).into(), from, from_port.into()).await
        }
        Start::Command(_) | Start::Shell | Start::Subsystem(_) => link.handle.channel_open_session().await,
      }
    });
    let mut ended = pin!(link.switch.ended());
    loop {
      tokio::select! {
        biased;
        end = &mut ended => return answer(Err(link.error(end))),
        opened = &mut opening => break opened,
        () = &mut late, if waits => {
          waits = false;
          // A server can keep it waiting for as long as the session lives.
          credit = None;
          answer(Err(timeout(&plan.start.name())));
          state.close();
        }
      }
    }
  };
  let channel = match channel {
    Ok(channel) => channel,
    Err(russh::Error::ChannelOpenFailure(reason)) => {
      let text = link.channels().refusal(&reason);
      return answer(Err(link.refused(&format!("the server refused {}: {text}", plan.start.name()))));
    }
    Err(error) => return answer(Err(link.explain(error).await)),
  };

  // The server can send now, also when it confirmed late.
  let _credit = credit.unwrap_or_else(|| Credit::new(&link.switch));
  let mut pump = Pump::new(link.clone(), state.clone(), channel);
  let started = tokio::select! {
    biased;
    started = pump.start(&plan) => started,
    () = &mut late, if waits => Err(NotStarted::Late),
  };
  let stop = match started {
    Ok(()) => {
      if plan.stdin.is_some() || plan.closes_stdin {
        // Locked before the host gets its handle, so these bytes are first.
        let stdin = state.stdin.clone().lock_owned().await;
        tokio::spawn(first_stdin(link.clone(), state.clone(), stdin, plan.stdin.clone(), plan.closes_stdin));
      }
      answer(Ok(()));
      let controls = pin!(controls(&state, plan.shell.pty.as_ref(), plan.timeout));
      tokio::select! {
        biased;
        stop = pump.run() => stop,
        () = controls => Stop::Closing,
      }
    }
    Err(NotStarted::Stop(stop)) => {
      answer(Err(match &stop {
        Stop::Ended(end) => link.error(end.clone()),
        _ => link.refused(&format!("the server closed the channel at {}", pump.asked)),
      }));
      stop
    }
    Err(NotStarted::Late) => {
      answer(Err(timeout(&pump.asked)));
      // It can run all the same, and nobody has a handle on it.
      state.kill();
      Stop::Closing
    }
    Err(NotStarted::Failed(error)) => {
      answer(Err(error));
      Stop::Closing
    }
  };
  pump.finish(stop).await;
}

/// The `stdin` of the options, and its end.
async fn first_stdin(
  link: Link,
  state: Arc<ChannelState>,
  open: OwnedMutexGuard<bool>,
  data: Option<Bytes>,
  closes: bool,
) {
  // A program can end before it read all of it, which is its own business.
  // An end of the session shows in the streams and the status.
  let sent = state.send(&link, data.unwrap_or_default()).await;
  drop(open);
  if closes && sent.is_ok() {
    let _ = state.close_stdin(&link).await;
  }
}

/// Sends what the host asks for beside stdin. It runs beside the pump: russh's
/// loop can wait for the pump while this waits for russh's loop.
async fn controls(state: &ChannelState, pty: Option<&Pty>, timeout: Option<Duration>) {
  let Some(write) = state.write.get() else { return };
  let sizes = async {
    if let (Some(size), Some(pty)) = (&state.size, pty) {
      let mut size = size.subscribe();
      let mut sent = (pty.cols, pty.rows);
      loop {
        // The latest one only. It fails only without a sender, which
        // `state` holds.
        let Ok(new) = size.wait_for(|size| *size != sent).await.map(|size| *size) else { break };
        sent = new;
        // An error is the end of the session, which the pump sees.
        let _ = write.window_change(new.0, new.1, 0, 0).await;
      }
    }
  };
  let signals = async {
    loop {
      state.signals.send(write).await;
      state.signals.more.notified().await;
    }
  };
  let deadline = async {
    match timeout {
      Some(timeout) => tokio::time::sleep(timeout).await,
      None => std::future::pending().await,
    }
  };
  tokio::select! {
    () = deadline => state.kill(),
    // Neither has an end of its own.
    ((), ()) = async { tokio::join!(sizes, signals) } => {}
  }
}

// ---- The pump ------------------------------------------------------------------

/// Why a pump stops.
#[derive(Clone, Debug)]
enum Stop {
  /// This side closes the channel.
  Closing,
  /// The server closed it.
  Closed,
  /// The session ended.
  Ended(End),
}

/// Why a program does not run.
enum NotStarted {
  Stop(Stop),
  Failed(SshError),
  /// The server did not answer in time.
  Late,
}

impl From<Stop> for NotStarted {
  fn from(stop: Stop) -> NotStarted {
    NotStarted::Stop(stop)
  }
}

/// Takes the messages of one channel out of russh's queue.
struct Pump {
  link: Link,
  state: Arc<ChannelState>,
  id: ChannelId,
  read: ChannelReadHalf,
  /// Resolves once, with `Closing` or `Ended`.
  stop: Pin<Box<dyn Future<Output = Stop> + Send>>,
  /// The last request, for a message.
  asked: String,
}

impl Drop for Pump {
  fn drop(&mut self) {
    // The queue goes with `read`, and takes nothing more.
    self.link.channels().open().remove(&self.id);
    self.link.channels().reported().remove(&self.id);
    self.state.gone.cancel();
  }
}

impl Pump {
  fn new(link: Link, state: Arc<ChannelState>, channel: Channel<Msg>) -> Pump {
    let id = channel.id();
    let (read, write) = channel.split();
    // The first and only one.
    let _ = state.write.set(write);
    link.channels().open().insert(id, state.clone());
    let ended = link.switch.ended();
    let closing = state.closing.clone().cancelled_owned();
    let stop = Box::pin(async move {
      tokio::select! {
        biased;
        end = ended => Stop::Ended(end),
        () = closing => Stop::Closing,
      }
    });
    Pump { link, state, id, read, stop, asked: String::new() }
  }

  /// Asks for what comes before the program, waits for each answer, and
  /// starts it: a variable that is refused starts nothing.
  async fn start(&mut self, plan: &Plan) -> Result<(), NotStarted> {
    let state = self.state.clone();
    let Some(write) = state.write.get() else { return Err(NotStarted::Late) };
    for (name, value) in &plan.shell.env {
      self.send(format!("the variable {name}"), write.set_env(true, name, value)).await?;
      self.answer().await?;
    }
    if let Some(pty) = &plan.shell.pty {
      let asks = write.request_pty(true, &pty.term, pty.cols, pty.rows, 0, 0, &[]);
      self.send("the terminal".into(), asks).await?;
      self.answer().await?;
    }
    let name = plan.start.name();
    match &plan.start {
      Start::Command(line) => self.send(name, write.exec(true, line.as_str())).await?,
      Start::Shell => self.send(name, write.request_shell(true)).await?,
      Start::Subsystem(subsystem) => self.send(name, write.request_subsystem(true, subsystem)).await?,
      Start::Connect { .. } => return Ok(()),
    }
    state.asked.store(true, Ordering::Relaxed);
    self.answer().await
  }

  /// Sends one request. `what` names it.
  async fn send(
    &mut self,
    what: String,
    request: impl Future<Output = Result<(), russh::Error>>,
  ) -> Result<(), NotStarted> {
    self.asked = what;
    let sent = tokio::select! {
      biased;
      stop = &mut self.stop => return Err(stop.into()),
      sent = request => sent,
    };
    self.link.sent(sent).await.map_err(NotStarted::Failed)
  }

  /// Waits for the answer to the last request.
  async fn answer(&mut self) -> Result<(), NotStarted> {
    loop {
      match self.next().await? {
        ChannelMsg::Success => return Ok(()),
        ChannelMsg::Failure => {
          let error = self.link.refused(&format!("the server refused {}", self.asked));
          return Err(NotStarted::Failed(error));
        }
        message => self.take_in(message).await?,
      }
    }
  }

  async fn run(&mut self) -> Stop {
    loop {
      let taken = match self.next().await {
        Ok(message) => self.take_in(message).await,
        Err(stop) => Err(stop),
      };
      if let Err(stop) = taken {
        return stop;
      }
    }
  }

  /// The next message, once stdout has room. Taking it gives the server its
  /// window back.
  async fn next(&mut self) -> Result<ChannelMsg, Stop> {
    let next = async {
      self.state.stdout.has_room().await;
      let mut wait = pin!(self.read.wait());
      std::future::poll_fn(|cx| {
        let next = wait.as_mut().poll(cx);
        if next.is_pending() {
          self.state.adjusts.none();
        }
        next
      })
      .await
    };
    let message = tokio::select! {
      biased;
      stop = &mut self.stop => return Err(stop),
      message = next => message,
    };
    match message {
      Some(message) => Ok(message),
      // russh's loop is gone, and its end records why.
      None => Err(Stop::Ended(self.link.switch.ended().await)),
    }
  }

  async fn take_in(&mut self, message: ChannelMsg) -> Result<(), Stop> {
    match message {
      ChannelMsg::Data { data } => self.state.stdout.push(data),
      ChannelMsg::ExtendedData { data, ext: STDERR } => return self.take_in_stderr(data).await,
      ChannelMsg::WindowAdjusted { .. } => self.state.adjusts.one_less(),
      ChannelMsg::Eof => self.end_streams(StreamEnd::Eof),
      ChannelMsg::Close => return Err(Stop::Closed),
      // The exit comes through russh's callbacks.
      _ => {}
    }
    Ok(())
  }

  /// A full stderr holds stdout back for as long as it is read. One message
  /// of russh's can hold a whole window, so without the wait a reader that is
  /// slower than the network, or starts late, would lose data. A wait without
  /// a read is the last one: it ends the stream, which then takes no room.
  async fn take_in_stderr(&mut self, data: Bytes) -> Result<(), Stop> {
    let stderr = &self.state.stderr;
    while stderr.is_full() {
      tokio::select! {
        biased;
        stop = &mut self.stop => {
          stderr.push(data);
          return Err(stop);
        }
        () = stderr.moved.notified() => {}
        () = tokio::time::sleep(self.link.stderr_wait) => {
          stderr.end(StreamEnd::Unread(StderrOverflow { max: stderr.max }));
        }
      }
    }
    // Dropped when the stream has ended.
    stderr.push(data);
    Ok(())
  }

  fn end_streams(&self, end: StreamEnd) {
    self.state.stdout.end(end.clone());
    self.state.stderr.end(end);
  }

  async fn finish(mut self, stop: Stop) {
    match stop {
      Stop::Closed => {
        self.state.closed_by_server();
        self.end_streams(StreamEnd::Eof);
      }
      Stop::Ended(end) => {
        let end = if self.take_rest() { StreamEnd::Eof } else { StreamEnd::Session(self.link.error(end)) };
        self.end_streams(end);
      }
      Stop::Closing => {
        self.state.close();
        self.end_streams(StreamEnd::Eof);
        self.say_goodbye().await;
      }
    }
    self.state.over.cancel();
  }

  /// Takes what is in the queue of a session that ended: at most a window of
  /// data, since the server gets no more. It also frees russh's loop, which
  /// can wait for a slot. Returns whether the server had closed the channel.
  fn take_rest(&mut self) -> bool {
    while let Some(message) = self.poll_next() {
      match message {
        ChannelMsg::Data { data } => self.state.stdout.push(data),
        ChannelMsg::ExtendedData { data, ext: STDERR } => self.state.stderr.push(data),
        ChannelMsg::Eof => self.end_streams(StreamEnd::Eof),
        ChannelMsg::Close => {
          self.state.closed_by_server();
          return true;
        }
        _ => {}
      }
    }
    false
  }

  /// The next message, if there is one now.
  fn poll_next(&mut self) -> Option<ChannelMsg> {
    let mut wait = pin!(self.read.wait());
    match wait.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
      Poll::Ready(message) => message,
      Poll::Pending => None,
    }
  }

  /// Sends the signals that wait, closes the channel at the server, and
  /// drops what still comes. A program that is killed gets the end of its
  /// stdin too, which ends many that get no signal, and some time to end.
  /// Halfway it gets a second SIGKILL: OpenSSH loses one that comes before
  /// the program has a process group of its own.
  ///
  /// russh keeps the queue of a channel that this side closed for as long as
  /// the session lives, so it has to be empty in the end: the answer to a
  /// ping comes after everything that the server sent before the close. It
  /// also shows that the server is done with the channel.
  async fn say_goodbye(&mut self) {
    let state = self.state.clone();
    let link = self.link.clone();
    let goodbye = async {
      state.send_signals().await;
      if let Some(write) = state.write.get() {
        if let Some(killed) = state.killed_at() {
          if *state.stdin.lock().await {
            // An error is the end of the session, here and below.
            let _ = write.eof().await;
          }
          if timeout_at(killed + link.kill_wait / 2, state.ended.cancelled()).await.is_err() {
            let _ = write.signal(to_russh(KILL)).await;
            // It gets no more time than this.
            let _ = timeout_at(killed + link.kill_wait, state.ended.cancelled()).await;
          }
        }
        if write.close().await.is_ok() {
          let _ = link.handle.send_ping().await;
        }
      }
    };
    let wait = if self.state.killed_at().is_some() { self.link.kill_wait } else { Duration::ZERO };
    let mut goodbye = pin!(tokio::time::timeout(self.link.open_timeout.saturating_add(wait), goodbye));
    let mut ended = pin!(self.link.switch.ended());
    let mut open = true;
    loop {
      tokio::select! {
        biased;
        _ = &mut ended => break,
        _ = &mut goodbye => break,
        message = self.read.wait(), if open => {
          // A close shows in russh's callbacks too.
          open = !matches!(message, Some(ChannelMsg::Close) | None);
        }
      }
    }
    while self.poll_next().is_some() {}
  }
}

// ---- What the host holds ----------------------------------------------------------

/// Runs on the I/O runtime, and to its end also when the caller goes: a
/// write that stops midway would take window that never comes back.
async fn complete(
  link: Link,
  task: impl Future<Output = Result<(), SshError>> + Send + 'static,
) -> Result<(), SshError> {
  let done = io_runtime::handle().spawn(task).await;
  done.unwrap_or_else(|_| Err(link.refused("the write ended")))
}

/// A remote program. The channel closes when the last of the child, its
/// streams and its futures is dropped; until then they keep the session
/// open.
pub struct Child {
  held: Arc<Held>,
}

impl Child {
  /// What the program writes to stdout. A stream that is not read holds the
  /// program back, once `UnreadLimits` and the channel's window are full. Its
  /// drop drops the rest of stdout. A second call ends the stream of the
  /// first one, and goes on where that one was.
  pub fn stdout(&self) -> ByteStream {
    Box::pin(View::new(&self.held, Output::Stdout))
  }

  /// As `stdout`, but one that is not read holds stdout back only once, for
  /// `SSH_STDERR_WAIT_MS`: then it gives what it holds, and fails with a
  /// `StderrOverflow`. Dropped at the start it holds nothing back. With a
  /// terminal it is empty.
  pub fn stderr(&self) -> ByteStream {
    Box::pin(View::new(&self.held, Output::Stderr))
  }

  /// Writes to stdin, after the writes before it. It waits while the
  /// server's window is full.
  pub fn write(&self, data: Vec<u8>) -> impl Future<Output = Result<(), SshError>> + Send + 'static {
    self.held.write(data)
  }

  /// Ends stdin after the writes before it. The streams stay readable.
  pub fn close_stdin(&self) -> impl Future<Output = Result<(), SshError>> + Send + 'static {
    self.held.close_stdin()
  }

  /// Asks the server to kill the program (SIGKILL, after the signals before
  /// it, and once more when it does not end) and closes the channel, at the
  /// latest after `SSH_KILL_WAIT_MS`. Here it takes effect at once: the
  /// streams end after what they hold, a write fails, and `status` resolves
  /// with an empty `Exit`. The next program of the session starts when this
  /// one is gone, or after that time.
  ///
  /// SSH gives no promise that the program ends. One that lives on keeps its
  /// place among the programs of a session (`MaxSessions` of OpenSSH). A drop
  /// of the last handle closes the channel and sends no SIGKILL.
  pub fn kill(&self) {
    self.held.state.kill();
  }

  /// Sends a signal, which a server may ignore. Dropbear loses one that
  /// comes before the program runs, which its first output shows. Fails on a
  /// name that is not in RFC 4254, 6.10.
  pub fn signal(&self, name: &str) -> Result<(), String> {
    let known = SIGNALS.iter().find(|known| **known == name);
    let known = known.ok_or_else(|| format!("SSH has no signal {}, only {}", clip(name), SIGNALS.join(", ")))?;
    self.held.state.signals.add(known);
    Ok(())
  }

  /// Tells the program the new size of its terminal. Of several sizes in a
  /// row the last one goes out. Fails without a terminal.
  pub fn resize(&self, cols: u32, rows: u32) -> Result<(), String> {
    check_size(cols, rows)?;
    let size = self.held.state.size.as_ref().ok_or("resize needs a terminal: the program was started without pty")?;
    size.send_replace((cols, rows));
    Ok(())
  }

  /// The bytes of stdout and of stderr that wait for the host.
  #[cfg(test)]
  pub(crate) fn unread(&self) -> (usize, usize) {
    self.held.unread()
  }

  /// Resolves when the server says how the program ended, or closed the
  /// channel without saying it. Fails when the session ends before that.
  pub fn status(&self) -> impl Future<Output = Result<Exit, SshError>> + Send + 'static {
    let held = self.held.clone();
    async move {
      let mut exit = held.state.exit.subscribe();
      let link = held.session.link();
      tokio::select! {
        biased;
        exit = exit.wait_for(Option::is_some) => match exit {
          Ok(exit) => Ok(exit.clone().unwrap_or_default()),
          // Not while `held` has the sender.
          Err(_) => Ok(Exit::default()),
        },
        end = link.switch.ended() => Err(link.error(end)),
      }
    }
  }
}

/// Everything a program wrote, and how it ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutput {
  pub exit: Exit,
  pub stdout: Vec<u8>,
  pub stderr: Vec<u8>,
}

impl CommandOutput {
  /// The fields of `Exit`, and `stdout` and `stderr`: as bytes, or as text
  /// with U+FFFD for what is no UTF-8.
  pub fn into_value(self, as_bytes: bool) -> Value {
    let output = |data: Vec<u8>| match as_bytes {
      true => Value::bytes(data),
      false => Value::from(String::from_utf8_lossy(&data).into_owned()),
    };
    let mut fields = self.exit.fields();
    fields.push(("stdout", output(self.stdout)));
    fields.push(("stderr", output(self.stderr)));
    Value::map(fields)
  }
}

/// Why `Command::output` failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputError {
  Ssh(SshError),
  /// One of the streams went over `CommandOptions::max_output`: the
  /// caller's own bound, so no error of the session.
  TooLarge {
    stream: &'static str,
    max: u64,
  },
}

impl std::fmt::Display for OutputError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      OutputError::Ssh(error) => error.fmt(f),
      OutputError::TooLarge { stream, max } => write!(f, "{stream} is over {max} bytes (maxOutputBytes)"),
    }
  }
}

impl std::error::Error for OutputError {}

impl From<SshError> for OutputError {
  fn from(error: SshError) -> OutputError {
    OutputError::Ssh(error)
  }
}

/// A command line for the remote shell. It can run more than once, and keeps
/// the session open.
pub struct Command {
  session: Arc<SessionGuard>,
  line: String,
  options: CommandOptions,
}

/// Ends its task with itself.
struct Attached<T>(JoinHandle<T>);

impl<T> Drop for Attached<T> {
  fn drop(&mut self) {
    self.0.abort();
  }
}

impl Command {
  /// Fails on a NUL in `line`.
  pub(crate) fn new(session: Arc<SessionGuard>, line: &str, options: CommandOptions) -> Result<Command, String> {
    check_text("The command line", line)?;
    Ok(Command { session, line: line.to_string(), options })
  }

  pub fn line(&self) -> &str {
    &self.line
  }

  fn plan(&self) -> Plan {
    let plan = Plan::new(Start::Command(self.line.clone()), self.options.shell.clone());
    Plan { stdin: self.options.stdin.clone().map(Bytes::from), ..plan }
  }

  /// Starts it, and resolves when it runs. After `CommandOptions::timeout`
  /// from then on it is killed.
  pub fn spawn(&self) -> impl Future<Output = Result<Child, SshError>> + Send + 'static {
    child(self.session.clone(), Plan { timeout: self.options.timeout, ..self.plan() })
  }

  /// Runs it to its end. stdin ends after `CommandOptions::stdin`. After a
  /// timeout and an output that is too large it is killed, as with
  /// `Child::kill`. A drop of the future closes the channel only.
  pub fn output(&self) -> impl Future<Output = Result<CommandOutput, OutputError>> + Send + 'static {
    let mut plan = Plan { closes_stdin: true, ..self.plan() };
    // Both streams are read here, at the same time and into bounds of their
    // own. Neither may fail or wait for the other.
    plan.shell.limits.stderr = usize::MAX;
    let (max, timeout) = (self.options.max_output, self.options.timeout);
    let session = self.session.clone();
    async move {
      let link = session.link().clone();
      let over = link.clone();
      let late = async move {
        let Some(timeout) = timeout else { return std::future::pending().await };
        tokio::time::sleep(timeout).await;
        timeout.as_millis()
      };
      // On the I/O runtime, so a busy host does not leave stderr to grow.
      let mut run = Attached(io_runtime::handle().spawn(async move {
        let (held, runs) = launch(session, plan);
        let child = Child { held: held.clone() };
        let output = tokio::select! {
          biased;
          output = collect(child, runs, max) => output,
          millis = late => {
            let why = match held.state.waits.load(Ordering::Relaxed) {
              true => ". It did not start: it waited for a program that was killed before it",
              false => "",
            };
            let text = format!("{}: the command took over {millis} ms{why}", over.phase());
            Err(SshError::new(SshErrorCode::Timeout, text).into())
          }
        };
        if output.is_err() {
          held.state.kill();
        }
        output
      }));
      (&mut run.0).await.unwrap_or_else(|_| Err(link.refused("the command ended").into()))
    }
  }
}

async fn collect(
  child: Child,
  runs: impl Future<Output = Result<(), SshError>>,
  max: u64,
) -> Result<CommandOutput, OutputError> {
  runs.await?;
  let read = |stream: &'static str, output: ByteStream| async move {
    read_to_end(output, Some(max)).await.map_err(|error| match error {
      ReadToEndError::TooLarge(max) => OutputError::TooLarge { stream, max },
      ReadToEndError::Failed(error) => SshError::from_stream(error).into(),
    })
  };
  let (stdout, stderr) = tokio::try_join!(read("stdout", child.stdout()), read("stderr", child.stderr()))?;
  let exit = child.status().await?;
  Ok(CommandOutput { exit, stdout, stderr })
}

pub(crate) async fn child(session: Arc<SessionGuard>, plan: Plan) -> Result<Child, SshError> {
  Ok(Child { held: open(session, plan).await? })
}

/// Checks the name of a subsystem.
pub(crate) fn check_subsystem(name: &str) -> Result<(), String> {
  if name.is_empty() {
    return Err("The name of a subsystem is empty".into());
  }
  check_text("The name of a subsystem", name)
}

// ---- A connection from the server -----------------------------------------------------

pub(crate) fn check_host(host: &str, port: u16) -> Result<(), String> {
  if host.is_empty() {
    return Err("The host to connect to is empty".into());
  }
  check_text("host", host)?;
  if port == 0 {
    return Err("The port to connect to must be 1 to 65535".into());
  }
  Ok(())
}

pub(crate) async fn connected(
  session: Arc<SessionGuard>,
  start: Start,
  peer: String,
) -> Result<ChannelStream, SshError> {
  let held = open(session, Plan::new(start, ShellOptions::default())).await?;
  Ok(ChannelStream { held, peer, taken: AtomicBool::new(false) })
}

/// A connection that the server made: a byte duplex, with the shape of
/// `net::Conn`. It closes when the last of the stream, its view and its
/// futures is dropped; until then they keep the session open.
pub struct ChannelStream {
  held: Arc<Held>,
  /// What the server connected to, for messages.
  peer: String,
  /// Whether `take` gave the connection to another owner.
  taken: AtomicBool,
}

impl ChannelStream {
  /// What the peer sends. A view that is not read holds the peer back, once
  /// `SSH_UNREAD_MAX_BYTES` and the channel's window are full. Its drop drops
  /// the rest. A second call ends the view of the first one, and goes on
  /// where that one was.
  pub fn readable(&self) -> ByteStream {
    Box::pin(View::new(&self.held, Output::Stdout))
  }

  /// The bytes that wait for the host.
  #[cfg(test)]
  pub(crate) fn unread(&self) -> (usize, usize) {
    self.held.unread()
  }

  /// Writes after the writes before it, and waits while the server's window
  /// is full.
  pub fn write(&self, data: Vec<u8>) -> impl Future<Output = Result<(), SshError>> + Send + 'static {
    self.held.write(data)
  }

  /// Ends the write side after the writes before it. The view stays
  /// readable.
  pub fn close_write(&self) -> impl Future<Output = Result<(), SshError>> + Send + 'static {
    self.held.close_stdin()
  }

  /// Closes the connection at once: the view ends after what it holds, and a
  /// write fails. On a stream that was taken it does nothing, as with
  /// `net::Conn`: the connection has another owner.
  pub fn close(&self) {
    if !self.taken.load(Ordering::Relaxed) {
      self.held.state.close();
    }
  }

  /// `close`, except that the view fails with `reason` after what it holds.
  /// The first end wins, as with `net::Conn::abort`.
  pub fn abort(&self, reason: String) {
    if !self.taken.load(Ordering::Relaxed) {
      self.held.state.stdout.end(StreamEnd::Aborted(reason));
      self.held.state.close();
    }
  }

  /// Takes the connection out, for a protocol that runs over it. The stream
  /// is spent: its view ends and its writes fail. Waits for the writes before
  /// it. Fails, and takes nothing, on a stream that is closed, or that
  /// either side ended. `api` names the call in the error.
  pub async fn take(&self, api: &str) -> Result<ChannelIo, String> {
    let state = &self.held.state;
    let mut open = state.stdin.lock().await;
    if state.over.is_cancelled() {
      return Err(format!("{api}: connection is closed"));
    }
    if !*open {
      return Err(format!("{api}: write side is closed"));
    }
    if state.stdout.is_over() {
      return Err(format!("{api}: the connection's read side has ended"));
    }
    *open = false;
    self.taken.store(true, Ordering::Relaxed);
    Ok(ChannelIo {
      view: View::new(&self.held, Output::Stdout),
      held: self.held.clone(),
      peer: self.peer.clone(),
      chunk: Bytes::new(),
      sending: None,
      ended: false,
    })
  }
}

type Sending = Pin<Box<dyn Future<Output = Result<(), SshError>> + Send>>;

/// A `ChannelStream` taken apart. It closes the connection when it is
/// dropped, also when the `ChannelStream` is still there.
///
/// Its writes go the way of `ChannelStream::write`, and not through russh's
/// writer: a write that waits for window has to end with the channel and with
/// the session.
pub struct ChannelIo {
  held: Arc<Held>,
  view: View,
  peer: String,
  /// The rest of the last chunk of `view`.
  chunk: Bytes,
  /// The part that is on its way, or the end of the write side.
  sending: Option<Sending>,
  /// Whether the write side was ended.
  ended: bool,
}

impl ChannelIo {
  pub(crate) fn peer(&self) -> &str {
    &self.peer
  }

  fn poll_sent(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    let Some(sending) = &mut self.sending else { return Poll::Ready(Ok(())) };
    let sent = ready!(sending.as_mut().poll(cx));
    self.sending = None;
    Poll::Ready(sent.map_err(io::Error::other))
  }
}

impl Drop for ChannelIo {
  fn drop(&mut self) {
    self.held.state.close();
  }
}

impl AsyncRead for ChannelIo {
  fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
    while self.chunk.is_empty() {
      match ready!(Pin::new(&mut self.view).poll_next(cx)) {
        Some(chunk) => self.chunk = chunk?,
        None => return Poll::Ready(Ok(())),
      }
    }
    let count = self.chunk.len().min(buf.remaining());
    buf.put_slice(&self.chunk.split_to(count));
    Poll::Ready(Ok(()))
  }
}

impl AsyncWrite for ChannelIo {
  /// Takes a part when the one before it is sent. `poll_flush` waits for it.
  fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
    ready!(self.poll_sent(cx))?;
    if self.ended {
      return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
    }
    let part = Bytes::copy_from_slice(&data[..data.len().min(SSH_STDIN_CHUNK_BYTES)]);
    let count = part.len();
    let (state, link) = (self.held.state.clone(), self.held.session.link().clone());
    self.sending = Some(Box::pin(async move { state.send(&link, part).await }));
    if let Poll::Ready(Err(error)) = self.poll_sent(cx) {
      return Poll::Ready(Err(error));
    }
    Poll::Ready(Ok(count))
  }

  fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    self.poll_sent(cx)
  }

  fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    ready!(self.poll_sent(cx))?;
    if !self.ended {
      self.ended = true;
      let (state, link) = (self.held.state.clone(), self.held.session.link().clone());
      self.sending = Some(Box::pin(async move { state.send_eof(&link).await }));
    }
    self.poll_sent(cx)
  }
}

//! Engine-free subprocess core.
//!
//! The scripting-engine-independent half of `flux:subprocess`: the parsed
//! command spec, buffered `output()` run, and the streaming `spawn()` machinery
//! (the `Child` handle's stdin serialization / kill / status-wait, and the
//! `Supervisor` task that owns the OS child, races a kill request against exit,
//! and publishes the exit status). It names no scripting-engine types; the
//! marshalling layer (flux `forge_plugins/subprocess.rs`) decodes JS args into
//! a `CommandSpec`, drives these methods, wraps the child's stdout/stderr
//! byte streams in the shared body async-iterables, and encodes results back
//! to JS.
//!
//! Arguments are always an array, never a shell, so there is no per-platform
//! shell/quoting and no injection. `kill_on_drop(true)` reaps a timed-out or
//! abandoned child: dropping the future that owns it (or the `Supervisor`) kills
//! it. A `detached` spawn opts out of that tie: no pipes, its own process
//! group, never killed on drop, so it outlives the engine that started it
//! (a dev tool launching another runtime instance); the host runs its
//! `Supervisor` somewhere that outlives the engine too, or the child is
//! never reaped.
//!
//! A `group` child heads a group of every process it starts
//! (`ore::child::Group`: a process group on Unix, a job object on Windows).
//! Its kill, its timeout and its drop end the whole group, and its exit ends
//! what is left in it, reported as `leftover`; `output()` then returns at
//! the exit, not when the last holder of its pipes is gone.

use std::io;
use std::process::Stdio;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ore::child::{exit_signal, Group};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child as TokioChild, ChildStdin, Command as TokioCommand};
use tokio::sync::{watch, Mutex, Notify};
use tokio_util::io::ReaderStream;

use crate::stream::{to_byte_stream, ByteStream};
use crate::Value;

/// A parsed, reusable command spec. Shared (`Rc`) into each `output()`/`spawn()`
/// so the same reference can be run more than once, like a re-readable `file()`.
pub struct CommandSpec {
  pub cmd: String,
  pub args: Vec<String>,
  pub cwd: Option<String>,
  pub env: Vec<(String, String)>,
  pub stdin: Option<Vec<u8>>,
  pub timeout_ms: Option<u64>,
  pub as_bytes: bool,
  /// Outlive the spawner: null stdio, own process group, no kill on drop.
  pub detached: bool,
  /// Head a group of every process the child starts (`ore::child`): a kill,
  /// the timeout and a drop end the group, and the exit ends what is left.
  /// Not with `detached`: `check` refuses the two together, and so do
  /// `run_output` and `spawn`.
  pub group: bool,
}

/// The refusal of a spec that is both `detached` and `group`.
pub const DETACHED_GROUP: &str = "A detached child cannot be a group; drop one of the two";

/// The refusal of a spec that is `detached` and has `stdin`.
pub const DETACHED_STDIN: &str = "A detached child has no stdin pipe; drop the stdin option";

/// How long `output()` of a grouped child still reads its pipes after the
/// exit ended the group: what the ended processes wrote is in the pipes once
/// the kernel has torn them down, which takes moments; only a process that
/// left the group (`setsid`) could hold them open past this.
const GROUP_OUTPUT_DRAIN: Duration = Duration::from_millis(500);

/// The buffered result of a finished child (`output()`).
pub struct CommandOutput {
  pub code: Option<i32>,
  pub signal: Option<String>,
  pub stdout: Vec<u8>,
  pub stderr: Vec<u8>,
  pub as_bytes: bool,
  /// Whether the group still held a process at the exit (they were
  /// killed; on Linux and macOS one that exited and was not yet reaped
  /// counts, on Windows the child's own console host does not);
  /// `None` without the group option.
  pub leftover: Option<bool>,
}

/// The exit status of a spawned child (the `output()` shape without the buffered
/// streams). Cloneable so it can be published to multiple `status()` awaiters.
#[derive(Clone, Default)]
pub struct StatusData {
  pub code: Option<i32>,
  pub signal: Option<String>,
  /// As `CommandOutput::leftover`, and `None` after a kill too.
  pub leftover: Option<bool>,
}

/// The `{ code, signal, success, leftover }` fields shared by `output()` and
/// `status()`.
fn status_fields(code: Option<i32>, signal: Option<String>, leftover: Option<bool>) -> Vec<(String, Value)> {
  vec![
    ("code".to_string(), Value::from(code)),
    ("signal".to_string(), Value::from(signal)),
    ("success".to_string(), Value::from(code == Some(0))),
    ("leftover".to_string(), Value::from(leftover)),
  ]
}

impl From<StatusData> for Value {
  fn from(s: StatusData) -> Value {
    Value::Map(status_fields(s.code, s.signal, s.leftover))
  }
}

/// `{ code, signal, success, stdout, stderr }`; the streams are bytes when the
/// spec asked for `"buffer"` encoding, otherwise lossy UTF-8 strings.
impl From<CommandOutput> for Value {
  fn from(o: CommandOutput) -> Value {
    let stream = |bytes: Vec<u8>| {
      if o.as_bytes {
        Value::bytes(bytes)
      } else {
        Value::String(String::from_utf8_lossy(&bytes).into_owned())
      }
    };
    let mut m = status_fields(o.code, o.signal, o.leftover);
    m.push(("stdout".to_string(), stream(o.stdout)));
    m.push(("stderr".to_string(), stream(o.stderr)));
    Value::Map(m)
  }
}

impl CommandSpec {
  /// Run the child to completion, buffering stdout/stderr. The stdin bytes
  /// are written while both pipes are read, so a child that writes more
  /// than a pipe holds before it read all of its stdin does not hold the
  /// write, and one deadline (`timeout_ms`) covers the write, the run and
  /// the read. `kill_on_drop` reaps a timed-out child: on timeout the
  /// future owning the child is dropped, killing it. A grouped child's
  /// group is killed first (on a drop, by its own drop), its exit ends what
  /// is left in the group, and its pipes are read for at most
  /// GROUP_OUTPUT_DRAIN after (only a process that left the group still
  /// holds them then); without a group they are read to their end. Failures
  /// come back as plain message strings.
  pub async fn run_output(&self) -> Result<CommandOutput, String> {
    self.check().map_err(str::to_string)?;
    let mut command = TokioCommand::new(&self.cmd);
    command.args(&self.args);
    command.kill_on_drop(true);
    command.stdin(if self.stdin.is_some() { Stdio::piped() } else { Stdio::null() });
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    if let Some(cwd) = &self.cwd {
      command.current_dir(cwd);
    }
    for (k, v) in &self.env {
      command.env(k, v);
    }
    if self.grouped() {
      ore::child::group(command.as_std_mut());
    }

    let mut child = ore::threads::released(|| command.spawn()).map_err(|e| spawn_err(&self.cmd, e))?;
    // Declared after the child, so it drops first: the group is killed while
    // the leader is not yet reaped.
    let group = self.adopt(&child)?;
    let timed_out = || format!("command timed out after {}ms: {}", self.timeout_ms.unwrap_or_default(), self.cmd);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let stdin = child.stdin.take();
    let (status, leftover) = {
      let reading = async {
        tokio::join!(read_pipe(out_pipe.as_mut(), &mut stdout), read_pipe(err_pipe.as_mut(), &mut stderr));
      };
      tokio::pin!(reading);
      let feeding = async {
        if let (Some(bytes), Some(mut si)) = (&self.stdin, stdin) {
          si.write_all(bytes).await?;
          // On Windows tokio writes a child's pipe through its blocking
          // wrapper, which buffers the bytes and answers Ok at once: the
          // write's error comes only at the next write or at the flush.
          si.flush().await?;
          // Dropping si closes stdin so the child sees EOF.
        }
        Ok::<(), io::Error>(())
      };
      let write_failed = |e: io::Error| format!("failed to write stdin to {}: {e}", self.cmd);
      tokio::pin!(feeding);
      let exit = child.wait();
      tokio::pin!(exit);
      let deadline = async {
        match self.timeout_ms {
          Some(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
          None => std::future::pending().await,
        }
      };
      tokio::pin!(deadline);
      // The exit is watched while stdin is written: a grouped child that
      // exits while a process it left holds its stdin ends the run there.
      // For a grouped child the exit is the result: it is looked at first
      // (biased), and a broken pipe on stdin (the child, or what it left,
      // closed it, at its exit or before) ends the write, not the run. A
      // plain child's write error is the result, as it always was.
      let mut fed = false;
      let mut read_all = false;
      let status = loop {
        tokio::select! {
          biased;
          status = &mut exit => break status,
          fed_now = &mut feeding, if !fed => {
            fed = true;
            match (fed_now, &group) {
              (Ok(()), _) => {}
              (Err(e), Some(_)) if e.kind() == io::ErrorKind::BrokenPipe => {}
              (Err(e), group) => {
                if let Some(group) = group {
                  group.kill();
                }
                return Err(write_failed(e));
              }
            }
          }
          () = &mut reading, if !read_all => read_all = true,
          () = &mut deadline => {
            if let Some(group) = &group {
              group.kill();
            }
            return Err(timed_out());
          }
        }
      };
      let status = match status {
        Ok(status) => status,
        Err(e) => {
          if let Some(group) = &group {
            group.kill();
          }
          return Err(format!("failed to run {}: {e}", self.cmd));
        }
      };
      // Reaped just now: the group's id is still the leader's.
      let leftover = group.map(|group| group.end(&status));
      if leftover.is_some() {
        // The group is ended: nothing is left to take the rest of stdin, and
        // only a process that left the group can still hold the pipes.
        if !read_all {
          let _ = tokio::time::timeout(GROUP_OUTPUT_DRAIN, &mut reading).await;
        }
      } else {
        // A plain child: the write, then the read, run to their end under
        // the deadline, as a run that waits for the whole output.
        if !fed {
          tokio::select! {
            fed_now = &mut feeding => fed_now.map_err(write_failed)?,
            () = &mut deadline => return Err(timed_out()),
          }
        }
        if !read_all {
          tokio::select! {
            () = &mut reading => {}
            () = &mut deadline => return Err(timed_out()),
          }
        }
      }
      (status, leftover)
    };
    Ok(CommandOutput {
      code: status.code(),
      signal: exit_signal(&status),
      stdout,
      stderr,
      as_bytes: self.as_bytes,
      leftover,
    })
  }

  /// Whether the spec can run: not both `detached` and `group`.
  pub fn check(&self) -> Result<(), &'static str> {
    if self.detached && self.group {
      return Err(DETACHED_GROUP);
    }
    if self.detached && self.stdin.is_some() {
      return Err(DETACHED_STDIN);
    }
    Ok(())
  }

  /// Whether the child heads a group, the one test every site asks.
  fn grouped(&self) -> bool {
    self.group && !self.detached
  }

  /// The group of a child just spawned with `ore::child::group`, `None`
  /// without the option. On a failure ore has ended the group already, and
  /// the caller drops the child, which kills and reaps it.
  fn adopt(&self, child: &TokioChild) -> Result<Option<Group>, String> {
    if !self.grouped() {
      return Ok(None);
    }
    let pid = child.id().ok_or_else(|| format!("failed to spawn {}: no process group: the child is gone", self.cmd))?;
    Group::adopt(pid).map(Some).map_err(|e| format!("failed to spawn {}: no process group: {e}", self.cmd))
  }

  /// Spawn the child with piped stdio and set up its supervisor. Returns the
  /// engine-free `Child` handle, the raw stdout/stderr (the caller wraps them in
  /// its own stream type; `None` for a detached child, whose stdio is null), the
  /// `Supervisor` (the caller spawns `run()`), and any initial stdin to write
  /// (the caller spawns a `write_stdin`). A failure to launch is a plain message
  /// string. Spawning the tasks is host-specific, so it stays with the caller.
  pub fn spawn(&self) -> Result<Spawned, String> {
    self.check().map_err(str::to_string)?;
    let mut command = TokioCommand::new(&self.cmd);
    command.args(&self.args);
    if self.detached {
      command.kill_on_drop(false);
      command.stdin(Stdio::null());
      command.stdout(Stdio::null());
      command.stderr(Stdio::null());
      // Its own group, so a Ctrl+C aimed at the spawner's terminal stops here.
      ore::child::detach(command.as_std_mut());
    } else {
      command.kill_on_drop(true);
      command.stdin(Stdio::piped());
      command.stdout(Stdio::piped());
      command.stderr(Stdio::piped());
      if self.grouped() {
        ore::child::group(command.as_std_mut());
      }
    }
    if let Some(cwd) = &self.cwd {
      command.current_dir(cwd);
    }
    for (k, v) in &self.env {
      command.env(k, v);
    }

    let mut child = ore::threads::released(|| command.spawn()).map_err(|e| spawn_err(&self.cmd, e))?;
    let group = self.adopt(&child)?;
    let pid = child.id();
    let stdout = pipe_stream(child.stdout.take());
    let stderr = pipe_stream(child.stderr.take());

    // stdin is behind an async Mutex so write()/endStdin() serialize: a write
    // holds the lock across its (backpressure-respecting) write_all, so concurrent
    // writes queue instead of racing.
    let stdin = Rc::new(Mutex::new(child.stdin.take()));
    let kill_notify = Arc::new(Notify::new());
    let (status_tx, status_rx) = watch::channel(None::<StatusData>);

    let group_kind = group.as_ref().map(|_| ore::child::GROUP_KIND);
    let handle = Child { pid, group_kind, stdin, kill_notify: kill_notify.clone(), status_rx };
    let supervisor = Supervisor { group, child, kill_notify, status_tx };
    Ok(Spawned { child: handle, stdout, stderr, supervisor, initial_stdin: self.stdin.clone() })
  }
}

/// Read `pipe` to its end into `into`; what was read stays there when the
/// read is cut short.
async fn read_pipe<R: AsyncRead + Unpin>(pipe: Option<&mut R>, into: &mut Vec<u8>) {
  if let Some(pipe) = pipe {
    let _ = pipe.read_to_end(into).await;
  }
}

/// The pieces of a freshly spawned child the caller wires up: the `Child` handle,
/// its stdout/stderr (to wrap in the host's stream type), the `Supervisor` (to
/// spawn), and any initial stdin (to write on a spawned task).
pub struct Spawned {
  pub child: Child,
  /// The child's output pipes as byte streams; a detached child has null
  /// stdio, so its streams end immediately.
  pub stdout: ByteStream,
  pub stderr: ByteStream,
  pub supervisor: Supervisor,
  pub initial_stdin: Option<Vec<u8>>,
}

/// A child's output pipe as a `ByteStream`; `None` (a detached child's null
/// stdio) is an empty stream, so consumers need no special case.
fn pipe_stream<R: AsyncRead + Send + 'static>(pipe: Option<R>) -> ByteStream {
  match pipe {
    Some(pipe) => to_byte_stream(ReaderStream::new(pipe)),
    None => to_byte_stream(ReaderStream::new(tokio::io::empty())),
  }
}

/// A handle to a spawned child: interactive stdin, kill, and exit status. Cloned
/// into each host callback and the initial-stdin task; all clones share the same
/// stdin pipe, kill signal, and status channel.
#[derive(Clone)]
pub struct Child {
  pid: Option<u32>,
  group_kind: Option<&'static str>,
  stdin: Rc<Mutex<Option<ChildStdin>>>,
  kill_notify: Arc<Notify>,
  status_rx: watch::Receiver<Option<StatusData>>,
}

impl Child {
  pub fn pid(&self) -> Option<u32> {
    self.pid
  }

  /// What holds the child's processes (`ore::child::GROUP_KIND`), `None`
  /// without the group option.
  pub fn group_kind(&self) -> Option<&'static str> {
    self.group_kind
  }

  /// Write to the child's stdin, serialized behind the stdin lock. Errors if
  /// stdin has been closed (`end_stdin`) or the write fails.
  pub async fn write_stdin(&self, bytes: Vec<u8>) -> Result<(), String> {
    let mut guard = self.stdin.lock().await;
    match guard.as_mut() {
      Some(si) => {
        si.write_all(&bytes).await.map_err(|e| format!("write stdin: {e}"))?;
        // On Windows tokio's blocking pipe wrapper buffers the write and
        // answers Ok at once: the flush is where this write's error comes,
        // not at a later write.
        si.flush().await.map_err(|e| format!("write stdin: {e}"))
      }
      None => Err("stdin is closed".to_string()),
    }
  }

  /// Close stdin so the child sees EOF, after any queued writes drain (it takes
  /// the same lock).
  pub async fn end_stdin(&self) {
    self.stdin.lock().await.take();
  }

  /// Request termination (portable; SIGKILL / TerminateProcess via the
  /// supervisor's `start_kill`); of the whole group for a grouped child.
  pub fn kill(&self) {
    self.kill_notify.notify_one();
  }

  /// Resolve when the child exits, with its exit status. Multiple callers may
  /// await independently; each sees the same published status.
  pub async fn status(&self) -> StatusData {
    let mut rx = self.status_rx.clone();
    loop {
      if let Some(d) = rx.borrow_and_update().clone() {
        return d;
      }
      if rx.changed().await.is_err() {
        return StatusData::default();
      }
    }
  }
}

/// Owns the OS child for its whole life: waits for exit (or a kill request) and
/// publishes the exit status over a watch channel. The caller spawns `run()` and
/// holds the engine alive for its duration; for a detached child it runs it
/// where the engine's teardown cannot reach (the supervisor is `Send` for that).
pub struct Supervisor {
  /// Declared before the child: a dropped supervisor kills the group while
  /// the leader is not yet reaped.
  group: Option<Group>,
  child: TokioChild,
  kill_notify: Arc<Notify>,
  status_tx: watch::Sender<Option<StatusData>>,
}

impl Supervisor {
  pub async fn run(mut self) {
    let mut killed = false;
    let status = loop {
      tokio::select! {
        _ = self.kill_notify.notified() => {
          killed = true;
          match &self.group {
            Some(group) => group.kill(),
            None => { let _ = self.child.start_kill(); }
          }
        }
        res = self.child.wait() => break res,
      }
    };
    let data = match status {
      Ok(st) => {
        // Reaped just now: the group's id is still the leader's. After a
        // kill the group's members are dying with it, so what was left says
        // nothing: no answer.
        let ended = self.group.take().map(|group| group.end(&st));
        let leftover = if killed { None } else { ended };
        StatusData { code: st.code(), signal: exit_signal(&st), leftover }
      }
      // No status, no reap: the drop below kills the group as it is.
      Err(_) => StatusData::default(),
    };
    let _ = self.status_tx.send(Some(data));
  }
}

/// `which(cmd)` -> absolute path to the resolved executable, or `None`.
/// Cross-platform PATH lookup (handles Windows PATHEXT / .exe).
pub fn which(cmd: String) -> Option<String> {
  which::which(cmd).ok().map(|p| p.to_string_lossy().into_owned())
}

fn spawn_err(cmd: &str, e: io::Error) -> String {
  if e.kind() == io::ErrorKind::NotFound {
    format!("command not found: {cmd}")
  } else {
    format!("failed to spawn {cmd}: {e}")
  }
}

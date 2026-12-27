//! The programs of the test server. A command line is its own script: steps
//! with a semicolon between them, each one a word and at most one argument.
//!
//! | Step | What the program does |
//! |---|---|
//! | `out N`, `err N` | Writes the first N bytes of `pattern` to stdout or stderr |
//! | `say TEXT`, `warn TEXT` | Writes a line to stdout or stderr |
//! | `cat` | Writes stdin to stdout, to its end |
//! | `drain` | Reads stdin to its end, and says how many bytes it had |
//! | `env NAME` | Says the value of a variable |
//! | `size` | Says the size and the kind of its terminal |
//! | `resized` | Waits for another size, and says it |
//! | `signalled` | Waits for a signal. It reads no stdin meanwhile |
//! | `hang` | Waits for ever, without reading stdin |
//! | `flood` | Says again and again that it takes flow control, which means nothing |
//! | `exit N` | Reports the exit code N |
//! | `die` | Reports the last signal as its end |
//! | `dies N` | Reports a signal as its end again and again, each time with a text of N bytes |
//! | `stubborn` | Nothing. No SIGKILL ends this program |
//! | `deaf` | Nothing. The first SIGKILL does not end this program |
//! | `quit` | Closes the channel, whatever steps come after |
//!
//! A SIGKILL ends the program at any step, unless `stubborn` or `deaf` is one
//! of them.
//!
//! At the end of the script the channel closes. Another step is unknown, as a
//! program that is not there: exit code 127.

use std::collections::HashMap;

use bytes::Bytes;
use russh::server::{Handle, Msg};
use russh::{ChannelId, ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Sig};
use tokio::sync::watch;

/// The kind of extended data that is stderr.
pub(super) const STDERR: u32 = 1;

/// What a shell says for a program that it does not find.
const NOT_FOUND: u32 = 127;

/// One write of `out` and `err`, as a program with a large buffer.
const WRITE_BYTES: usize = 32 * 1024;

/// The period of `pattern`. It divides no buffer size, so a part that is
/// lost or doubled shows.
pub(crate) const PATTERN_BYTES: usize = 251;

/// The first `count` bytes of what `out` and `err` write.
pub fn pattern(count: usize) -> Vec<u8> {
  (0..count).map(|at| (at % PATTERN_BYTES) as u8).collect()
}

/// What a client told a channel beside its stdin.
#[derive(Clone, Debug, Default)]
pub(super) struct Told {
  pub(super) env: HashMap<String, String>,
  pub(super) term: String,
  pub(super) size: Option<(u32, u32)>,
  pub(super) signal: Option<Sig>,
  /// The SIGKILLs that came, and how many it takes to end the program.
  pub(super) kills: usize,
  pub(super) dies_after: usize,
}

impl Told {
  pub(super) fn is_killed(&self) -> bool {
    self.dies_after > 0 && self.kills >= self.dies_after
  }
}

/// How many SIGKILLs end the program of `script`.
pub(super) fn dies_after(script: &str) -> usize {
  let has = |name: &str| script.split(';').any(|step| step.trim() == name);
  match (has("stubborn"), has("deaf")) {
    (true, _) => usize::MAX,
    (_, true) => 2,
    _ => 1,
  }
}

pub(super) struct Program {
  pub(super) id: ChannelId,
  pub(super) handle: Handle,
  pub(super) read: ChannelReadHalf,
  pub(super) write: ChannelWriteHalf<Msg>,
  pub(super) told: watch::Receiver<Told>,
}

/// The client is gone, or closed the channel.
struct Gone;

impl<E> From<E> for Gone
where
  E: std::fmt::Debug,
{
  fn from(_: E) -> Gone {
    Gone
  }
}

impl Program {
  /// Returns whether a SIGKILL ended it.
  pub(super) async fn run(self, script: &str) -> bool {
    let (id, handle, mut told) = (self.id, self.handle.clone(), self.told.clone());
    tokio::select! {
      biased;
      // Fails with the end of the session.
      Ok(_) = told.wait_for(Told::is_killed) => {}
      () = self.steps(script) => return false,
    }
    let _ = handle.exit_signal_request(id, Sig::KILL, false, String::new(), String::new()).await;
    let _ = handle.close(id).await;
    true
  }

  async fn steps(mut self, script: &str) {
    for step in script.split(';').map(str::trim) {
      if step == "quit" {
        break;
      }
      if self.step(step).await.is_err() {
        return;
      }
    }
    let _ = self.write.eof().await;
    let _ = self.write.close().await;
  }

  async fn step(&mut self, step: &str) -> Result<(), Gone> {
    let (name, argument) = step.split_once(' ').unwrap_or((step, ""));
    let count = argument.parse::<usize>().unwrap_or_default();
    match name {
      "" | "stubborn" | "deaf" => {}
      "out" | "err" => {
        let data = Bytes::from(pattern(count));
        for at in (0..count).step_by(WRITE_BYTES) {
          self.write(name == "err", data.slice(at..count.min(at + WRITE_BYTES))).await?;
        }
      }
      "say" | "warn" => self.write(name == "warn", format!("{argument}\n").into()).await?,
      "cat" => {
        while let Some(data) = self.stdin().await? {
          self.write(false, data).await?;
        }
      }
      "drain" => {
        let mut count = 0;
        while let Some(data) = self.stdin().await? {
          count += data.len();
        }
        self.say(&count.to_string()).await?;
      }
      "env" => {
        let value = self.told.borrow().env.get(argument).cloned().unwrap_or_default();
        self.say(&value).await?;
      }
      "size" => {
        let (size, term) = (self.told.borrow().size, self.told.borrow().term.clone());
        let (cols, rows) = size.unwrap_or_default();
        self.say(&format!("{cols}x{rows} {term}")).await?;
      }
      "resized" => {
        let before = self.told.borrow().size;
        let after = self.told.wait_for(|told| told.size != before).await?.size;
        let (cols, rows) = after.unwrap_or_default();
        self.say(&format!("{cols}x{rows}")).await?;
      }
      "signalled" => {
        self.told.wait_for(|told| told.signal.is_some()).await?;
      }
      // Also the end of the session, as the server drops what it was told.
      "hang" => while self.told.changed().await.is_ok() {},
      "flood" => loop {
        self.handle.xon_xoff_request(self.id, true).await?;
      },
      "exit" => self.write.exit_status(count as u32).await?,
      "die" => {
        let signal = self.told.borrow().signal.clone().unwrap_or(Sig::KILL);
        self.handle.exit_signal_request(self.id, signal, false, String::new(), String::new()).await?;
      }
      "dies" => loop {
        self.handle.exit_signal_request(self.id, Sig::KILL, false, "x".repeat(count), String::new()).await?;
      },
      _ => {
        self.write(true, format!("{name}: not found\n").into()).await?;
        self.write.exit_status(NOT_FOUND).await?;
      }
    }
    Ok(())
  }

  async fn say(&self, text: &str) -> Result<(), Gone> {
    self.write(false, format!("{text}\n").into()).await
  }

  async fn write(&self, stderr: bool, data: Bytes) -> Result<(), Gone> {
    if stderr {
      self.write.extended_data_bytes(STDERR, data).await?;
    } else {
      self.write.data_bytes(data).await?;
    }
    Ok(())
  }

  /// The next part of stdin, `None` at its end.
  async fn stdin(&mut self) -> Result<Option<Bytes>, Gone> {
    loop {
      match self.read.wait().await {
        Some(ChannelMsg::Data { data }) => return Ok(Some(data)),
        Some(ChannelMsg::Eof) => return Ok(None),
        Some(ChannelMsg::Close) | None => return Err(Gone),
        Some(_) => {}
      }
    }
  }
}

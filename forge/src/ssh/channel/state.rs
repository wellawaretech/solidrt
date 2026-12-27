//! How a channel ends, as one value.
//!
//! The server reports the end of the program, this side kills the program, or
//! it lets go of it. The three come from different threads and in any order,
//! and each is one change of the value. So nobody sees half of one: what
//! starts when it sees the exit of a killed program sees the kill too, and no
//! signal waits for a program whose end the server reported.

use std::future::Future;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{timeout_at, Instant};

use super::{Exit, KILL};

/// A killed program that did not end gets its second SIGKILL after the time
/// of its channel (`SSH_KILLED_LINGER_MS`) divided by this. A larger one
/// leaves the program less time to be ready for a signal, a smaller one less
/// time to end.
pub(crate) const KILL_AGAIN_DIVISOR: u32 = 2;

#[derive(Default)]
struct Known {
  /// What `Child::status` gives. The first one stays: the server's report,
  /// or an empty one from when this side let go.
  exit: Option<Exit>,
  /// The server reported the end, or closed the channel. `exit` alone does
  /// not say who set it.
  reported: bool,
  /// When this side killed the program.
  killed: Option<Instant>,
  /// The signals that were not sent yet, in order, and each one once: a
  /// process cannot have the same one pending twice either. Empty once the
  /// end is reported: the number of the process can be another's by then.
  signals: Vec<&'static str>,
}

impl Known {
  /// Returns whether it is the first exit.
  fn exit(&mut self, exit: Exit) -> bool {
    let first = self.exit.is_none();
    self.exit.get_or_insert(exit);
    first
  }

  /// Returns whether it is one more that waits.
  fn signal(&mut self, name: &'static str) -> bool {
    let new = !self.reported && !self.signals.contains(&name);
    if new {
      self.signals.push(name);
    }
    new
  }
}

/// The end of one channel, and the signals that its program is still to get.
#[derive(Default)]
pub(crate) struct ChannelEnd(watch::Sender<Known>);

impl ChannelEnd {
  /// The server reported the end of the program, or closed the channel. The
  /// first report wins. The signals that wait go to nobody any more.
  pub(crate) fn report(&self, exit: Exit) {
    self.0.send_if_modified(|known| {
      let first = !std::mem::replace(&mut known.reported, true);
      if first {
        known.exit(exit);
        known.signals.clear();
      }
      first
    });
  }

  /// This side waits for no exit any more.
  pub(crate) fn let_go(&self) {
    self.0.send_if_modified(|known| known.exit(Exit::default()));
  }

  /// `let_go`, and the program is to get a SIGKILL after the signals that
  /// wait. Not one whose end was reported, and each one once.
  pub(crate) fn kill(&self) {
    self.0.send_if_modified(|known| {
      let kills = !known.reported && known.killed.is_none();
      if kills {
        known.killed = Some(Instant::now());
        known.signal(KILL);
      }
      known.exit(Exit::default()) || kills
    });
  }

  /// `name` is to go out after the signals that wait, unless the server
  /// reported the end.
  pub(crate) fn signal(&self, name: &'static str) {
    self.0.send_if_modified(|known| known.signal(name));
  }

  /// `name` went out.
  pub(crate) fn sent(&self, name: &'static str) {
    self.0.send_if_modified(|known| {
      known.signals.retain(|other| *other != name);
      // Nobody waits for fewer signals.
      false
    });
  }

  /// The signal that goes out next.
  pub(crate) fn next_signal(&self) -> Option<&'static str> {
    self.0.borrow().signals.first().copied()
  }

  /// When this side killed the program.
  pub(crate) fn killed_at(&self) -> Option<Instant> {
    self.0.borrow().killed
  }

  /// Resolves with the exit, once there is one.
  pub(crate) async fn exit(&self) -> Exit {
    let mut known = self.0.subscribe();
    // Fails only without a sender, which `self` holds.
    let exit = known.wait_for(|known| known.exit.is_some()).await.ok().and_then(|known| known.exit.clone());
    exit.unwrap_or_default()
  }

  /// Resolves when the server has reported the end.
  pub(crate) async fn reported(&self) {
    // Fails only without a sender, which `self` holds.
    let _ = self.0.subscribe().wait_for(|known| known.reported).await;
  }

  /// Resolves when the server has reported the end of the program that was
  /// killed at `killed`, and `wait` after that at the latest. Partway it runs
  /// `kill_again`, unless the program ended.
  pub(crate) async fn reported_within(&self, killed: Instant, wait: Duration, kill_again: impl Future<Output = ()>) {
    if timeout_at(killed + wait / KILL_AGAIN_DIVISOR, self.reported()).await.is_err() {
      kill_again.await;
      // The end of the time is an end of the wait too.
      let _ = timeout_at(killed + wait, self.reported()).await;
    }
  }

  /// Tells of each change from now on.
  pub(crate) fn changes(&self) -> Changes {
    Changes(self.0.subscribe())
  }

  /// The signals that wait.
  #[cfg(test)]
  pub(crate) fn signals(&self) -> Vec<&'static str> {
    self.0.borrow().signals.clone()
  }
}

pub(crate) struct Changes(watch::Receiver<Known>);

impl Changes {
  /// Resolves when something changed since the last time, or since this was
  /// made.
  pub(crate) async fn next(&mut self) {
    if self.0.changed().await.is_err() {
      // The channel is gone, and changes no more.
      std::future::pending().await
    }
  }
}

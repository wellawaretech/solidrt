//! The thread of an arm whose answers come on threads of the system. A
//! callback posts what it got, and the one thread (`ore-discovery`) holds
//! all state and does the rest: no lock, and no work in a callback.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::OnceLock;
use std::time::Instant;

use super::DiscoveryError;

/// The state of an arm, made on its thread.
pub(super) trait Worker: Default {
  type Message: Send + 'static;

  fn take(&mut self, message: Self::Message);
  /// When `tick` has something to do next.
  fn next_time(&self) -> Option<Instant>;
  /// Do what is due; called after each message too.
  fn tick(&mut self);
}

/// The way to the thread of an arm, which starts with the first message and
/// lasts as long as the process.
pub(super) struct Mailbox<M>(OnceLock<Sender<M>>);

impl<M: Send + 'static> Mailbox<M> {
  pub const fn new() -> Self {
    Mailbox(OnceLock::new())
  }

  pub fn post<W: Worker<Message = M>>(&self, message: M) -> Result<(), DiscoveryError> {
    let sender = self.0.get_or_init(|| {
      let (sender, receiver) = channel();
      let spawned = std::thread::Builder::new().name("ore-discovery".to_string()).spawn(move || run::<W>(&receiver));
      if let Err(e) = spawned {
        // The receiver went with the closure: every call answers Unavailable.
        log::info!("[ore] The discovery thread could not start: {e}");
      }
      sender
    });
    sender.send(message).map_err(|_| DiscoveryError::Unavailable)
  }
}

fn run<W: Worker>(messages: &Receiver<W::Message>) {
  let mut worker = W::default();
  loop {
    let message = match worker.next_time() {
      None => messages.recv().map_err(|_| RecvTimeoutError::Disconnected),
      Some(time) => messages.recv_timeout(time.saturating_duration_since(Instant::now())),
    };
    match message {
      Ok(message) => worker.take(message),
      Err(RecvTimeoutError::Timeout) => {}
      // The sender is a static: never.
      Err(RecvTimeoutError::Disconnected) => return,
    }
    worker.tick();
  }
}

/// The id of the next request, which its callbacks carry; 0 is none.
pub(super) fn next_id() -> usize {
  static NEXT: AtomicUsize = AtomicUsize::new(1);
  NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Calls `stop` with its id when dropped.
pub(super) struct Request {
  pub id: usize,
  pub stop: fn(usize),
}

impl Drop for Request {
  fn drop(&mut self) {
    (self.stop)(self.id);
  }
}

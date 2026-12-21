//! Engine-free half of isolates: the link between two runtimes, the call
//! protocol that travels on it, and the kill switch that ends one.
//!
//! A `Link` is one end of a bidirectional, unbounded message queue. Calls go
//! parent -> child (`Msg::Call`), replies child -> parent (`Msg::Reply`), and
//! a child's uncaught errors child -> parent (`Msg::Error`). A call whose
//! result is a stream (an async iterable) is announced with `Msg::Stream` and
//! then pulled item by item (`Msg::Next` -> `Msg::Yield`) until a `Reply` ends
//! it, or `Msg::Return` ends it early. Arguments and
//! results are neutral `Value`s (copied, shared-nothing). `Link::pair` makes
//! the two ends; the host hands one to each runtime. Which runtime a link
//! belongs to and how the peer runs (a thread, an engine) is the host's
//! business (see okf/done/isolates-and-ports.md).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, Notify};

use crate::Value;

/// What a call rejects with, crossing the link as data: an error (rebuilt as
/// a real error on the peer), or - when the throw was not an Error - the
/// thrown value itself, sendable values only. Internal failures (a missing
/// export, a closed link, an exit) are plain messages via `From`.
pub enum Thrown {
  Error(CallError),
  Value(Value),
}

impl From<String> for Thrown {
  fn from(message: String) -> Self {
    Thrown::Error(CallError::bounded("Error".to_string(), message, None, None, false))
  }
}

/// The most bytes of an error's `name` that cross a link; the rest is cut
/// off. Error names are short words.
pub const MAX_ERROR_NAME_BYTES: usize = 256;
/// The most bytes of an error's `message` that cross a link; the rest is
/// cut off.
pub const MAX_ERROR_MESSAGE_BYTES: usize = 64 * 1024;
/// The most bytes of an error's `stack` that cross a link; the rest is cut
/// off. Room for a deep stack's frames.
pub const MAX_ERROR_STACK_BYTES: usize = 64 * 1024;

/// `text` cut to at most `max` bytes, at a character boundary.
fn cut(mut text: String, max: usize) -> String {
  if text.len() > max {
    let mut end = max;
    while !text.is_char_boundary(end) {
      end -= 1;
    }
    text.truncate(end);
  }
  text
}

/// A thrown error as data: the error's `name` (its constructor's), `message`,
/// its stack text, and its `cause` chain - each cause another error or a
/// sendable value; an unsendable cause is dropped, as is anything past the
/// sender's depth cap (which also ends a cyclic chain). The name, the
/// message and the stack are bounded (`bounded`, the only way to make one).
pub struct CallError {
  name: String,
  message: String,
  stack: Option<String>,
  cause: Option<Box<Thrown>>,
  dom_exception: bool,
}

/// The parts of a `CallError`, taken apart by its receiver (`into_parts`).
pub struct CallErrorParts {
  pub name: String,
  pub message: String,
  pub stack: Option<String>,
  pub cause: Option<Box<Thrown>>,
  /// Web IDL's `DOMException` rather than an ECMAScript error: the receiver
  /// rebuilds the same class, with the same `name`.
  pub dom_exception: bool,
}

impl CallError {
  /// An error as it crosses a link: the name, the message and the stack
  /// cut to `MAX_ERROR_NAME_BYTES`, `MAX_ERROR_MESSAGE_BYTES` and
  /// `MAX_ERROR_STACK_BYTES` (a peer's error is outside input).
  pub fn bounded(
    name: String,
    message: String,
    stack: Option<String>,
    cause: Option<Box<Thrown>>,
    dom_exception: bool,
  ) -> CallError {
    CallError {
      name: cut(name, MAX_ERROR_NAME_BYTES),
      message: cut(message, MAX_ERROR_MESSAGE_BYTES),
      stack: stack.map(|stack| cut(stack, MAX_ERROR_STACK_BYTES)),
      cause,
      dom_exception,
    }
  }

  pub fn name(&self) -> &str {
    &self.name
  }

  pub fn message(&self) -> &str {
    &self.message
  }

  pub fn stack(&self) -> Option<&str> {
    self.stack.as_deref()
  }

  /// Whether the error is a `DOMException`.
  pub fn dom_exception(&self) -> bool {
    self.dom_exception
  }

  /// The parts, for the receiver that rebuilds the error.
  pub fn into_parts(self) -> CallErrorParts {
    let CallError { name, message, stack, cause, dom_exception } = self;
    CallErrorParts { name, message, stack, cause, dom_exception }
  }
}

/// One message on a link.
pub enum Msg {
  /// Parent -> child: call the module export `name` with `args`; answer with
  /// a `Reply` carrying the same `id`.
  Call { id: u64, name: String, args: Vec<Value> },
  /// Child -> parent: the outcome of the call `id` (a throw as `Thrown`
  /// data). For a stream this is the end of it: `Ok` when the iterator
  /// completed, `Err` when it threw.
  Reply { id: u64, result: Result<Value, Thrown> },
  /// Child -> parent: call `id` returned an async iterable; its items follow
  /// as `Yield`s, one per `Next`.
  Stream { id: u64 },
  /// Parent -> child: pull the next item of stream `id`.
  Next { id: u64 },
  /// Parent -> child: end stream `id` early (the iterator's `return()`).
  Return { id: u64 },
  /// Child -> parent: one item of stream `id`.
  Yield { id: u64, value: Value },
  /// Child -> parent: an uncaught error not tied to a call (already logged on
  /// the child's side).
  Error(String),
}

/// One end of a port. Cheaply cloned; every clone shares the same queue ends.
#[derive(Clone)]
pub struct Link {
  tx: Arc<Mutex<Option<mpsc::UnboundedSender<Msg>>>>,
  rx: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Msg>>>,
}

impl Link {
  /// The two ends of a new port.
  pub fn pair() -> (Link, Link) {
    let (a_tx, a_rx) = mpsc::unbounded_channel();
    let (b_tx, b_rx) = mpsc::unbounded_channel();
    let a = Link { tx: Arc::new(Mutex::new(Some(a_tx))), rx: Arc::new(tokio::sync::Mutex::new(b_rx)) };
    let b = Link { tx: Arc::new(Mutex::new(Some(b_tx))), rx: Arc::new(tokio::sync::Mutex::new(a_rx)) };
    (a, b)
  }

  /// Queue a message for the peer. `Err` only when this end is closed; a peer
  /// that is gone drops the message silently, like posting to an exited
  /// worker.
  pub fn send(&self, msg: Msg) -> Result<(), String> {
    match self.tx.lock().expect("link sender poisoned").as_ref() {
      Some(tx) => {
        let _ = tx.send(msg);
        Ok(())
      }
      None => Err("port is closed".to_string()),
    }
  }

  /// Wait for the next message; `None` once the peer closed its end (or is
  /// gone) and the queue is drained. Concurrent callers are served in turn.
  pub async fn recv(&self) -> Option<Msg> {
    self.rx.lock().await.recv().await
  }

  /// Stop sending. The peer's `recv` reports `None` once it has drained
  /// what was already queued. Idempotent.
  pub fn close(&self) {
    self.tx.lock().expect("link sender poisoned").take();
  }
}

/// A one-shot kill switch for a runtime: `flag` is polled by the runtime's
/// interrupt handler (unwinds busy JS), `notify` wakes the host loop that owns
/// the runtime so it can drop it.
#[derive(Default)]
pub struct Kill {
  flag: Arc<AtomicBool>,
  notify: Notify,
}

impl Kill {
  /// The flag to hand the runtime's interrupt handler.
  pub fn flag(&self) -> Arc<AtomicBool> {
    self.flag.clone()
  }

  pub fn fire(&self) {
    self.flag.store(true, Ordering::Relaxed);
    self.notify.notify_one();
  }

  /// Resolves once `fire` has been called (before or after the await).
  pub async fn fired(&self) {
    self.notify.notified().await;
  }
}

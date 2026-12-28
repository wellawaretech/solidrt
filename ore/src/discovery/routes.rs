//! Hands the signals of the daemon's resolvers to the task of each one.
//!
//! The path of a resolver is known only from the reply that makes it, and
//! Avahi 0.8 can send the resolver's answer directly after that reply. A
//! subscription to the path comes too late for it, and the daemon does not
//! send it again. So one subscription, older than every resolver, takes the
//! signals of all of them, and this sorts them by path. A signal of a path
//! nobody has claimed is kept for as long as a resolver of its sender is being
//! made.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::mpsc::{channel, Receiver, Sender};

/// The most signals that wait for one resolver's task. A resolver sends one
/// for each change of its service.
pub(crate) const ROUTE_QUEUE: usize = 64;

/// The most paths nobody has claimed whose signals are kept: four times the
/// objects Avahi gives one client by default (1024). The signals of a path
/// past it are lost, with a warning.
pub(crate) const MAX_EARLY: usize = 4096;

/// The unique bus name of the daemon, and the path of its object: a daemon
/// that restarts uses the paths again.
type Key = (String, String);

/// None once a signal did not fit: the route ends after those that did.
type Queue<T> = Option<Sender<T>>;

pub(crate) struct Routes<T>(Mutex<State<T>>);

struct State<T> {
  open: HashMap<Key, Queue<T>>,
  /// Of paths nobody has claimed, of the daemons in `making` only.
  early: HashMap<Key, (Queue<T>, Receiver<T>)>,
  /// How many resolvers each daemon is making, by its unique name. Any
  /// process can send us a signal; the bus vouches for the name.
  making: HashMap<String, usize>,
}

impl<T> Routes<T> {
  pub fn new() -> Arc<Routes<T>> {
    Arc::new(Routes(Mutex::new(State { open: HashMap::new(), early: HashMap::new(), making: HashMap::new() })))
  }

  fn state(&self) -> MutexGuard<'_, State<T>> {
    self.0.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Say that the daemon `owner` is about to make a resolver. Before the call
  /// that makes it.
  pub fn making(self: &Arc<Self>, owner: &str) -> Making<T> {
    *self.state().making.entry(owner.to_string()).or_default() += 1;
    Making { routes: self.clone(), owner: owner.to_string() }
  }

  /// Hand `signal` to the route of its path. Never waits.
  pub fn deliver(&self, owner: &str, path: &str, signal: T) {
    let mut state = self.state();
    let state = &mut *state;
    let key = (owner.to_string(), path.to_string());
    let queue = match state.open.get_mut(&key) {
      Some(queue) => queue,
      // Of a resolver that was given up, or not from the daemon.
      None if !state.making.contains_key(owner) => return,
      None if state.early.len() >= MAX_EARLY && !state.early.contains_key(&key) => {
        log::warn!("[ore] More than {MAX_EARLY} early answers of Avahi; one is lost");
        return;
      }
      None => &mut state.early.entry(key).or_insert_with(queue).0,
    };
    if queue.as_ref().is_some_and(|sender| sender.try_send(signal).is_err()) {
      *queue = None;
    }
  }
}

fn queue<T>() -> (Queue<T>, Receiver<T>) {
  let (sender, receiver) = channel(ROUTE_QUEUE);
  (Some(sender), receiver)
}

/// A resolver that is being made. While there is one, its daemon's signals of
/// unknown paths are kept.
pub(crate) struct Making<T> {
  routes: Arc<Routes<T>>,
  owner: String,
}

impl<T> Making<T> {
  /// The resolver is made and has this path: its route, which starts with
  /// the signals that came before this.
  pub fn claim(self, path: &str) -> Route<T> {
    let key = (self.owner.clone(), path.to_string());
    let mut state = self.routes.state();
    let (sender, signals) = state.early.remove(&key).unwrap_or_else(queue);
    state.open.insert(key.clone(), sender);
    drop(state);
    Route { routes: self.routes.clone(), key, signals }
  }
}

impl<T> Drop for Making<T> {
  fn drop(&mut self) {
    let mut state = self.routes.state();
    let left = state.making.get(&self.owner).map_or(0, |count| count - 1);
    if left > 0 {
      state.making.insert(self.owner.clone(), left);
    } else {
      state.making.remove(&self.owner);
      state.early.retain(|(owner, _), _| *owner != self.owner);
    }
  }
}

/// The signals of one resolver, in order. Closed when dropped.
pub(crate) struct Route<T> {
  routes: Arc<Routes<T>>,
  key: Key,
  signals: Receiver<T>,
}

impl<T> Route<T> {
  /// The next signal. None when more came than `ROUTE_QUEUE`: the rest is
  /// lost, and only a new resolver tells what is true now. It waits for ever
  /// once the connection is gone: the browse that owns the task ends it.
  pub async fn next(&mut self) -> Option<T> {
    self.signals.recv().await
  }
}

impl<T> Drop for Route<T> {
  fn drop(&mut self) {
    self.routes.state().open.remove(&self.key);
  }
}

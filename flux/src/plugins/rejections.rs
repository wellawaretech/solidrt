// Unhandled promise rejections, reported as HTML reports them ("notify about
// rejected promises"): QuickJS's rejection tracker records a promise that
// rejects with no handler, and forgets it again when a handler is attached
// before the next microtask checkpoint; at the checkpoint (the job queue
// dry, `engine::checkpoint`) each promise still recorded fires a cancelable
// `unhandledrejection` on the global, in the order of rejection, and the
// ones no listener cancelled go to the log and the host's `on_uncaught`
// hook. A reported promise that gets a handler later fires
// `rejectionhandled` at the next checkpoint.
//
// The log holds each promise and its reason until the flush, so a promise
// cannot be collected and its address reused while it waits (the identity
// key stays sound), and the reason is formatted only when it is reported.
// The reported promises are held weakly, in a JS WeakSet, as HTML's
// "outstanding rejected promises weak set".

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rquickjs::function::{Constructor, This};
use rquickjs::{AsyncRuntime, Ctx, Function, JsLifetime, Object, Value};

use crate::logger::{format_thrown, report_error};
use crate::standards_plugins::event_target;

/// Set when the log holds work for a flush (a rejection, or a reported
/// promise that got a handler): what the engine loop reads to take a
/// checkpoint while other work stands. Cleared by the flush.
#[derive(Clone, Default)]
pub(crate) struct RejectionsPending(Arc<AtomicBool>);

impl RejectionsPending {
  pub(crate) fn is_set(&self) -> bool {
    self.0.load(Ordering::Acquire)
  }

  fn set(&self) {
    self.0.store(true, Ordering::Release);
  }

  fn clear(&self) {
    self.0.store(false, Ordering::Release);
  }
}

/// A stable identity for a JS value across tracker calls. `Value`'s `Hash`
/// keys on tag plus pointer bits, so the same promise object hashes the same
/// on its reject and its later handle. Sound for a promise the log holds:
/// its address cannot be reused while it is held.
fn value_identity(value: &Value<'_>) -> u64 {
  let mut hasher = std::collections::hash_map::DefaultHasher::new();
  value.hash(&mut hasher);
  hasher.finish()
}

struct Entry<'js> {
  promise: Value<'js>,
  reason: Value<'js>,
}

/// The log, in context userdata.
#[derive(Clone)]
pub(crate) struct RejectionLog<'js>(Rc<LogInner<'js>>);

// SAFETY: the log holds values of its own context only, and lives in that
// context's userdata, dropped with it.
unsafe impl<'js> JsLifetime<'js> for RejectionLog<'js> {
  type Changed<'to> = RejectionLog<'to>;
}

struct LogInner<'js> {
  next_seq: Cell<u64>,
  /// The rejected promises not handled yet, by order of rejection.
  entries: RefCell<BTreeMap<u64, Entry<'js>>>,
  /// The sequence number of each promise in `entries`, by its identity.
  index: RefCell<HashMap<u64, u64>>,
  /// Reported promises that got a handler since the last flush.
  handled: RefCell<Vec<Entry<'js>>>,
  /// The reported promises, held weakly (a WeakSet), and its methods as
  /// they were before app code ran.
  reported: Object<'js>,
  has: Function<'js>,
  add: Function<'js>,
  delete: Function<'js>,
  pending: RejectionsPending,
}

impl<'js> LogInner<'js> {
  fn rejected(&self, promise: Value<'js>, reason: Value<'js>) {
    let seq = self.next_seq.get();
    self.next_seq.set(seq + 1);
    let key = value_identity(&promise);
    if let Some(old) = self.index.borrow_mut().insert(key, seq) {
      self.entries.borrow_mut().remove(&old);
    }
    self.entries.borrow_mut().insert(seq, Entry { promise, reason });
    self.pending.set();
  }

  fn handled(&self, promise: Value<'js>, reason: Value<'js>) {
    let key = value_identity(&promise);
    if let Some(seq) = self.index.borrow_mut().remove(&key) {
      self.entries.borrow_mut().remove(&seq);
      return;
    }
    let reported = self.has.call::<_, bool>((This(self.reported.clone()), promise.clone())).unwrap_or(false);
    if reported {
      let _ = self.delete.call::<_, bool>((This(self.reported.clone()), promise.clone()));
      self.handled.borrow_mut().push(Entry { promise, reason });
      self.pending.set();
    }
  }

  /// The oldest unhandled rejection from before `limit`, taken out.
  fn take_first(&self, limit: u64) -> Option<Entry<'js>> {
    let mut entries = self.entries.borrow_mut();
    let (&seq, _) = entries.first_key_value().filter(|(&seq, _)| seq < limit)?;
    let entry = entries.remove(&seq)?;
    self.index.borrow_mut().remove(&value_identity(&entry.promise));
    Some(entry)
  }
}

/// Make the log, in context userdata, first thing in a new context: the
/// tracker records nothing before it exists. Returns the flag the engine
/// loop reads.
pub(crate) fn store(ctx: &Ctx<'_>) -> RejectionsPending {
  let pending = RejectionsPending::default();
  let class: Constructor = ctx.globals().get("WeakSet").expect("the engine has WeakSet");
  let reported: Object = class.construct(()).expect("a WeakSet");
  let prototype: Object = class.get("prototype").expect("WeakSet.prototype");
  let method = |name: &str| -> Function { prototype.get(name).expect("a WeakSet method") };
  let log = RejectionLog(Rc::new(LogInner {
    next_seq: Cell::new(0),
    entries: RefCell::default(),
    index: RefCell::default(),
    handled: RefCell::default(),
    has: method("has"),
    add: method("add"),
    delete: method("delete"),
    reported,
    pending: pending.clone(),
  }));
  ctx.store_userdata(log).expect("store the rejection log");
  pending
}

fn log<'js>(ctx: &Ctx<'js>) -> Option<Rc<LogInner<'js>>> {
  ctx.userdata::<RejectionLog>().map(|log| log.0.clone())
}

/// Install QuickJS's rejection tracker on the runtime. Without it QuickJS
/// drops an unhandled rejection silently. It cannot report on the spot:
/// QuickJS calls it the instant a promise rejects with no handler, then
/// again when a handler is attached (`Promise.reject(e).catch(f)` does
/// both), so it records, and the checkpoint reports what is left.
pub(crate) async fn install(runtime: &AsyncRuntime) {
  runtime
    .set_host_promise_rejection_tracker(Some(Box::new(
      |ctx: Ctx<'_>, promise: Value<'_>, reason: Value<'_>, is_handled: bool| {
        let Some(log) = log(&ctx) else { return };
        match is_handled {
          true => log.handled(promise, reason),
          false => log.rejected(promise, reason),
        }
      },
    )))
    .await;
}

/// The checkpoint's report: `rejectionhandled` for each reported promise
/// that got a handler, then, in the order of rejection, `unhandledrejection`
/// for each rejection still unhandled, reported to the log and the host's
/// hook unless a listener cancelled it. Only what was recorded before the
/// flush began: a listener's own rejection waits for the next checkpoint.
/// No borrow of the log is held while a listener runs. True when it fired
/// an event: a listener may have queued work.
pub(crate) fn flush(ctx: &Ctx<'_>) -> bool {
  let Some(log) = log(ctx) else { return false };
  log.pending.clear();
  let mut fired = false;
  let handled = std::mem::take(&mut *log.handled.borrow_mut());
  for entry in handled {
    fired = true;
    event_target::dispatch_rejection_handled(ctx, &entry.promise, &entry.reason);
  }
  let limit = log.next_seq.get();
  while let Some(entry) = log.take_first(limit) {
    fired = true;
    let cancelled = event_target::dispatch_rejection(ctx, &entry.promise, &entry.reason);
    let _ = log.add.call::<_, Value>((This(log.reported.clone()), entry.promise.clone()));
    if !cancelled {
      report_error(ctx, &format!("Uncaught (in promise) {}", format_thrown(ctx, &entry.reason)));
    }
  }
  fired
}

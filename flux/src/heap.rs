//! The engine's heap: how large it is, when its cycles are collected, and
//! what every collection did.
//!
//! QuickJS frees by reference count, and collects cycles in one pass over the
//! whole heap, on the JS thread. Left to itself it does that inside whatever
//! allocation passes its threshold, one and a half times the heap after the
//! last collection: in the middle of a frame, and many times while an app
//! starts. An engine with a `headroom` (`FluxEngineBuilder::heap_headroom`)
//! leaves the moment to its host instead. The host asks `grown` between two
//! pieces of work and calls `collect` at a good one; the engine's threshold
//! stays behind it as the last resort (`threshold`). An engine without one
//! (an isolate, a headless script) keeps the engine's rule.
//!
//! The engine reports no collection of its own. A marker says that one
//! happened (`arm`): an unreachable cycle, which only a collection frees.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use rquickjs::allocator::{Allocator, RustAllocator};
use rquickjs::{Ctx, Function, JsLifetime};

/// Where the engine's own threshold stands above the heap after the last
/// collection, in headrooms. The host collects at one, between two pieces of
/// work; this catches a single long one, and an app that runs without frames.
const LAST_RESORT_HEADROOMS: usize = 2;

/// The engine's own rule: it collects when the heap has grown by this part of
/// its size after the last collection (`js_trigger_gc`, quickjs.c).
const ENGINE_GROWTH_DIVISOR: usize = 2;

const MS_PER_SECOND: f64 = 1000.0;

/// Bytes the engine holds from its allocator, kept by `CountingAllocator`.
/// The engine takes small blocks from arenas, so a collection gives back the
/// arenas it emptied, a little less than it freed.
#[derive(Clone, Default)]
struct Live(Rc<Cell<usize>>);

impl Live {
  fn add(&self, block: *mut u8) {
    if !block.is_null() {
      // Safety: the block is RustAllocator's, just allocated.
      self.0.set(self.0.get() + unsafe { RustAllocator::usable_size(block) });
    }
  }
}

/// rquickjs's allocator over the global one, counting what is live. The
/// engine's own count is behind a walk of the whole heap.
struct CountingAllocator(Live);

// Safety: every block is RustAllocator's, and every call is forwarded to it
// as it came.
unsafe impl Allocator for CountingAllocator {
  fn alloc(&mut self, size: usize) -> *mut u8 {
    let block = RustAllocator.alloc(size);
    self.0.add(block);
    block
  }

  fn calloc(&mut self, count: usize, size: usize) -> *mut u8 {
    let block = RustAllocator.calloc(count, size);
    self.0.add(block);
    block
  }

  unsafe fn dealloc(&mut self, ptr: *mut u8) {
    self.0 .0.set(self.0 .0.get() - RustAllocator::usable_size(ptr));
    RustAllocator.dealloc(ptr);
  }

  unsafe fn realloc(&mut self, ptr: *mut u8, new_size: usize) -> *mut u8 {
    let old = RustAllocator::usable_size(ptr);
    let block = RustAllocator.realloc(ptr, new_size);
    // A refused realloc leaves the old block as it was.
    if !block.is_null() {
      self.0 .0.set(self.0 .0.get() - old);
      self.0.add(block);
    }
    block
  }

  unsafe fn usable_size(ptr: *mut u8) -> usize {
    RustAllocator::usable_size(ptr)
  }
}

/// Why a collection ran.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CollectionCause {
  /// The host found the app at rest.
  Rest,
  /// The heap grew by the headroom, and the host collected between two
  /// pieces of work.
  Headroom,
  /// The app asked (`collectGarbage` of flux:process).
  App,
  /// The engine passed its own threshold, inside an allocation.
  Engine,
}

impl CollectionCause {
  /// The word JS reads.
  pub fn name(self) -> &'static str {
    match self {
      CollectionCause::Rest => "rest",
      CollectionCause::Headroom => "headroom",
      CollectionCause::App => "app",
      CollectionCause::Engine => "engine",
    }
  }
}

/// One collection.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Collection {
  pub cause: CollectionCause,
  /// What it took and what it gave back; None for the engine's own, which
  /// says neither.
  pub measured: Option<Measured>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Measured {
  pub ms: f64,
  pub freed_bytes: usize,
}

/// The heap now, and its collections since the engine started. Of the
/// engine's own collections, several within one piece of work count as one,
/// and their time is not in the sums.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct HeapStats {
  pub used_bytes: usize,
  pub collections: u32,
  pub total_ms: f64,
  pub max_ms: f64,
  pub last: Option<Collection>,
}

/// One engine's heap: the handle its loop and its context share.
#[derive(Clone, JsLifetime)]
pub(crate) struct Heap(#[qjs(skip_trace)] Rc<Inner>);

struct Inner {
  live: Live,
  /// The live bytes the last collection left; 0 before the first.
  after: Cell<usize>,
  /// None keeps the engine's rule.
  headroom: Cell<Option<usize>>,
  /// The threshold the engine's loop still has to set: the runtime's lock is
  /// held while JS runs, so nothing inside a context can.
  pending_threshold: Cell<Option<usize>>,
  /// Set by the marker's end: a collection ran.
  marker_freed: Rc<Cell<bool>>,
  stats: RefCell<HeapStats>,
}

/// Sets its flag when it is dropped, with the marker that owns it.
struct Marker(Rc<Cell<bool>>);

impl Drop for Marker {
  fn drop(&mut self) {
    self.0.set(true);
  }
}

impl Heap {
  /// The heap of a runtime about to be made, and its allocator.
  pub(crate) fn new(headroom: Option<usize>) -> (Self, impl Allocator + 'static) {
    let live = Live::default();
    let heap = Heap(Rc::new(Inner {
      live: live.clone(),
      after: Cell::new(0),
      headroom: Cell::new(headroom),
      pending_threshold: Cell::new(None),
      // Nothing is armed yet, and nothing was collected.
      marker_freed: Rc::new(Cell::new(false)),
      stats: RefCell::new(HeapStats::default()),
    }));
    if headroom.is_some() {
      heap.move_threshold();
    }
    (heap, CountingAllocator(live))
  }

  /// This context's heap.
  pub(crate) fn of(ctx: &Ctx<'_>) -> Self {
    ctx.userdata::<Heap>().expect("heap userdata").clone()
  }

  /// Store the handle in the context, and lay the first marker.
  pub(crate) fn install(&self, ctx: &Ctx<'_>) {
    ctx.store_userdata(self.clone()).expect("store the heap");
    self.arm(ctx);
  }

  /// The threshold the engine's loop has to set now, once.
  pub(crate) fn take_threshold(&self) -> Option<usize> {
    self.0.pending_threshold.take()
  }

  /// Bytes the heap has grown since the last collection.
  fn grown(&self) -> usize {
    self.0.live.0.get().saturating_sub(self.0.after.get())
  }

  fn move_threshold(&self) {
    let after = self.0.after.get();
    let growth = match self.0.headroom.get() {
      Some(headroom) => headroom.saturating_mul(LAST_RESORT_HEADROOMS),
      None => after / ENGINE_GROWTH_DIVISOR,
    };
    self.0.pending_threshold.set(Some(after.saturating_add(growth)));
  }

  fn set_headroom(&self, headroom: usize) {
    if self.0.headroom.get().is_some_and(|now| now != headroom) {
      self.0.headroom.set(Some(headroom));
      self.move_threshold();
    }
  }

  fn collect(&self, ctx: &Ctx<'_>, cause: CollectionCause) -> Collection {
    // One the engine ran before this has its own place in the counts.
    self.look(ctx);
    let before = self.0.live.0.get();
    let start = Instant::now();
    ctx.run_gc();
    let ms = start.elapsed().as_secs_f64() * MS_PER_SECOND;
    let after = self.0.live.0.get();
    self.0.after.set(after);
    self.move_threshold();
    let collection = Collection { cause, measured: Some(Measured { ms, freed_bytes: before.saturating_sub(after) }) };
    self.count(collection);
    // It took the marker too.
    self.arm(ctx);
    collection
  }

  /// Whether the engine collected since the last look.
  pub(crate) fn collected(&self) -> bool {
    self.0.marker_freed.get()
  }

  /// Count a collection of the engine's since the last look. The engine's
  /// loop looks after each piece of work, and every read of the counts does.
  pub(crate) fn look(&self, ctx: &Ctx<'_>) {
    if !self.collected() {
      return;
    }
    self.0.after.set(self.0.live.0.get());
    // The engine has set its threshold by its own rule. A headroom goes over
    // it again.
    if self.0.headroom.get().is_some() {
      self.move_threshold();
    }
    self.count(Collection { cause: CollectionCause::Engine, measured: None });
    self.arm(ctx);
  }

  fn count(&self, collection: Collection) {
    let mut stats = self.0.stats.borrow_mut();
    stats.collections += 1;
    if let Some(measured) = collection.measured {
      stats.total_ms += measured.ms;
      stats.max_ms = stats.max_ms.max(measured.ms);
    }
    stats.last = Some(collection);
  }

  /// Lay a marker: a function that holds itself, and nothing else holds it.
  /// Where the heap is at its memory limit it cannot be made; the flag then
  /// stays clear, and the engine's collections go uncounted until the next
  /// `collect`.
  fn arm(&self, ctx: &Ctx<'_>) {
    self.0.marker_freed.set(false);
    let marker = Marker(self.0.marker_freed.clone());
    let laid = Function::new(ctx.clone(), move || {
      let _held = &marker;
    })
    .and_then(|f| f.set("self", f.clone()));
    if laid.is_err() {
      ctx.catch();
      self.0.marker_freed.set(false);
    }
  }

  fn stats(&self, ctx: &Ctx<'_>) -> HeapStats {
    self.look(ctx);
    HeapStats { used_bytes: self.0.live.0.get(), ..*self.0.stats.borrow() }
  }
}

/// Collect this engine's cycles now, for `cause`.
pub fn collect(ctx: &Ctx<'_>, cause: CollectionCause) -> Collection {
  Heap::of(ctx).collect(ctx, cause)
}

/// Bytes this engine's heap has grown since its last collection, the engine's
/// own included.
pub fn grown(ctx: &Ctx<'_>) -> usize {
  let heap = Heap::of(ctx);
  heap.look(ctx);
  heap.grown()
}

/// How far the heap may grow before the host collects (see
/// `FluxEngineBuilder::heap_headroom`); usize::MAX for no bound. An engine
/// that was built without one keeps its own rule.
pub fn set_headroom(ctx: &Ctx<'_>, headroom: usize) {
  Heap::of(ctx).set_headroom(headroom);
}

/// The heap now and its collections so far.
pub fn stats(ctx: &Ctx<'_>) -> HeapStats {
  Heap::of(ctx).stats(ctx)
}

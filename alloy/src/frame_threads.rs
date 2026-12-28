//! Where the frame threads run: the placement of `sol-ui` and `sol-raster`,
//! chosen by the embedder (`place_frame_threads`) and carried out here for
//! both at once.
//!
//! On a CPU with fast and slow cores the scheduler places a thread by its
//! average load. A frame thread's is low (a burst, then a wait for the
//! vsync), so it runs on the slow cores and its bursts take twice as long:
//! a list fling measured 38 to 51 frames per second so, and 56 to 59 with
//! both threads on the fast cores
//! (okf/done/frame-thread-on-fast-cores.md).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use ore::threads::{Cores, ThreadRef};

/// Where the frame threads run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FramePlacement {
  /// Where the OS puts them: all cores.
  Os,
  /// On the fast cores of the CPU only.
  FastCores,
}

/// How old a placement on the fast cores may be when a frame is about to be
/// built before it is made again. The OS takes it away without a word:
/// Android rewrites the affinity of every thread when the app changes its
/// scheduling group (to the background and back, a dialog over it). It
/// bounds how long a motion can run unplaced after such a change; each
/// renewal is one system call per thread.
pub(crate) const REPLACE_INTERVAL: Duration = Duration::from_millis(500);

/// Which frame thread. A process has one of each at a time; on Android it
/// can have several after each other, as a new launch of the activity starts
/// both again in the process the last one left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
  Ui,
  Raster,
}

/// The frame threads and where they run. `place` is
/// `ore::threads::ThreadRef::place`; the tests put a recorder in its place.
pub(crate) struct FrameThreads {
  /// By `Role`: a thread takes the slot of the one before it.
  threads: [Option<ThreadRef>; 2],
  /// The embedder's choice.
  placement: FramePlacement,
  /// What it came to when the threads were last placed.
  outcome: FramePlacement,
  /// The outcome the embedder last heard (`set`, `renew`).
  told: FramePlacement,
  /// When every thread was last placed; None makes the next `renew` due.
  placed_at: Option<Instant>,
  place: fn(ThreadRef, Cores) -> bool,
}

impl FrameThreads {
  pub(crate) const fn new(place: fn(ThreadRef, Cores) -> bool) -> Self {
    FrameThreads {
      threads: [None; 2],
      placement: FramePlacement::Os,
      outcome: FramePlacement::Os,
      told: FramePlacement::Os,
      placed_at: None,
      place,
    }
  }

  /// `thread` has the role from now on, in the placement in force.
  pub(crate) fn register(&mut self, role: Role, thread: ThreadRef, now: Instant) {
    self.threads[role as usize] = Some(thread);
    if self.placement == FramePlacement::FastCores {
      self.apply(now);
    }
  }

  /// `thread` ends: the OS may give its id to any other thread. A slot
  /// another thread took since is that one's.
  pub(crate) fn remove(&mut self, role: Role, thread: ThreadRef) {
    let slot = &mut self.threads[role as usize];
    if *slot == Some(thread) {
      *slot = None;
    }
  }

  /// Place every thread, those registered later included. The outcome:
  /// `Os` when the machine has no fast cores to give or refused them.
  pub(crate) fn set(&mut self, placement: FramePlacement, now: Instant) -> FramePlacement {
    self.placement = placement;
    self.apply(now);
    self.told = self.outcome;
    self.outcome
  }

  /// Make the placement again when it is `REPLACE_INTERVAL` old, or at once
  /// when the OS refused the last one. Whether the outcome is another than
  /// the embedder last heard.
  pub(crate) fn renew(&mut self, now: Instant) -> bool {
    let due = self.placed_at.is_none_or(|at| now.saturating_duration_since(at) >= REPLACE_INTERVAL);
    if self.placement == FramePlacement::FastCores && due {
      self.apply(now);
    }
    let news = self.outcome != self.told;
    self.told = self.outcome;
    news
  }

  pub(crate) fn outcome(&self) -> FramePlacement {
    self.outcome
  }

  fn apply(&mut self, now: Instant) {
    let cores = match self.placement {
      FramePlacement::Os => Cores::All,
      FramePlacement::FastCores => Cores::Fast,
    };
    let (mut threads, mut placed) = (0, 0);
    for &thread in self.threads.iter().flatten() {
      threads += 1;
      placed += usize::from((self.place)(thread, cores));
    }
    let all_placed = threads > 0 && placed == threads;
    self.placed_at = all_placed.then_some(now);
    self.outcome = if all_placed { self.placement } else { FramePlacement::Os };
  }
}

// One record per process, like the raster thread it places (threads.rs).
static FRAME_THREADS: Mutex<FrameThreads> = Mutex::new(FrameThreads::new(ThreadRef::place));

fn with<T>(act: impl FnOnce(&mut FrameThreads) -> T) -> T {
  act(&mut FRAME_THREADS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

/// The calling thread's time as a frame thread; it ends with the drop.
pub(crate) struct Registration {
  role: Role,
  thread: ThreadRef,
}

impl Drop for Registration {
  fn drop(&mut self) {
    with(|threads| threads.remove(self.role, self.thread));
  }
}

/// The calling thread is the frame thread `role` until the answer drops.
#[must_use]
pub(crate) fn register(role: Role) -> Registration {
  let thread = ThreadRef::current();
  with(|threads| threads.register(role, thread, Instant::now()));
  Registration { role, thread }
}

/// Frames flow: see `REPLACE_INTERVAL`. Whether `frame_placement` changed
/// since the embedder last heard.
pub(crate) fn renew() -> bool {
  with(|threads| threads.renew(Instant::now()))
}

/// Run the frame threads at `placement` from now on; `Os` until the embedder
/// says otherwise. The answer is where they run: `Os` too on a machine
/// without fast cores to give (a CPU of one kind of core, a kernel that does
/// not say, and every platform but Android and Linux) and while the OS
/// refuses them; `AlloyEvent::FramePlacement` says when that changes.
pub fn place_frame_threads(placement: FramePlacement) -> FramePlacement {
  with(|threads| threads.set(placement, Instant::now()))
}

/// Where the frame threads run: what the last placement came to, a call of
/// `place_frame_threads`, a renewal or a thread that started since. The OS can
/// have moved them after it; the next renewal finds out.
pub fn frame_placement() -> FramePlacement {
  with(|threads| threads.outcome())
}

//! When the runtime collects the app's garbage (okf/design/frame-timing.md,
//! D13): flux says how far the heap grew and runs the collection, and this
//! chooses the moment, by the app's garbage-collection policy (policy.rs).
//!
//! A collection is one pause of the JS thread that no one can split, longer
//! than a frame on a slow device. So it waits for the app to rest. An app
//! that never rests pays for one between two frames when its heap grew by the
//! headroom.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use alloy::AlloyEvent;
use flux::heap::CollectionCause;
use flux::rquickjs::{Ctx, JsLifetime};
use ore::input::PointerType;

use crate::policy::GarbageCollection;

/// How long no frame is produced or asked for, and nothing is pressed, before
/// the app counts as at rest. Longer than the time between two frames of a slow
/// animation, and than a finger needs to come back for the next fling's down
/// once the last one stopped; short enough to fall between two actions.
pub(crate) const REST: Duration = Duration::from_millis(200);

/// The growth a collection at rest is worth, in bytes: about one fling of a
/// long list. Below it the pass over the live heap costs battery for little.
const REST_GROWTH: usize = 2 * 1024 * 1024;

/// The fingers and buttons that are down. A pointer whose up was lost stays in
/// here until its next one; the headroom bounds the heap meanwhile.
#[derive(Default)]
pub(crate) struct Pressed(HashSet<(PointerType, u64, u8)>);

impl Pressed {
  pub(crate) fn note(&mut self, event: &AlloyEvent) {
    match event {
      AlloyEvent::PointerDown { pointer_id, pointer_type, button, .. } => {
        self.0.insert((*pointer_type, *pointer_id, *button));
      }
      AlloyEvent::PointerUp { pointer_id, pointer_type, button, .. } => {
        self.0.remove(&(*pointer_type, *pointer_id, *button));
      }
      AlloyEvent::PointerCancel { pointer_id, pointer_type, .. } => {
        self.0.retain(|(kind, id, _)| (kind, id) != (pointer_type, pointer_id));
      }
      _ => {}
    }
  }

  pub(crate) fn any(&self) -> bool {
    !self.0.is_empty()
  }
}

/// What the schedule reads of the app after a frame's work.
#[derive(Clone, Copy)]
pub(crate) struct Activity {
  /// The signal had work (a frame was produced, a pointer moved), another
  /// frame is demanded, or a finger or a button is down.
  pub busy: bool,
  /// Bytes the heap grew since the last collection.
  pub grown: usize,
  /// The clock is a display's. A stepped run is never at rest: when it would
  /// collect depends on the wall, and its frames must not.
  pub live: bool,
}

/// The schedule of one engine: it remembers when the app was last busy.
pub(crate) struct CollectionSchedule {
  busy_at: Instant,
}

impl CollectionSchedule {
  /// For an engine that starts now, which is work.
  pub(crate) fn new(now: Instant) -> Self {
    Self { busy_at: now }
  }

  /// Asked after each frame signal's work (idle ticks too, so an app at rest
  /// is still asked): why to collect now, or None.
  pub(crate) fn due(&mut self, now: Instant, app: Activity, policy: GarbageCollection) -> Option<CollectionCause> {
    if app.busy {
      self.busy_at = now;
    }
    let resting = app.live && !app.busy && now.duration_since(self.busy_at) >= REST;
    if policy.at_rest && resting && app.grown >= REST_GROWTH {
      return Some(CollectionCause::Rest);
    }
    policy.headroom.filter(|&headroom| app.grown > headroom).map(|_| CollectionCause::Headroom)
  }
}

/// The engine's schedule, in its context: a reload starts a new one.
#[derive(Clone, JsLifetime)]
struct EngineSchedule(#[qjs(skip_trace)] Rc<RefCell<CollectionSchedule>>);

/// Start the schedule of an engine that is being built.
pub(crate) fn install(ctx: &Ctx<'_>) {
  let schedule = EngineSchedule(Rc::new(RefCell::new(CollectionSchedule::new(Instant::now()))));
  ctx.store_userdata(schedule).expect("store the collection schedule");
}

/// Collect the engine's garbage if now is the moment. Called at the end of a
/// frame signal's work, when its frame is on its way.
pub(crate) fn run(ctx: &Ctx<'_>, busy: bool, live: bool, policy: GarbageCollection) {
  let app = Activity { busy: busy || flux::gui::frame::demanded(ctx), grown: flux::heap::grown(ctx), live };
  let schedule = ctx.userdata::<EngineSchedule>().expect("collection schedule userdata").clone();
  let due = schedule.0.borrow_mut().due(Instant::now(), app, policy);
  if let Some(cause) = due {
    flux::heap::collect(ctx, cause);
  }
}

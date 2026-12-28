use std::cell::RefCell;
use std::rc::Rc;

use alloy::rendertree::{PointerRouter, RoutedCoalesced, RoutedKind, RoutedPointer};
use alloy::AlloyCommand;
use ore::cursor::Cursor;
use ore::input::Modifiers;
use rquickjs::{Array, Ctx, Function, JsLifetime, Object};

use crate::emit_event;
use crate::plugins::marshal::{define_element, define_field, or_null};

pub use alloy::rendertree::{InputEvent, PointerKey};

// The router holds per-pointer paths whose node ids belong to this engine's
// tree. It lives as ctx userdata so its lifetime is the engine's: a reload
// builds a fresh engine (and tree), and the old paths (whose node ids would
// dangle) die with it.
#[derive(Clone, JsLifetime)]
struct EngineState(#[qjs(skip_trace)] Rc<RefCell<PointerRouter>>);

/// Store a fresh pointer router in userdata, before any dispatch.
pub fn store_state(ctx: &Ctx<'_>) {
  ctx.store_userdata(EngineState(Rc::new(RefCell::new(PointerRouter::default())))).expect("store input state");
}

// One routed delivery as the JS pointer event object. `targets`, `localX/Y`
// and `parentX/Y` are index-parallel (the router guarantees it), null where
// the target's frame has no point under the pointer; JS collapses them to
// per-handler scalars during the dispatch walk. `time_stamp_ms` is
// the event's `timeStamp` and `predicted` its `predicted` (see `dispatch`),
// which only a move can be: the enter and leave a predicted move causes are
// real crossings of where the pointer is shown. A move that stands for more
// positions than its own has `coalesced`, a function that lists them for one
// target (`coalesced_list`); core builds getCoalescedEvents on it.
fn build_pointer_obj<'js>(ctx: &Ctx<'js>, ev: RoutedPointer, time_stamp_ms: f64, predicted: bool) -> Object<'js> {
  let obj = Object::new(ctx.clone()).expect("pointer obj");
  define_field(&obj, "timeStamp", time_stamp_ms).expect("set timeStamp");
  define_field(&obj, "predicted", predicted && matches!(ev.kind, RoutedKind::Move { .. })).expect("set predicted");
  let targets = Array::new(ctx.clone()).expect("targets array");
  let local_xs = Array::new(ctx.clone()).expect("localX array");
  let local_ys = Array::new(ctx.clone()).expect("localY array");
  let parent_xs = Array::new(ctx.clone()).expect("parentX array");
  let parent_ys = Array::new(ctx.clone()).expect("parentY array");
  for (i, (&id, (local, parent))) in ev.targets.iter().zip(ev.locals.iter().zip(&ev.parents)).enumerate() {
    define_element(&targets, i, id).expect("set target");
    let coordinate = |value: Option<f32>| or_null(ctx, value).expect("a coordinate or null");
    define_element(&local_xs, i, coordinate(local.map(|p| p.x))).expect("set localX");
    define_element(&local_ys, i, coordinate(local.map(|p| p.y))).expect("set localY");
    define_element(&parent_xs, i, coordinate(parent.map(|p| p.x))).expect("set parentX");
    define_element(&parent_ys, i, coordinate(parent.map(|p| p.y))).expect("set parentY");
  }
  define_field(&obj, "targets", targets).expect("set targets");
  define_field(&obj, "localX", local_xs).expect("set localX");
  define_field(&obj, "localY", local_ys).expect("set localY");
  define_field(&obj, "parentX", parent_xs).expect("set parentX");
  define_field(&obj, "parentY", parent_ys).expect("set parentY");
  define_field(&obj, "target", ev.target).expect("set target");
  define_field(&obj, "pointerId", ev.pointer_id).expect("set pointerId");
  define_field(&obj, "pointerType", ev.pointer_type.as_str()).expect("set pointerType");
  define_field(&obj, "clientX", ev.position.x).expect("set clientX");
  define_field(&obj, "clientY", ev.position.y).expect("set clientY");
  define_field(&obj, "shiftKey", ev.modifiers.shift).expect("set shiftKey");
  define_field(&obj, "ctrlKey", ev.modifiers.ctrl).expect("set ctrlKey");
  define_field(&obj, "altKey", ev.modifiers.alt).expect("set altKey");
  define_field(&obj, "metaKey", ev.modifiers.meta).expect("set metaKey");
  // movementX/movementY are always present (stable shape); non-move kinds
  // report 0, matching browser practice.
  let (dx, dy) = match ev.kind {
    RoutedKind::Move { dx, dy } => (dx, dy),
    _ => (0.0, 0.0),
  };
  define_field(&obj, "movementX", dx).expect("set movementX");
  define_field(&obj, "movementY", dy).expect("set movementY");
  match ev.kind {
    RoutedKind::Down { button } | RoutedKind::Up { button } => {
      define_field(&obj, "button", button).expect("set button")
    }
    RoutedKind::Wheel { delta_x, delta_y } => {
      define_field(&obj, "deltaX", delta_x).expect("set deltaX");
      define_field(&obj, "deltaY", delta_y).expect("set deltaY");
    }
    _ => {}
  }
  if !ev.coalesced.is_empty() {
    let positions = ev.coalesced;
    let list = Function::new(ctx.clone(), move |ctx: Ctx<'js>, index: usize| coalesced_list(&ctx, &positions, index));
    define_field(&obj, "coalesced", list.expect("coalesced function")).expect("set coalesced");
  }
  obj
}

// The coalesced positions of a move for the target at `index` of its path,
// oldest first: the fields of the event that differ per position.
fn coalesced_list<'js>(ctx: &Ctx<'js>, positions: &[RoutedCoalesced], index: usize) -> rquickjs::Result<Array<'js>> {
  let list = Array::new(ctx.clone())?;
  for (i, RoutedCoalesced { position, locals, parents }) in positions.iter().enumerate() {
    let local = locals.get(index).copied().flatten();
    let parent = parents.get(index).copied().flatten();
    let obj = Object::new(ctx.clone())?;
    define_field(&obj, "timeStamp", position.time_stamp_ms)?;
    define_field(&obj, "clientX", position.x)?;
    define_field(&obj, "clientY", position.y)?;
    define_field(&obj, "localX", or_null(ctx, local.map(|p| p.x))?)?;
    define_field(&obj, "localY", or_null(ctx, local.map(|p| p.y))?)?;
    define_field(&obj, "parentX", or_null(ctx, parent.map(|p| p.x))?)?;
    define_field(&obj, "parentY", or_null(ctx, parent.map(|p| p.y))?)?;
    define_field(&obj, "movementX", position.dx)?;
    define_field(&obj, "movementY", position.dy)?;
    define_element(&list, i, obj)?;
  }
  Ok(list)
}

fn emit_routed(ctx: &Ctx<'_>, events: Vec<RoutedPointer>, time_stamp_ms: f64, predicted: bool) {
  for ev in events {
    let name = match ev.kind {
      RoutedKind::Move { .. } => "pointerMove",
      RoutedKind::Down { .. } => "pointerDown",
      RoutedKind::Up { .. } => "pointerUp",
      RoutedKind::Cancel => "pointerCancel",
      RoutedKind::Enter => "pointerEnter",
      RoutedKind::Leave => "pointerLeave",
      RoutedKind::Wheel { .. } => "wheel",
    };
    let obj = build_pointer_obj(ctx, ev, time_stamp_ms, predicted);
    emit_event(ctx, name, obj);
  }
}

/// Route one pointer event against the current tree (last computed layout)
/// and emit the matching JS pointer events. Runs when the event arrives, not
/// per frame, so input keeps working when no frame is being produced.
/// Handlers that mutate state request the next frame through their ffi calls.
/// `time_stamp_ms` becomes the `timeStamp` of every event emitted: the
/// runner's input time in milliseconds, which it owns (when the input
/// happened; for a move, the time of the position it carries). `predicted`
/// marks a move whose position the pointer was never reported at (the
/// runner's resampler bridging a late delivery); false for everything else.
pub fn dispatch(ctx: &Ctx<'_>, event: InputEvent, time_stamp_ms: f64, predicted: bool) {
  let tree = ctx.userdata::<super::tree::SharedRenderTree>().expect("render tree userdata");
  let state = ctx.userdata::<EngineState>().expect("input state userdata");
  // Routing resolves fully (tree and router borrows released) before any
  // handler runs: handlers mutate the tree through their own ffi calls.
  let (events, cursor) = {
    let mut router = state.0.borrow_mut();
    let events = router.dispatch(&tree.0.borrow(), event);
    (events, router.take_cursor_change())
  };
  apply_cursor(ctx, cursor);
  emit_routed(ctx, events, time_stamp_ms, predicted);
}

// The hovered path's cursor when it changed (PointerRouter::take_cursor_change):
// window state, so it goes to the loop as a platform command, never as a JS
// event. Before the GUI is installed there is no loop to tell.
fn apply_cursor(ctx: &Ctx<'_>, cursor: Option<Cursor>) {
  let Some(cursor) = cursor else { return };
  if let Some(s) = super::tree::try_state(ctx) {
    s.alloy_cmd_tx.send(AlloyCommand::SetCursor(cursor)).ok();
  }
}

/// The frame's move-batch terminator: emitted after all of a frame's
/// resampled moves have dispatched, before rAF and the render event in the
/// same job. Every pointer position JS holds is the same age at this point,
/// so multi-pointer recognizers subscribe to it as their "measure once per
/// frame" signal instead of measuring per move (which would pair one fresh
/// position with stale ones). Fires only on frames that had moves, and
/// carries their `timeStamp` (`time_stamp_ms`, as in `dispatch`), the time
/// of the positions measured at it.
pub fn frame_end(ctx: &Ctx<'_>, time_stamp_ms: f64) {
  let obj = Object::new(ctx.clone()).expect("pointerFrame obj");
  define_field(&obj, "timeStamp", time_stamp_ms).expect("set timeStamp");
  emit_event(ctx, "pointerFrame", obj);
}

/// Re-run the hover diff for every live pointer. Called after each produced
/// frame: layout changes can move elements under a stationary cursor, which
/// arrival-time dispatch cannot see. `pointers` is the runner's
/// device-position snapshot; that bookkeeping outlives any single engine, so
/// it stays on the runner's side of the boundary. `time_stamp_ms` stamps the
/// enter and leave events it emits, as in `dispatch`: the frame's input time.
pub fn refresh_hover(ctx: &Ctx<'_>, pointers: Vec<(PointerKey, (f32, f32))>, modifiers: Modifiers, time_stamp_ms: f64) {
  let tree = ctx.userdata::<super::tree::SharedRenderTree>().expect("render tree userdata");
  let state = ctx.userdata::<EngineState>().expect("input state userdata");
  let (events, cursor) = {
    let mut router = state.0.borrow_mut();
    let events = router.refresh_hover(&tree.0.borrow(), pointers, modifiers);
    (events, router.take_cursor_change())
  };
  apply_cursor(ctx, cursor);
  emit_routed(ctx, events, time_stamp_ms, false);
}

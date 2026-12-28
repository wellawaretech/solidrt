use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use flux::rquickjs::module::{Declarations, Exports, ModuleDef};
use flux::rquickjs::{Coerced, Ctx, Exception, Function, JsLifetime, Object, Persistent, Promise, TypedArray, Value};
use flux::CopyBytes;
use ore::clipboard::{Content, Image, ImageFormat};

use crate::input_plan::{self, Injected};
use crate::settle::{Cap, Stopped, Until};
use crate::stepped::{Stepper, WindowReady};

// The `sol:test` module: the engine verbs of an app test, which
// `@solidrt/test` builds the test surface on. Thin FFI over the
// stepper (test_host.rs). In the dev client only, and its verbs work only
// in an engine a test host built.

/// Where a capture queued ahead of a `painted()` frame lands its outcome
/// during that frame's paint.
type CaptureSlot = Rc<RefCell<Option<Result<alloy::CaptureInfo, String>>>>;

/// The frame a test asked for and is waiting on: what settles its promise
/// once the frame verb has run the frame, and the hold that keeps the
/// engine alive until then (the frame's signal travels through the
/// runner's loop, outside the engine).
struct Waiting {
  resolve: Persistent<Function<'static>>,
  reject: Persistent<Function<'static>>,
  _hold: flux::Hold,
  /// A `painted()` frame: the promise fulfills with the capture's pixels
  /// (or rejects with its error) instead of with nothing.
  capture: Option<CaptureSlot>,
}

#[derive(Clone, Default, JsLifetime)]
struct PendingFrame(#[qjs(skip_trace)] Rc<RefCell<Option<Waiting>>>);

fn stepper(ctx: &Ctx<'_>, verb: &str) -> flux::rquickjs::Result<Stepper> {
  match ctx.userdata::<Stepper>() {
    Some(stepper) => Ok((*stepper).clone()),
    None => Err(Exception::throw_message(
      ctx,
      &format!("sol:test {verb}: an app test is run by a test host; use sol test <file>"),
    )),
  }
}

/// The stepper and the frame slot, the slot free: a test runs one frame at
/// a time.
fn free_frame(ctx: &Ctx<'_>, verb: &str) -> flux::rquickjs::Result<(Stepper, PendingFrame)> {
  let stepper = stepper(ctx, verb)?;
  let pending = ctx.userdata::<PendingFrame>().expect("pending frame installed").clone();
  if pending.0.borrow().is_some() {
    return Err(Exception::throw_message(
      ctx,
      &format!("sol:test {verb}: the previous frame has not finished; await it first"),
    ));
  }
  Ok((stepper, pending))
}

/// Run one frame; its promise settles once it has run (`frame_done`).
fn run_frame<'js>(
  ctx: &Ctx<'js>,
  stepper: Stepper,
  pending: PendingFrame,
  capture: Option<CaptureSlot>,
) -> flux::rquickjs::Result<Promise<'js>> {
  let (promise, resolve, reject) = ctx.promise()?;
  *pending.0.borrow_mut() = Some(Waiting {
    resolve: Persistent::save(ctx, resolve),
    reject: Persistent::save(ctx, reject),
    _hold: flux::hold_engine(ctx, "frame"),
    capture,
  });
  stepper.step();
  Ok(promise)
}

/// `frame()`: run one frame; the promise fulfills once it has run.
fn frame<'js>(ctx: Ctx<'js>) -> flux::rquickjs::Result<Promise<'js>> {
  let (stepper, pending) = free_frame(&ctx, "frame()")?;
  run_frame(&ctx, stepper, pending, None)
}

/// `painted(node)`: run one frame with a capture of `node` queued ahead
/// of it, so the frame's own paint services the capture; the promise
/// fulfills with the pixels once the frame has run - what that frame drew
/// of the node, written and painted in one frame, where `capture()`
/// paints the tree afresh after the fact. The capture is queued only once
/// the frame slot is known to be free, so a refused call leaves nothing
/// behind for a later paint to service.
fn painted<'js>(ctx: Ctx<'js>, node: u64) -> flux::rquickjs::Result<Promise<'js>> {
  let (stepper, pending) = free_frame(&ctx, "painted()")?;
  let Some(alloy) = flux::gui::alloy_context(&ctx) else {
    return Err(Exception::throw_message(&ctx, "sol:test painted: no window in this test; mount the app first"));
  };
  let outcome: CaptureSlot = Rc::new(RefCell::new(None));
  let slot = outcome.clone();
  alloy.request_capture(node, Box::new(move |result| *slot.borrow_mut() = Some(result)));
  // The frame must paint for the capture to be serviced, whatever the app
  // demands: the capture first, then the request (captureSnapshot's order).
  flux::gui::request_frame(&ctx);
  run_frame(&ctx, stepper, pending, Some(outcome))
}

/// The frame verb ran a frame: settle the promise of the test that asked
/// for it. No-op when nobody did (the module was never imported).
pub(crate) fn frame_done(ctx: &Ctx<'_>) {
  let Some(pending) = ctx.userdata::<PendingFrame>() else {
    return;
  };
  let Some(waiting) = pending.0.borrow_mut().take() else {
    return;
  };
  let Waiting { resolve, reject, _hold, capture } = waiting;
  let settled = match capture {
    None => resolve.restore(ctx).and_then(|resolve| resolve.call::<_, ()>(())),
    Some(outcome) => match outcome.borrow_mut().take() {
      Some(Ok(info)) => pixels_object(ctx, info)
        .and_then(|image| resolve.restore(ctx).and_then(|resolve| resolve.call::<_, ()>((image,)))),
      Some(Err(e)) => reject_with(ctx, reject, &format!("sol:test painted: {e}")),
      None => reject_with(ctx, reject, "sol:test painted: the frame's paint did not reach the node"),
    },
  };
  if let Err(e) = settled {
    flux::report_uncaught(ctx, e, "sol:test frame()");
  }
}

/// Reject a frame's promise with an Error carrying `message`.
fn reject_with(ctx: &Ctx<'_>, reject: Persistent<Function<'static>>, message: &str) -> flux::rquickjs::Result<()> {
  let error = Exception::from_message(ctx.clone(), message)?;
  reject.restore(ctx)?.call::<_, ()>((error,))
}

/// A capture's pixels as the `{ width, height, data }` object `capture()`
/// and `painted()` hand a test.
fn pixels_object<'js>(ctx: &Ctx<'js>, info: alloy::CaptureInfo) -> flux::rquickjs::Result<Object<'js>> {
  let image = Object::new(ctx.clone())?;
  image.set("width", info.width)?;
  image.set("height", info.height)?;
  image.set("data", flux::rquickjs::TypedArray::new(ctx.clone(), info.pixels)?)?;
  Ok(image)
}

/// `windowReady()`: fulfills once the window's size has reached the
/// engine, at once when it already has. No frame runs for it and no time
/// passes: what a mount waits on before its first frame is there to read.
fn window_ready_promise<'js>(ctx: Ctx<'js>) -> flux::rquickjs::Result<Promise<'js>> {
  stepper(&ctx, "windowReady()")?;
  let state = ctx.userdata::<WindowReady>().expect("window ready installed").clone();
  let (promise, resolve, _reject) = ctx.promise()?;
  if state.is_ready() {
    resolve.call::<_, ()>(())?;
  } else {
    state.wait_promise(Persistent::save(&ctx, resolve), flux::hold_engine(&ctx, "window"));
  }
  Ok(promise)
}

/// The input plan a test is sending, step by step (see `input_plan`).
#[derive(Clone, Default, JsLifetime)]
struct InputPlan(#[qjs(skip_trace)] Rc<RefCell<Vec<Option<Injected>>>>);

/// `inputPlan(events)`: expand `events` (JSON text, the `/input` event
/// shape) into steps and return what passes before each: `[ms, frames]`
/// per step. The steps are then sent with `inputStep`, in order.
fn plan_input(ctx: Ctx<'_>, events: String) -> flux::rquickjs::Result<Vec<Vec<f64>>> {
  let stepper = stepper(&ctx, "inputPlan()")?;
  let throw = |message: String| Exception::throw_message(&ctx, &format!("sol:test input: {message}"));
  let events: serde_json::Value = serde_json::from_str(&events).map_err(|e| throw(e.to_string()))?;
  let steps = input_plan::plan(Some(&events), stepper.frame_ms()).map_err(throw)?;
  let waits = steps.iter().map(|step| vec![step.wait.ms as f64, step.wait.frames as f64]).collect();
  let plan = ctx.userdata::<InputPlan>().expect("input plan installed").clone();
  *plan.0.borrow_mut() = steps.into_iter().map(|step| Some(step.inject)).collect();
  Ok(waits)
}

/// The synthetic pads of this engine: ore's pad table without devices,
/// which a test drives with the same commands the control API sends the
/// interactive loop. Per engine, so a test starts with no pad seated.
#[derive(Clone, JsLifetime)]
struct Pads(#[qjs(skip_trace)] Rc<RefCell<ore::gamepad::Gamepads>>);

/// `inputStep(index)`: send one step of the current plan.
fn step_input(ctx: Ctx<'_>, index: usize) -> flux::rquickjs::Result<()> {
  let stepper = stepper(&ctx, "inputStep()")?;
  let plan = ctx.userdata::<InputPlan>().expect("input plan installed").clone();
  let step = plan.0.borrow_mut().get_mut(index).and_then(Option::take);
  let Some(step) = step else {
    return Err(Exception::throw_message(&ctx, "sol:test inputStep(index): no such step left in the plan"));
  };
  match step {
    Injected::Event(event) => stepper.inject(event),
    Injected::Gamepad(command) => {
      let pads = ctx.userdata::<Pads>().expect("pads installed").clone();
      let mut pads = pads.0.borrow_mut();
      pads.apply(command).map_err(|e| Exception::throw_message(&ctx, &format!("sol:test input: gamepad: {e}")))?;
      // What the interactive loop does after a command: the snapshot, and
      // the back edge a synthetic "back" press is.
      if let Some(snapshot) = pads.take_snapshot_if_dirty() {
        stepper.send(alloy::AlloyEvent::Gamepads { pads: snapshot });
      }
      if pads.take_back_edge() {
        stepper.send(alloy::AlloyEvent::Back);
      }
    }
  }
  Ok(())
}

/// `link(link)`: deliver a link the way an OS-routed one arrives (the raw
/// string, through the UI loop, on the `link` event); whether anything
/// listens for one.
fn link(ctx: Ctx<'_>, link: String) -> flux::rquickjs::Result<bool> {
  let stepper = stepper(&ctx, "link()")?;
  let listening = flux::has_listeners(&ctx, "link");
  stepper.send(alloy::AlloyEvent::Link { link });
  Ok(listening)
}

/// `wake(reason, data?)`: deliver a wake the way the OS does while the
/// window runs (wake.rs): the app's background entry in an engine of its
/// own, and this engine's `wake` notification, which arrives through the
/// exec queue like any event. Whether a background entry runs for it (a
/// test bundle has none).
fn wake<'js>(
  ctx: Ctx<'js>,
  reason: String,
  data: flux::rquickjs::function::Opt<flux::rquickjs::Object<'js>>,
) -> flux::rquickjs::Result<bool> {
  stepper(&ctx, "wake()")?;
  if let Err(e) = crate::wake::check_reason(&reason) {
    return Err(flux::rquickjs::Exception::throw_type(&ctx, &format!("wake(): {e}")));
  }
  let mut pairs = Vec::new();
  if let Some(data) = data.0 {
    for entry in data.props::<String, flux::rquickjs::Coerced<String>>() {
      let (key, value) = entry?;
      pairs.push((key, value.0));
    }
  }
  let delivery = crate::wake::deliver(crate::wake::Wake::plain(reason, pairs));
  Ok(delivery.runs_background())
}

/// `requestedLinks()`: the links the app asked to open (`flux:link`),
/// oldest first; a test engine records them and opens none.
fn requested_links(ctx: Ctx<'_>) -> flux::rquickjs::Result<Vec<String>> {
  stepper(&ctx, "requestedLinks()")?;
  Ok(flux::link::session(&ctx).map(|session| session.requested()).unwrap_or_default())
}

/// `requestedShares()`: the shares the app asked for (`navigator.share`),
/// oldest first, as JSON text (`[{ title, text, url, files: [{ path,
/// name, type }] }]`); a test engine records them and shows no sheet.
fn requested_shares(ctx: Ctx<'_>) -> flux::rquickjs::Result<String> {
  stepper(&ctx, "requestedShares()")?;
  Ok(crate::share::requested_json(&ctx).to_string())
}

/// `requestedHaptics()`: the feedback calls the app made (`flux:haptics`),
/// oldest first, as JSON text (`[{ intent, weight, intensity, at }]`); a
/// test engine records them and plays none.
fn requested_haptics(ctx: Ctx<'_>) -> flux::rquickjs::Result<String> {
  stepper(&ctx, "requestedHaptics()")?;
  Ok(crate::haptics::requested_json(&ctx).to_string())
}

/// `clipboard()`: what the engine's clipboard holds: null, `{ text }`, or
/// `{ type, data }` for an image (its MIME type and a fresh copy of its
/// bytes). A test engine's clipboard is its own, never the OS's.
fn clipboard(ctx: Ctx<'_>) -> flux::rquickjs::Result<Value<'_>> {
  stepper(&ctx, "clipboard()")?;
  let content = flux::clipboard::session(&ctx).and_then(|session| session.held());
  let Some(content) = content else {
    return Ok(Value::new_null(ctx));
  };
  let out = Object::new(ctx.clone())?;
  match content {
    Content::Text(text) => out.set("text", text)?,
    Content::Image(image) => {
      out.set("type", image.format.mime())?;
      out.set("data", TypedArray::<u8>::new(ctx.clone(), image.bytes.to_vec())?)?;
    }
  }
  Ok(out.into_value())
}

/// `setClipboard(content)`: put `content` on the engine's clipboard, in
/// place of what it held, for the app to paste: null (empty), `{ text }`,
/// or `{ type: "image/png" | "image/bmp", data }`. An empty text empties
/// it.
fn set_clipboard<'js>(ctx: Ctx<'js>, content: Value<'js>) -> flux::rquickjs::Result<()> {
  stepper(&ctx, "setClipboard()")?;
  let throw = |message: &str| Exception::throw_message(&ctx, &format!("sol:test setClipboard: {message}"));
  let shape = "pass null, { text } or { type: \"image/png\" | \"image/bmp\", data: Uint8Array }";
  let Some(session) = flux::clipboard::session(&ctx) else {
    return Err(throw("no clipboard in this engine"));
  };
  if content.is_null() {
    session.put(None);
    return Ok(());
  }
  let Some(content) = content.as_object() else {
    return Err(throw(shape));
  };
  let text: Value<'js> = content.get("text")?;
  if let Some(text) = text.as_string() {
    session.put(Some(Content::Text(text.to_string()?)));
    return Ok(());
  }
  let kind: Value<'js> = content.get("type")?;
  let format = match kind.as_string() {
    Some(kind) => ImageFormat::from_mime(&kind.to_string()?),
    None => None,
  };
  let Some(format) = format else {
    return Err(throw(shape));
  };
  let data: Value<'js> = content.get("data")?;
  let Ok(data) = TypedArray::<u8>::from_value(data) else {
    return Err(throw(shape));
  };
  let bytes = Arc::from(flux::bytes_of(&ctx, &data, "sol:test setClipboard")?);
  session.put(Some(Content::Image(Image { format, bytes })));
  Ok(())
}

/// `setAvailability(name, state)`: report the named facility ("link",
/// "dialog", ...) as `state` ("available", "unavailable" or "unknown") in
/// this engine, whatever the platform says, and emit the `availability`
/// event so a reactive reader updates. Throws a `TypeError` on an unknown
/// name or state.
fn set_availability(ctx: Ctx<'_>, name: String, state: String) -> flux::rquickjs::Result<()> {
  stepper(&ctx, "setAvailability()")?;
  let Some(facility) = flux::availability::facility_named(&name) else {
    return Err(Exception::throw_type(&ctx, &format!("sol:test setAvailability: unknown facility {name}")));
  };
  let Some(state) = flux::availability::state_named(&state) else {
    return Err(Exception::throw_type(
      &ctx,
      &format!("sol:test setAvailability: unknown state {state}; one of available, unavailable, unknown"),
    ));
  };
  flux::availability::set_override(&ctx, facility, state);
  flux::availability::emit(&ctx)
}

/// `setPermission(name, state)`: report the named permission ("camera",
/// "microphone") as `state` ("granted", "denied" or "prompt") in this
/// engine, whatever the platform says, and emit the `permission` event so
/// a reactive reader updates. Throws a `TypeError` on an unknown name or
/// state.
fn set_permission(ctx: Ctx<'_>, name: String, state: String) -> flux::rquickjs::Result<()> {
  stepper(&ctx, "setPermission()")?;
  let Some(permission) = flux::permission::permission_named(&name) else {
    return Err(Exception::throw_type(&ctx, &format!("sol:test setPermission: unknown permission {name}")));
  };
  let Some(state) = flux::permission::state_named(&state) else {
    return Err(Exception::throw_type(
      &ctx,
      &format!("sol:test setPermission: unknown state {state}; one of granted, denied, prompt"),
    ));
  };
  flux::permission::set_override(&ctx, permission, state);
  flux::permission::emit(&ctx)
}

/// `debug(name, args, maxMs)`: call a debug command the app registered
/// (`registerDebug` of `sol:dev`), `args` and the result as JSON text
/// (null for none). Fulfills with what it returned. A command that returns
/// a Promise is awaited the way `until` waits (settle.rs): work in flight
/// lands with no app time passing and frames run between, so a command
/// that waits on a timer or a frame finishes too. Rejects on an unknown
/// name, a throw or a rejection, a result JSON cannot carry, and once
/// `maxMs` of app time have passed with the promise still pending.
fn debug<'js>(ctx: Ctx<'js>, name: String, args: Option<String>, max_ms: f64) -> flux::rquickjs::Result<Promise<'js>> {
  let stepper = stepper(&ctx, "debug()")?;
  let throw = |message: String| Exception::throw_message(&ctx, &format!("sol:test debug: {message}"));
  if !max_ms.is_finite() || max_ms < 0.0 {
    return Err(throw("the cap must be a non-negative number of milliseconds".to_string()));
  }
  let args = match args {
    Some(text) => Some(serde_json::from_str(&text).map_err(|e| throw(format!("args: {e}")))?),
    None => None,
  };
  let (promise, resolve, reject) = ctx.promise()?;
  // Where the outcome lands: Rust state only, held by the promise's
  // reactions until it settles (dev.rs `call_debug`). Once the reactions
  // are freed without running (the promise was collected while pending),
  // this task holds the only reference: nothing can fill it any more.
  let outcome: Rc<RefCell<Option<crate::plugins::dev::DebugOutcome>>> = Rc::default();
  let fill = outcome.clone();
  crate::plugins::dev::call_debug(&ctx, &name, args, move |result| *fill.borrow_mut() = Some(result));
  let task_ctx = ctx.clone();
  ctx.spawn(async move {
    let ended = || outcome.borrow().is_some() || Rc::strong_count(&outcome) == 1;
    if !ended() {
      let now_ms = || stepper.time_ms();
      let step = || stepper.step();
      let read = || Ok(ended());
      let waited =
        crate::settle::settle(&task_ctx, Until::Holds(&read), Cap::AppTime { max_ms, now_ms: &now_ms }, Some(&step))
          .await;
      if let Err(stopped) = waited {
        let doing = match &stopped {
          Stopped::Cap(left) | Stopped::Stalled(left) => left.describe(),
          // The read above cannot fail.
          Stopped::Read => String::new(),
        };
        let message = format!(
          "sol:test debug: command '{name}' returned a Promise that did not settle {} ({})",
          stopped.bound(max_ms),
          if doing.is_empty() { "the app is at rest".to_string() } else { doing }
        );
        let rejected =
          Exception::from_message(task_ctx.clone(), &message).and_then(|error| reject.call::<_, ()>((error,)));
        if let Err(e) = rejected {
          flux::report_uncaught(&task_ctx, e, "sol:test debug()");
        }
        return;
      }
    }
    let settled = match outcome.borrow_mut().take() {
      Some(Ok(value)) => resolve.call::<_, ()>((value.to_string(),)),
      Some(Err(e)) => Exception::from_message(task_ctx.clone(), &format!("sol:test debug: {e}"))
        .and_then(|error| reject.call::<_, ()>((error,))),
      None => Exception::from_message(
        task_ctx.clone(),
        &format!("sol:test debug: command '{name}' returned a Promise that can never settle"),
      )
      .and_then(|error| reject.call::<_, ()>((error,))),
    };
    if let Err(e) = settled {
      flux::report_uncaught(&task_ctx, e, "sol:test debug()");
    }
  });
  Ok(promise)
}

/// `camera(width, height, pixels)`: install an RGBA8 image as the camera
/// (`alloy::Context::install_still_camera`): every camera the app opens
/// from now on shows it, approved at once, and an open one shows it from
/// its next frame. Throws on a size that does not match the pixels.
fn camera<'js>(ctx: Ctx<'js>, width: u32, height: u32, pixels: TypedArray<'js, u8>) -> flux::rquickjs::Result<()> {
  stepper(&ctx, "camera()")?;
  let throw = |message: &str| Exception::throw_message(&ctx, &format!("sol:test camera: {message}"));
  let Some(alloy) = flux::gui::alloy_context(&ctx) else {
    return Err(throw("no gui in this engine"));
  };
  alloy.install_still_camera(width, height, pixels.copy_bytes()).map_err(|e| throw(&e))
}

/// `microphone(sampleRate, samples)`: install a mono f32 clip as the
/// microphone (`alloy::Context::install_test_microphone`): every microphone
/// the app opens at that rate from now on holds it from the open, and an
/// open one hears it now. Throws on a rate of 0, or one that differs from
/// an open test microphone's.
fn microphone<'js>(ctx: Ctx<'js>, sample_rate: u32, samples: TypedArray<'js, f32>) -> flux::rquickjs::Result<()> {
  stepper(&ctx, "microphone()")?;
  let throw = |message: &str| Exception::throw_message(&ctx, &format!("sol:test microphone: {message}"));
  let Some(alloy) = flux::gui::alloy_context(&ctx) else {
    return Err(throw("no gui in this engine"));
  };
  let samples = flux::elements_of(&ctx, &samples, "sol:test microphone")?.to_vec();
  alloy.install_test_microphone(sample_rate, samples).map_err(|e| throw(&e))
}

/// `dialog(answer)`: answer the next file dialog (`flux:dialog`) with
/// `answer`, JSON text as the harness spells it (`{ files: [...] }`, `{
/// directory }` or `{ cancel: true }`): a call waiting on an answer takes
/// it now, the next call otherwise, and never a dialog shown. Fulfills,
/// once a call took it, with that call's request as JSON text (its kind
/// and options). Throws on an answer of another shape.
fn dialog<'js>(ctx: Ctx<'js>, answer: String) -> flux::rquickjs::Result<Promise<'js>> {
  stepper(&ctx, "dialog()")?;
  let throw = |message: &str| Exception::throw_message(&ctx, &format!("sol:test dialog: {message}"));
  let picked = serde_json::from_str::<serde_json::Value>(&answer)
    .map_err(|e| throw(&format!("the answer is not JSON: {e}")))
    .and_then(|json| crate::dialog::parse_answer(&json).map_err(|e| throw(&e)))?;
  let Some(dialogs) = flux::dialog::session(&ctx) else {
    return Err(throw("no gui in this engine"));
  };
  let (promise, resolve, _reject) = ctx.promise()?;
  // The session tells of the consumption with the request, on the thread
  // that consumed it; the promise settles on the JS thread from there.
  let (tx, rx) = tokio::sync::oneshot::channel();
  let consumed = Box::new(move |request| {
    tx.send(crate::dialog::request_json(&request).to_string()).ok();
  });
  dialogs.answer(picked, Some(consumed));
  let task_ctx = ctx.clone();
  ctx.spawn(async move {
    let Ok(json) = rx.await else {
      return;
    };
    if let Err(e) = resolve.call::<_, ()>((json,)) {
      flux::report_uncaught(&task_ctx, e, "sol:test dialog()");
    }
  });
  Ok(promise)
}

/// `capture(node)`: the pixels the node's subtree paints, as `{ width,
/// height, data }` (RGBA8, premultiplied, rows top to bottom, at the
/// display scale). Drawn now, with the tree as it is: no frame runs and no
/// app time passes, so a running transition is read where it stands.
fn capture<'js>(ctx: Ctx<'js>, node: u64) -> flux::rquickjs::Result<Object<'js>> {
  stepper(&ctx, "capture()")?;
  let throw = |message: &str| Exception::throw_message(&ctx, &format!("sol:test capture: {message}"));
  let Some(alloy) = flux::gui::alloy_context(&ctx) else {
    return Err(throw("no window in this test; mount the app first"));
  };
  let outcome = Rc::new(RefCell::new(None));
  let slot = outcome.clone();
  alloy.request_capture(node, Box::new(move |result| *slot.borrow_mut() = Some(result)));
  // The capture is serviced by a paint and delivered when it ends: ask for
  // one and run it here.
  flux::gui::request_frame(&ctx);
  crate::plugins::draw::render_now(&ctx);
  let info = match outcome.borrow_mut().take() {
    Some(Ok(info)) => info,
    Some(Err(e)) => return Err(throw(&e)),
    None => return Err(throw("the paint did not reach the node")),
  };
  pixels_object(&ctx, info)
}

/// `windowPixels()`: the window as the last frame left it, as `{ width,
/// height, data }` (the shape of `capture`, the whole window). Nothing is
/// painted and no frame runs: the headless window target is read as it
/// stands, so the pixels a patched frame kept are in it
/// (`alloy::Context::set_patch_headless_window`). Throws while a frame is
/// pending.
fn window_pixels<'js>(ctx: Ctx<'js>) -> flux::rquickjs::Result<Object<'js>> {
  free_frame(&ctx, "windowPixels()")?;
  let throw = |message: &str| Exception::throw_message(&ctx, &format!("sol:test windowPixels: {message}"));
  let Some(alloy) = flux::gui::alloy_context(&ctx) else {
    return Err(throw("no window in this test; mount the app first"));
  };
  let (width, height, pixels) = alloy.read_window().map_err(|e| throw(&e))?;
  pixels_object(&ctx, alloy::CaptureInfo { pixels, width, height })
}

/// `settle(maxMs, frames)`: run frames until the app is at rest
/// (settle.rs): nothing in flight, no timer due, no frame demanded. With
/// `frames` false, until its work is done whatever animates: nothing in
/// flight and a frame after the last landing that started nothing. Rejects
/// once `maxMs` of app time have passed without that, saying what is left.
fn settle<'js>(ctx: Ctx<'js>, max_ms: f64, frames: bool) -> flux::rquickjs::Result<Promise<'js>> {
  let stepper = stepper(&ctx, "settle()")?;
  if !max_ms.is_finite() || max_ms < 0.0 {
    return Err(Exception::throw_message(
      &ctx,
      "sol:test settle(maxMs): the cap must be a non-negative number of milliseconds",
    ));
  }
  let (promise, resolve, reject) = ctx.promise()?;
  let task_ctx = ctx.clone();
  ctx.spawn(async move {
    let now_ms = || stepper.time_ms();
    let step = || stepper.step();
    let until = if frames { Until::Rest } else { Until::Work };
    let outcome = crate::settle::settle(&task_ctx, until, Cap::AppTime { max_ms, now_ms: &now_ms }, Some(&step)).await;
    let settled = match outcome {
      Ok(()) => resolve.call::<_, ()>(()),
      Err(ref stopped @ (Stopped::Cap(ref left) | Stopped::Stalled(ref left))) => {
        let bound = stopped.bound(max_ms);
        let message = if frames {
          format!("settle: the app did not come to rest {bound}: {}", left.describe())
        } else {
          format!("settle: the app's work did not finish {bound}: {}", left.describe_work())
        };
        Exception::from_message(task_ctx.clone(), &message).and_then(|error| reject.call::<_, ()>((error,)))
      }
      // Neither wait reads a condition of its own.
      Err(Stopped::Read) => Exception::from_message(task_ctx.clone(), "settle: the wait failed its read")
        .and_then(|error| reject.call::<_, ()>((error,))),
    };
    if let Err(e) = settled {
      flux::report_uncaught(&task_ctx, e, "sol:test settle()");
    }
  });
  Ok(promise)
}

/// `until(holds, maxMs)`: run frames until `holds()` is truthy, read after
/// every frame and after work in flight lands (settle.rs). Rejects once
/// `maxMs` of app time have passed without that, saying what the app was
/// doing, or with what `holds` threw.
fn until<'js>(ctx: Ctx<'js>, holds: Function<'js>, max_ms: f64) -> flux::rquickjs::Result<Promise<'js>> {
  let stepper = stepper(&ctx, "until()")?;
  if !max_ms.is_finite() || max_ms < 0.0 {
    return Err(Exception::throw_message(
      &ctx,
      "sol:test until(holds, maxMs): the cap must be a non-negative number of milliseconds",
    ));
  }
  let (promise, resolve, reject) = ctx.promise()?;
  let task_ctx = ctx.clone();
  ctx.spawn(async move {
    let now_ms = || stepper.time_ms();
    let step = || stepper.step();
    // What the predicate threw, kept as thrown: the rejection is that value.
    let thrown: RefCell<Option<Value<'js>>> = RefCell::new(None);
    let read = || match holds.call::<_, Coerced<bool>>(()) {
      Ok(Coerced(held)) => Ok(held),
      Err(_) => {
        *thrown.borrow_mut() = Some(task_ctx.catch());
        Err(())
      }
    };
    let outcome =
      crate::settle::settle(&task_ctx, Until::Holds(&read), Cap::AppTime { max_ms, now_ms: &now_ms }, Some(&step))
        .await;
    let settled = match outcome {
      Ok(()) => resolve.call::<_, ()>(()),
      Err(ref stopped @ (Stopped::Cap(ref left) | Stopped::Stalled(ref left))) => {
        let doing = left.describe();
        let message = format!(
          "until: the condition did not hold {} ({})",
          stopped.bound(max_ms),
          if doing.is_empty() { "the app is at rest".to_string() } else { doing }
        );
        Exception::from_message(task_ctx.clone(), &message).and_then(|error| reject.call::<_, ()>((error,)))
      }
      Err(Stopped::Read) => {
        let error = thrown.borrow_mut().take().unwrap_or_else(|| Value::new_undefined(task_ctx.clone()));
        reject.call::<_, ()>((error,))
      }
    };
    if let Err(e) = settled {
      flux::report_uncaught(&task_ctx, e, "sol:test until()");
    }
  });
  Ok(promise)
}

/// `frameRate()`: the frames per second this engine steps at.
fn frame_rate(ctx: Ctx<'_>) -> flux::rquickjs::Result<u32> {
  Ok(stepper(&ctx, "frameRate()")?.fps())
}

/// `setFrameRate(fps)`: another rate, before the first frame.
fn set_frame_rate(ctx: Ctx<'_>, fps: f64) -> flux::rquickjs::Result<()> {
  let stepper = stepper(&ctx, "setFrameRate()")?;
  if !fps.is_finite() || fps < 1.0 || fps.fract() != 0.0 || fps > u32::MAX as f64 {
    return Err(Exception::throw_message(
      &ctx,
      "sol:test setFrameRate(fps): the frame rate must be a positive integer",
    ));
  }
  stepper.set_fps(fps as u32).map_err(|e| Exception::throw_message(&ctx, &format!("sol:test setFrameRate(fps): {e}")))
}

/// `setWindow(width, height, scale)`: another window for this engine,
/// before the first frame: `width` x `height` logical points (null: the
/// run's size) at display `scale` (null: 1), so the window framebuffer is
/// `width * scale` by `height * scale` pixels. Throws on a size or scale
/// that is not positive, a product that is not whole pixels, a side past
/// the GPU's largest render target, and once a frame has run. The resize
/// lands ahead of the next frame; `windowReady` waits for it.
fn set_window(ctx: Ctx<'_>, width: Option<f64>, height: Option<f64>, scale: Option<f64>) -> flux::rquickjs::Result<()> {
  let stepper = stepper(&ctx, "setWindow()")?;
  let throw = |message: String| Exception::throw_message(&ctx, &format!("sol:test setWindow: {message}"));
  let side = |name: &str, value: Option<f64>, default: u32| -> Result<u32, String> {
    match value {
      None => Ok(default),
      Some(v) if v.is_finite() && v >= 1.0 && v.fract() == 0.0 && v <= u32::MAX as f64 => Ok(v as u32),
      Some(v) => Err(format!("the {name} must be a positive integer, got {v}")),
    }
  };
  let (default_width, default_height) = stepper.window();
  let width = side("width", width, default_width).map_err(throw)?;
  let height = side("height", height, default_height).map_err(throw)?;
  let scale = match scale {
    None => 1.0,
    Some(s) if s.is_finite() && s > 0.0 => s,
    Some(s) => return Err(throw(format!("the scale must be a positive number, got {s}"))),
  };
  let pixels = |side: u32| -> Result<u32, String> {
    let px = side as f64 * scale;
    if px.fract() != 0.0 {
      return Err(format!(
        "{side} x {scale} is not a whole number of pixels; pick a size the scale multiplies to whole pixels"
      ));
    }
    Ok(px as u32)
  };
  let (pixel_width, pixel_height) = (pixels(width).map_err(throw)?, pixels(height).map_err(throw)?);
  if let Some(alloy) = flux::gui::alloy_context(&ctx) {
    let max = alloy.gpu_limits().max_texture_size;
    if pixel_width > max || pixel_height > max {
      return Err(throw(format!(
        "{pixel_width} x {pixel_height} pixels is past the GPU's largest render target ({max} pixels a side)"
      )));
    }
  }
  let scale = scale as f32;
  stepper.set_window(width, height, scale).map_err(throw)?;
  ctx.userdata::<WindowReady>().expect("window ready installed").expect((width, height, scale));
  Ok(())
}

/// `time()`: app time as of the last frame, in ms.
fn time(ctx: Ctx<'_>) -> flux::rquickjs::Result<f64> {
  Ok(stepper(&ctx, "time()")?.time_ms())
}

/// `stats(windowMs, windowFrames)`: the performance statistics as the
/// control API's `/stats` reports them (stats_query.rs), as JSON text:
/// the draw loop's latch, the window summary over the frames the test
/// ran, and the live reads (node counts, raster counters, the residency
/// gate, the app's registered stats). Either window argument null means
/// the default; `windowFrames` wins when both are given, as on the wire.
fn stats(ctx: Ctx<'_>, window_ms: Option<f64>, window_frames: Option<u32>) -> flux::rquickjs::Result<String> {
  stepper(&ctx, "stats()")?;
  let throw = |message: &str| Exception::throw_message(&ctx, &format!("sol:test stats: {message}"));
  let Some((snapshot, history)) = crate::plugins::draw::stats_handles(&ctx) else {
    return Err(throw("no window in this test; mount the app first"));
  };
  let snap = *snapshot.lock().expect("stats snapshot lock poisoned");
  let ask = match window_frames {
    Some(n) => crate::frame_history::Window::Frames(n as usize),
    None => crate::frame_history::Window::Ms(window_ms.unwrap_or(crate::stats_query::STATS_WINDOW_DEFAULT_MS)),
  }
  .clamped();
  let now_ms = crate::frame_history::now_ms();
  let (window, latest_frame_age_ms) = {
    let history = history.lock().expect("frame history lock poisoned");
    (history.summarize(ask, now_ms), history.reach(now_ms).map(|(_, _, newest_ms)| newest_ms))
  };
  let atx = flux::gui::alloy_context(&ctx);
  let data = crate::stats_query::stats_data(crate::stats_query::StatsQuery {
    snap,
    time_ms: now_ms,
    latest_frame_age_ms,
    ask,
    window: window.as_ref(),
    counts: flux::gui::tree::node_counts(&ctx),
    snapshot_textures: flux::gui::tree::snapshot_textures(&ctx)
      .map(|snapshots| snapshots.iter().filter(|s| s.id.is_none()).count()),
    raster: atx.as_ref().map(|atx| atx.raster_counters()),
    order: atx.as_ref().map(|atx| atx.order_counters()),
    submitted_frames: atx.as_ref().map(|atx| atx.submitted_frames()),
    residency: atx.as_ref().map(|atx| atx.spatial().residency_stats()),
    occlusion: atx.as_ref().map(|atx| atx.spatial().occlusion_stats()),
    audio: flux::gui::audio_stats(),
    app: Some(crate::plugins::dev::read_stats(&ctx)),
    heap: Some(flux::heap::stats(&ctx)),
  });
  Ok(serde_json::Value::Object(data).to_string())
}

pub struct SolTestModule;

impl ModuleDef for SolTestModule {
  fn declare<'js>(decl: &Declarations<'js>) -> flux::rquickjs::Result<()> {
    decl.declare("frame")?;
    decl.declare("frameRate")?;
    decl.declare("setFrameRate")?;
    decl.declare("setWindow")?;
    decl.declare("time")?;
    decl.declare("windowReady")?;
    decl.declare("inputPlan")?;
    decl.declare("inputStep")?;
    decl.declare("settle")?;
    decl.declare("until")?;
    decl.declare("link")?;
    decl.declare("wake")?;
    decl.declare("requestedLinks")?;
    decl.declare("requestedShares")?;
    decl.declare("requestedHaptics")?;
    decl.declare("clipboard")?;
    decl.declare("setClipboard")?;
    decl.declare("setAvailability")?;
    decl.declare("setPermission")?;
    decl.declare("debug")?;
    decl.declare("stats")?;
    decl.declare("capture")?;
    decl.declare("windowPixels")?;
    decl.declare("painted")?;
    decl.declare("camera")?;
    decl.declare("microphone")?;
    decl.declare("dialog")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> flux::rquickjs::Result<()> {
    if ctx.userdata::<PendingFrame>().is_none() {
      ctx.store_userdata(PendingFrame::default()).expect("store pending frame");
    }
    exports.export("frame", Function::new(ctx.clone(), frame)?)?;
    exports.export("frameRate", Function::new(ctx.clone(), frame_rate)?)?;
    exports.export("setFrameRate", Function::new(ctx.clone(), set_frame_rate)?)?;
    exports.export("setWindow", Function::new(ctx.clone(), set_window)?)?;
    exports.export("time", Function::new(ctx.clone(), time)?)?;
    if ctx.userdata::<InputPlan>().is_none() {
      ctx.store_userdata(InputPlan::default()).expect("store input plan");
    }
    exports.export("windowReady", Function::new(ctx.clone(), window_ready_promise)?)?;
    exports.export("inputPlan", Function::new(ctx.clone(), plan_input)?)?;
    exports.export("inputStep", Function::new(ctx.clone(), step_input)?)?;
    exports.export("settle", Function::new(ctx.clone(), settle)?)?;
    exports.export("until", Function::new(ctx.clone(), until)?)?;
    if ctx.userdata::<Pads>().is_none() {
      ctx.store_userdata(Pads(Rc::new(RefCell::new(ore::gamepad::Gamepads::synthetic())))).expect("store pads");
    }
    exports.export("link", Function::new(ctx.clone(), link)?)?;
    exports.export("wake", Function::new(ctx.clone(), wake)?)?;
    exports.export("requestedLinks", Function::new(ctx.clone(), requested_links)?)?;
    exports.export("requestedShares", Function::new(ctx.clone(), requested_shares)?)?;
    exports.export("requestedHaptics", Function::new(ctx.clone(), requested_haptics)?)?;
    exports.export("clipboard", Function::new(ctx.clone(), clipboard)?)?;
    exports.export("setClipboard", Function::new(ctx.clone(), set_clipboard)?)?;
    exports.export("setAvailability", Function::new(ctx.clone(), set_availability)?)?;
    exports.export("setPermission", Function::new(ctx.clone(), set_permission)?)?;
    exports.export("debug", Function::new(ctx.clone(), debug)?)?;
    exports.export("stats", Function::new(ctx.clone(), stats)?)?;
    exports.export("capture", Function::new(ctx.clone(), capture)?)?;
    exports.export("windowPixels", Function::new(ctx.clone(), window_pixels)?)?;
    exports.export("painted", Function::new(ctx.clone(), painted)?)?;
    exports.export("camera", Function::new(ctx.clone(), camera)?)?;
    exports.export("microphone", Function::new(ctx.clone(), microphone)?)?;
    exports.export("dialog", Function::new(ctx.clone(), dialog)?)?;
    Ok(())
  }
}

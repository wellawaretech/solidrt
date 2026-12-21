//! JS bindings for camera capture: a thin marshaling layer over alloy::camera.
//!
//! `camera.open()` returns a promise that a task of the engine settles: the
//! device answers to polling only, so the task pumps the one session on its
//! own cadence until it leaves Pending, settles the promise itself (as the
//! microphone's open does) and latches the frame that shows the first
//! picture. No frame is involved in the settle: a stepped host runs no
//! frame while work is in flight, and a test that opens a camera outside
//! `mount` drives none, so a settle that waited for `tick` would hang
//! there. `tick`, the per-frame hook driven by the FrameRendered handler
//! (like raf::flush), pumps every session (permission transitions + frame
//! uploads) and settles an open that left Pending under it first. Opening
//! is the permission request; there is no separate permission API (SDL
//! semantics).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use alloy::camera::{CameraStatus, FrameTap, TapWait};
use forge::barcode::{StreamScan, StreamScanner};
use ore::camera::Facing;
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::Promise;
use rquickjs::{Array, Ctx, Exception, Function, JsLifetime, Object, Persistent, TypedArray};

use crate::plugins::js_error::dom_exception;
use crate::plugins::marshal::{bytes_of, define_element, define_field, OptArg};

fn throw_str(ctx: &Ctx<'_>, msg: &str) -> rquickjs::Error {
  rquickjs::Exception::throw_message(ctx, msg)
}

/// The capability this module is listed under, which the app's project
/// may declare it does not use.
pub(crate) const CAPABILITY: &str = "camera";

/// The promise `open()` returns when the project declared it does not use
/// the camera: rejected with a NotSupportedError, before any device is
/// reached.
fn refused<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Promise<'js>> {
  let (promise, _resolve, reject) = Promise::new(ctx)?;
  let error = dom_exception(ctx, "NotSupportedError", "openCamera: the project declared it does not use the camera")?;
  reject.call::<_, ()>((error,))?;
  Ok(promise)
}

/// The settle functions of an `open()` promise, by session, until the task
/// or a tick settles it.
struct PendingOpen {
  resolve: Persistent<Function<'static>>,
  reject: Persistent<Function<'static>>,
}

struct Inner {
  gui: Rc<super::Gui>,
  pending: RefCell<HashMap<u64, PendingOpen>>,
  /// The sessions this engine opened and has not closed: what its end
  /// releases (the device and the session's texture).
  sessions: RefCell<HashSet<u64>>,
  /// Per-session JS barcode callback (sessions opened with scan).
  barcode_handlers: RefCell<HashMap<u64, Persistent<Function<'static>>>>,
  /// Per-session QR scanner (sessions opened with scan), shared with its
  /// `sol-qr` thread.
  scanners: RefCell<HashMap<u64, Arc<StreamScanner>>>,
}

impl Drop for Inner {
  // Engine teardown: the app's handles died with it, so nothing else will
  // ever close its sessions.
  fn drop(&mut self) {
    for session in self.sessions.get_mut().drain() {
      self.gui.alloy.close_camera(session);
    }
  }
}

#[derive(Clone, JsLifetime)]
struct CameraPluginState(#[qjs(skip_trace)] Rc<Inner>);

/// Store the camera plugin state in userdata. Runs at engine init (before any
/// module import) so `CameraModule::evaluate` and the per-frame `tick` can read
/// it. The `flux:camera` module surface is registered separately via
/// `module`.
pub(crate) fn store_state(ctx: &Ctx<'_>) {
  ctx
    .store_userdata(CameraPluginState(Rc::new(Inner {
      gui: super::gui(ctx),
      pending: RefCell::new(HashMap::new()),
      sessions: RefCell::new(HashSet::new()),
      barcode_handlers: RefCell::new(HashMap::new()),
      scanners: RefCell::new(HashMap::new()),
    })))
    .expect("store camera state");
}

/// The `flux:camera` module. `open` resolves to a bound session object
/// (`{ texture, width, height, onBarcode, close }`) so the handle never leaves
/// Rust; `close`/`setBarcodeCallback` are methods on it rather than module
/// exports taking a raw handle.
pub struct CameraModule;

impl ModuleDef for CameraModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare("listCameras")?;
    decl.declare("open")?;
    decl.declare("scanImage")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    exports.export("listCameras", Function::new(ctx.clone(), list_impl)?)?;
    exports.export("open", Function::new(ctx.clone(), open_impl)?)?;
    exports.export("scanImage", Function::new(ctx.clone(), scan_image_impl)?)?;
    Ok(())
  }
}

fn facing_str(facing: Facing) -> &'static str {
  match facing {
    Facing::Front => "front",
    Facing::Back => "back",
    Facing::Unknown => "unknown",
  }
}

fn list_impl(ctx: Ctx<'_>) -> rquickjs::Result<Array<'_>> {
  let state = ctx.userdata::<CameraPluginState>().expect("camera state");
  let arr = Array::new(ctx.clone())?;
  for (i, cam) in state.0.gui.alloy.list_cameras().iter().enumerate() {
    let obj = Object::new(ctx.clone())?;
    define_field(&obj, "id", cam.id)?;
    define_field(&obj, "name", cam.name.as_str())?;
    define_field(&obj, "facing", facing_str(cam.facing))?;
    define_element(&arr, i, obj)?;
  }
  Ok(arr)
}

fn open_impl<'js>(ctx: Ctx<'js>, options: OptArg<Object<'js>>) -> rquickjs::Result<Promise<'js>> {
  if crate::capability_excluded(&ctx, CAPABILITY) {
    return refused(&ctx);
  }
  let mut device: Option<u32> = None;
  let mut facing: Option<Facing> = None;
  let mut width: Option<u32> = None;
  let mut height: Option<u32> = None;
  let mut scan_qr = false;
  if let Some(opts) = options.0 {
    device = opts.get("camera")?;
    let f: Option<String> = opts.get("facing")?;
    facing = match f.as_deref() {
      Some("front") => Some(Facing::Front),
      Some("back") => Some(Facing::Back),
      Some(other) => return Err(throw_str(&ctx, &format!("openCamera: unknown facing '{other}'"))),
      None => None,
    };
    width = opts.get("width")?;
    height = opts.get("height")?;
    let scan: Option<Vec<String>> = opts.get("scan")?;
    for format in scan.unwrap_or_default() {
      match format.as_str() {
        "qr" => scan_qr = true,
        other => return Err(throw_str(&ctx, &format!("openCamera: unsupported scan format '{other}'"))),
      }
    }
  }
  let size = match (width, height) {
    (Some(w), Some(h)) => Some((w, h)),
    _ => None,
  };

  let state = ctx.userdata::<CameraPluginState>().expect("camera state");
  // Option validation above throws (caller bug); a device that cannot be
  // opened rejects the promise instead - the documented contract, and the
  // failure can be environmental (a stale hotplug entry whose /dev node is
  // gone: SDL still lists unplugged Linux cameras, see AlloyEvent doc). A
  // sync throw here unwinds through the caller's reactive computation, which
  // no .catch can intercept (observed as REACTIVITY_HALTED in the player).
  let (promise, resolve, reject) = Promise::new(&ctx)?;
  match state.0.gui.alloy.open_camera(device, facing, size) {
    Ok(session) => {
      state.0.sessions.borrow_mut().insert(session);
      state.0.pending.borrow_mut().insert(
        session,
        PendingOpen { resolve: Persistent::save(&ctx, resolve), reject: Persistent::save(&ctx, reject) },
      );
      // The task polls on its own cadence until the device answers (a
      // client's ticks pump the same session and may settle it first), then
      // settles the promise with the status it left Pending on, latches
      // and wakes the frame that shows the first picture, and ends the
      // hold. A session closed meanwhile answers None and settles as closed.
      let hold = crate::pending::PendingOps::of(&ctx).in_flight("camera open");
      let latch = state.0.gui.platform.frame_request_handle();
      let wake = state.0.gui.alloy.frame_wake();
      let task_state = state.clone();
      let task_ctx = ctx.clone();
      ctx.spawn(async move {
        let status = loop {
          match task_state.0.gui.alloy.pump_camera(session) {
            Some(CameraStatus::Pending) => {
              tokio::time::sleep(std::time::Duration::from_millis(super::OPEN_POLL_MS)).await;
            }
            status => break status,
          }
        };
        settle_open(&task_ctx, &task_state, session, status);
        latch.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(wake) = &wake {
          wake();
        }
        drop(hold);
      });
      let tap = if scan_qr { state.0.gui.alloy.camera_session_tap(session) } else { None };
      if let Some(tap) = tap {
        // Held from the open on: the first frame is in the scanner's hands
        // before any settle can look, not from the task's first poll.
        let scan_hold = crate::pending::PendingOps::of(&ctx).in_flight("barcode scan");
        let scanner = spawn_scanner(tap.clone());
        state.0.scanners.borrow_mut().insert(session, scanner.clone());
        watch_scan(&ctx, &state, session, tap, scanner, scan_hold);
      }
    }
    Err(e) => {
      let error = Exception::from_message(ctx.clone(), &format!("openCamera: {e}"))?;
      reject.call::<_, ()>((error,))?;
    }
  }
  Ok(promise)
}

/// Decode QR codes from a camera stream on a `sol-qr` thread over `tap`,
/// into the returned scanner, which `dispatch_barcodes` drains. The thread
/// ends when the tap closes. A thread that cannot start leaves the list
/// empty for good, with a warning.
fn spawn_scanner(tap: FrameTap) -> Arc<StreamScanner> {
  let (mut scan, scanner) = StreamScan::new();
  let run = move || {
    let mut seen = 0;
    loop {
      match tap.wait_newer(seen, scan.wait()) {
        TapWait::Frame(frame) => {
          seen = frame.seq;
          scan.frame(frame.seq, &frame.pixels, frame.width, frame.height);
        }
        TapWait::Timeout => {}
        TapWait::Closed => return,
      }
    }
  };
  if let Err(e) = std::thread::Builder::new().name("sol-qr".into()).spawn(run) {
    log::warn!("[camera] barcode scanner thread failed to start: {e}");
  }
  scanner
}

/// Hold the engine while the scanner of `session` has a frame it has not
/// examined (a payload may be on its way), and demand a frame when it has
/// caught up, so the payload reaches `dispatch_barcodes`: what lets a test
/// `settle` on a decode. Polled on the task's own cadence like the open
/// wait; the task ends with the session.
fn watch_scan(
  ctx: &Ctx<'_>,
  state: &CameraPluginState,
  session: u64,
  tap: FrameTap,
  scanner: Arc<StreamScanner>,
  first: crate::pending::Hold,
) {
  let ops = crate::pending::PendingOps::of(ctx);
  let latch = state.0.gui.platform.frame_request_handle();
  let wake = state.0.gui.alloy.frame_wake();
  let gui = state.0.gui.clone();
  ctx.spawn(async move {
    let mut hold: Option<crate::pending::Hold> = Some(first);
    while gui.alloy.camera_status(session).is_some() {
      if scanner.pending(tap.latest().map(|frame| frame.seq)) {
        if hold.is_none() {
          hold = Some(ops.in_flight("barcode scan"));
        }
      } else if hold.take().is_some() {
        latch.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(wake) = &wake {
          wake();
        }
      }
      tokio::time::sleep(std::time::Duration::from_millis(super::OPEN_POLL_MS)).await;
    }
  });
}

fn close_impl(ctx: Ctx<'_>, session: u64) {
  let state = ctx.userdata::<CameraPluginState>().expect("camera state");
  state.0.gui.alloy.close_camera(session);
  state.0.sessions.borrow_mut().remove(&session);
  state.0.barcode_handlers.borrow_mut().remove(&session);
  state.0.scanners.borrow_mut().remove(&session);
}

/// Register (or replace) the JS callback receiving decoded barcodes for a
/// session opened with a scan option. The callback's lifetime unifies with the
/// stored Persistent because this is a named generic fn, not a closure.
/// Register the session's barcode handler, and demand a frame: payloads
/// decoded before a handler existed wait in the session, and the next
/// `tick` delivers them.
fn set_barcode_impl<'js>(ctx: Ctx<'js>, session: u64, callback: Function<'js>) {
  let state = ctx.userdata::<CameraPluginState>().expect("camera state");
  state.0.barcode_handlers.borrow_mut().insert(session, Persistent::save(&ctx, callback));
  super::request_frame(&ctx);
}

/// One-shot scan of an RGBA8 pixel buffer (e.g. decodeImage output); returns
/// every decoded QR code as { data, format: "qr" }.
fn scan_image_impl<'js>(
  ctx: Ctx<'js>,
  data: TypedArray<'js, u8>,
  width: u32,
  height: u32,
) -> rquickjs::Result<Array<'js>> {
  let pixels = bytes_of(&ctx, &data, "scanImage")?;
  let expected = (width as usize) * (height as usize) * 4;
  if pixels.len() != expected {
    return Err(throw_str(&ctx, &format!("scanImage: expected {expected} RGBA8 bytes, got {}", pixels.len())));
  }

  let arr = Array::new(ctx.clone())?;
  for (i, content) in forge::barcode::scan_rgba(pixels, width, height).into_iter().enumerate() {
    let obj = Object::new(ctx.clone())?;
    define_field(&obj, "data", content)?;
    define_field(&obj, "format", "qr")?;
    define_element(&arr, i, obj)?;
  }
  Ok(arr)
}

/// Reject an open() promise with an Error carrying `msg`.
fn reject_with(ctx: &Ctx<'_>, reject: Persistent<Function<'static>>, msg: &str) {
  let (Ok(func), Ok(error)) = (reject.restore(ctx), Exception::from_message(ctx.clone(), msg)) else {
    return;
  };
  if let Err(e) = func.call::<_, ()>((error,)) {
    log::warn!("[camera] reject call failed: {e}");
  }
}

/// Per-frame hook (see `frame::advance`). Returns true when a camera
/// uploaded a new frame into its texture, so the caller can request a redraw.
pub(crate) fn tick(ctx: &Ctx<'_>) -> bool {
  let Some(state) = ctx.userdata::<CameraPluginState>() else {
    return false;
  };
  let uploaded = state.0.gui.alloy.pump_cameras();
  dispatch_barcodes(ctx, &state);

  let sessions: Vec<u64> = state.0.pending.borrow().keys().copied().collect();
  for session in sessions {
    match state.0.gui.alloy.camera_status(session) {
      Some(CameraStatus::Pending) => {}
      status => settle_open(ctx, &state, session, status),
    }
  }
  uploaded
}

/// Settle the open() promise of `session` with the status it left Pending
/// on: Ready resolves with the bound session object; Denied or Failed
/// close the session (a rejected open hands JS nothing to close: its
/// registry entry and its texture id go here, the device being released
/// already) and reject; None (closed meanwhile) rejects. A session already
/// settled (by the tick or the task, whichever came first) is a no-op.
fn settle_open(ctx: &Ctx<'_>, state: &CameraPluginState, session: u64, status: Option<CameraStatus>) {
  let Some(entry) = state.0.pending.borrow_mut().remove(&session) else {
    return;
  };
  match status {
    Some(CameraStatus::Ready { texture_id, width, height }) => {
      let settled = session_object(ctx.clone(), session, texture_id, width, height)
        .and_then(|obj| entry.resolve.restore(ctx)?.call::<_, ()>((obj,)));
      if let Err(e) = settled {
        log::warn!("[camera] resolve call failed: {e}");
      }
    }
    Some(CameraStatus::Denied) => {
      close_impl(ctx.clone(), session);
      reject_with(ctx, entry.reject, "camera permission denied");
    }
    Some(CameraStatus::Failed(message)) => {
      close_impl(ctx.clone(), session);
      reject_with(ctx, entry.reject, &message);
    }
    Some(CameraStatus::Pending) | None => reject_with(ctx, entry.reject, "camera closed"),
  }
}

/// The bound session object: `{ texture, width, height, close, onBarcode }`.
/// close()/onBarcode() are bound to the session so the raw handle never
/// crosses into JS; they reuse the helpers the global API did.
fn session_object(
  ctx: Ctx<'_>,
  session: u64,
  texture_id: u64,
  width: u32,
  height: u32,
) -> rquickjs::Result<Object<'_>> {
  let obj = Object::new(ctx.clone())?;
  define_field(&obj, "texture", texture_id)?;
  define_field(&obj, "width", width)?;
  define_field(&obj, "height", height)?;
  define_field(&obj, "close", Function::new(ctx.clone(), move |ctx: Ctx<'_>| close_impl(ctx, session))?)?;
  let on_barcode_fn = Function::new(ctx.clone(), move |callback: Function<'_>| {
    // Derive the Ctx from the callback so their lifetimes unify.
    let ctx = callback.ctx().clone();
    set_barcode_impl(ctx, session, callback);
  })?;
  define_field(&obj, "onBarcode", on_barcode_fn)?;
  Ok(obj)
}

/// Forward decoded barcodes to their session's JS callback as
/// `{ data, format: "qr" }`, dropping handlers of closed sessions.
fn dispatch_barcodes(ctx: &Ctx<'_>, state: &CameraPluginState) {
  if state.0.barcode_handlers.borrow().is_empty() {
    return;
  }
  let handlers: Vec<(u64, Persistent<Function<'static>>)> =
    state.0.barcode_handlers.borrow().iter().map(|(sid, f)| (*sid, f.clone())).collect();
  for (session, handler) in handlers {
    if state.0.gui.alloy.camera_status(session).is_none() {
      state.0.barcode_handlers.borrow_mut().remove(&session);
      continue;
    }
    let scanner = state.0.scanners.borrow().get(&session).cloned();
    for data in scanner.map(|scanner| scanner.take()).unwrap_or_default() {
      let call = || -> rquickjs::Result<()> {
        let obj = Object::new(ctx.clone())?;
        define_field(&obj, "data", data.as_str())?;
        define_field(&obj, "format", "qr")?;
        handler.clone().restore(ctx)?.call::<_, ()>((obj,))
      };
      if let Err(e) = call() {
        log::warn!("[camera] barcode callback failed: {e}");
      }
    }
  }
}

//! JS bindings for the glyph engine: `flux:font`, a thin marshaling layer
//! over `alloy::rendertree::text::glyphs::FontHandle`. A font handle is one
//! registered face at one weight and style, its explicit fallback chain,
//! and an atlas of cells of one kind keyed on (face, glyph); the app
//! prepares text over it (the engine shaper, every unit carrying its
//! glyphs), asks for the glyph cells it needs and samples the atlas texture
//! itself. Cells are made on the engine's worker thread, one job per face
//! of a request, and land in the atlas at `tick` (the per-frame hook, see
//! frame::advance), which also settles the `requestGlyphs` promises whose
//! glyphs have all arrived; a request is work in flight, so `settle` waits
//! for it.
//!
//! Every font this engine created is released with it (the plugin owns
//! what it opens): its atlas texture goes, the worker thread is joined.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use alloy::rendertree::text::glyphs::{
  CellJob, CellKind, CellWorker, FallbackChain, FontHandle, GlyphKey, Hint, JobPriority,
};
use alloy::rendertree::text::RunStyle;
use alloy::rendertree::Text;
use alloy::SamplerState;
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::Promise;
use rquickjs::{Ctx, Exception, FromJs, Function, JsLifetime, Object, Persistent, TypedArray, Value};

use crate::plugins::marshal::{elements_of, OptArg};

/// Texels per em of a distance-field atlas when the app names none: what
/// Godot's MSDF import samples at, sharp through the zoom range labels see.
const DEFAULT_MSDF_SIZE: f32 = 48.0;
/// The distance range of a distance-field atlas in texels when the app
/// names none (Godot's pixel range): room for an outline a few pixels wide.
const DEFAULT_MSDF_RANGE: f32 = 8.0;
/// The thread the engine's cells are made on.
const WORKER_NAME: &str = "flux-glyph-cells";
/// The largest atlas side a font grows to whatever the device takes: the
/// cell columns are Uint16Array, and on an atlas this side every texel
/// coordinate and every cell size, one as large as the whole side
/// included, is at most 65535 and holds exactly.
const MAX_COLUMN_SIDE: u32 = u16::MAX as u32;

fn throw_str(ctx: &Ctx<'_>, msg: &str) -> rquickjs::Error {
  rquickjs::Exception::throw_message(ctx, msg)
}

// A `requestGlyphs` promise waiting for its glyphs. The work in flight is
// the job on the worker: its hold travels with the job and ends when the
// cells are made, which also latches a frame request and wakes the loop,
// so the tick that lands the cells and settles this runs next - in the
// client, and in a headless host that steps a frame only once nothing is
// in flight and one is demanded.
struct PendingRequest {
  font: u64,
  glyphs: Vec<GlyphKey>,
  resolve: Persistent<Function<'static>>,
  reject: Persistent<Function<'static>>,
}

struct Inner {
  gui: Rc<super::Gui>,
  /// None when the thread could not start; requests then reject.
  worker: Option<CellWorker>,
  fonts: RefCell<HashMap<u64, FontHandle>>,
  next_id: std::cell::Cell<u64>,
  /// The worker jobs in flight, by job id: the font and the face (an
  /// index into its faces) their cells land under.
  jobs: RefCell<HashMap<u64, (u64, usize)>>,
  next_job: std::cell::Cell<u64>,
  pending: RefCell<Vec<PendingRequest>>,
}

impl Drop for Inner {
  // Engine teardown: the app's handles died with it, so nothing else will
  // ever destroy its fonts. The worker joins when the field drops.
  fn drop(&mut self) {
    for handle in self.fonts.get_mut().values_mut() {
      handle.destroy(&self.gui.alloy);
    }
  }
}

#[derive(Clone, JsLifetime)]
struct FontPluginState(#[qjs(skip_trace)] Rc<Inner>);

fn state(ctx: &Ctx<'_>) -> Rc<Inner> {
  ctx.userdata::<FontPluginState>().expect("font state userdata").0.clone()
}

/// Store the font plugin state in userdata. Runs at engine init (before any
/// module import) so `FontModule::evaluate` and the per-frame `tick` can
/// read it. The `flux:font` module surface is registered separately via
/// `module`.
pub(crate) fn store_state(ctx: &Ctx<'_>) {
  let worker = match CellWorker::spawn(WORKER_NAME) {
    Ok(worker) => Some(worker),
    Err(e) => {
      log::warn!("[font] glyph worker did not start: {e}; glyph requests will reject");
      None
    }
  };
  ctx
    .store_userdata(FontPluginState(Rc::new(Inner {
      gui: super::gui(ctx),
      worker,
      fonts: RefCell::new(HashMap::new()),
      next_id: std::cell::Cell::new(1),
      jobs: RefCell::new(HashMap::new()),
      next_job: std::cell::Cell::new(1),
      pending: RefCell::new(Vec::new()),
    })))
    .expect("store font state");
}

/// The `flux:font` module.
pub struct FontModule;

impl ModuleDef for FontModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare("createFont")?;
    decl.declare("destroyFont")?;
    decl.declare("fontAtlas")?;
    decl.declare("prepareText")?;
    decl.declare("requestGlyphs")?;
    decl.declare("glyphCells")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    exports.export("createFont", Function::new(ctx.clone(), create_font)?)?;
    exports.export("destroyFont", Function::new(ctx.clone(), destroy_font)?)?;
    exports.export("fontAtlas", Function::new(ctx.clone(), font_atlas)?)?;
    exports.export("prepareText", Function::new(ctx.clone(), prepare_text)?)?;
    exports.export("requestGlyphs", Function::new(ctx.clone(), request_glyphs)?)?;
    exports.export("glyphCells", Function::new(ctx.clone(), glyph_cells)?)?;
    Ok(())
  }
}

// The face options (fontFamily, fontSize, fontWeight, fontStyle,
// fontStretch, letterSpacing, lineHeight) through the JSX decoders onto a
// Text, then its run style:
// one parser for the whole runtime's font vocabulary.
fn run_style<'js>(ctx: &Ctx<'js>, options: Option<&Object<'js>>) -> rquickjs::Result<RunStyle> {
  let mut node = Text::default();
  if let Some(opts) = options {
    super::tree::apply_font_options(ctx, &mut node, opts)?;
  }
  Ok(node.run_style())
}

fn create_font<'js>(ctx: Ctx<'js>, face: OptArg<Object<'js>>, options: OptArg<Object<'js>>) -> rquickjs::Result<u64> {
  let style = run_style(&ctx, face.0.as_ref())?;
  let mut cells = "msdf".to_string();
  let mut size: Option<f32> = None;
  let mut range: Option<f32> = None;
  let mut mipmap: Option<bool> = None;
  let mut label: Option<String> = None;
  let mut hint = Hint::Off;
  let mut fallback: Option<Vec<String>> = None;
  let mut registered = false;
  if let Some(opts) = options.0 {
    if let Some(value) = opts.get::<_, Option<String>>("cells")? {
      cells = value;
    }
    size = opts.get("size")?;
    range = opts.get("range")?;
    mipmap = opts.get("mipmap")?;
    label = opts.get("label")?;
    let value: rquickjs::Value<'js> = opts.get("hint")?;
    if !value.is_undefined() {
      hint = super::tree::hint_mode(&value)
        .ok_or_else(|| throw_str(&ctx, &format!("createFont: hint {}", super::tree::HINT_VALUES)))?;
    }
    let value: Value<'js> = opts.get("fallback")?;
    if value.as_string().is_some_and(|s| s.to_string().ok().as_deref() == Some("registered")) {
      registered = true;
    } else if !value.is_undefined() {
      fallback = Some(
        Vec::<String>::from_js(&ctx, value)
          .map_err(|_| throw_str(&ctx, "createFont: fallback must be \"registered\" or an array of family names"))?,
      );
    }
  }
  let chain = match (&fallback, registered) {
    (Some(names), _) => FallbackChain::Names(names),
    (None, true) => FallbackChain::Registered,
    (None, false) => FallbackChain::None,
  };
  let kind = match cells.as_str() {
    // A mask atlas is drawn 1:1, so its cells are the face's own size.
    "mask" => CellKind::Mask { ppem: size.unwrap_or(style.font_size) },
    "msdf" => CellKind::Msdf { ppem: size.unwrap_or(DEFAULT_MSDF_SIZE), range: range.unwrap_or(DEFAULT_MSDF_RANGE) },
    other => return Err(throw_str(&ctx, &format!("createFont: unknown cells kind '{other}' (mask or msdf)"))),
  };
  if !(kind.ppem() > 0.0 && kind.ppem().is_finite()) {
    return Err(throw_str(&ctx, &format!("createFont: size must be a positive number, got {}", kind.ppem())));
  }
  let st = state(&ctx);
  let max_side = st.gui.alloy.gpu_limits().max_texture_size.min(MAX_COLUMN_SIDE);
  let mut handle = FontHandle::new(&st.gui.platform.glyphs(), style, kind, hint, chain, max_side)
    .map_err(|e| throw_str(&ctx, &format!("createFont: {e}")))?;
  let sampler = SamplerState {
    // A distance field is sampled at every zoom, so it minifies through a
    // chain by default; a mask is drawn 1:1.
    mipmap: mipmap.unwrap_or(matches!(kind, CellKind::Msdf { .. })),
    ..SamplerState::default()
  };
  let id = st.next_id.get();
  let label = label.unwrap_or_else(|| format!("font-{id}"));
  handle.create_texture(&st.gui.alloy, sampler, &label).map_err(|e| throw_str(&ctx, &format!("createFont: {e}")))?;
  st.next_id.set(id + 1);
  st.fonts.borrow_mut().insert(id, handle);
  Ok(id)
}

fn destroy_font(ctx: Ctx<'_>, font: u64) {
  let st = state(&ctx);
  let removed = st.fonts.borrow_mut().remove(&font);
  if let Some(mut handle) = removed {
    handle.destroy(&st.gui.alloy);
  }
  // Requests on it settle at the next tick (rejected: the font is gone),
  // and its jobs land as nothing.
}

fn font_atlas(ctx: Ctx<'_>, font: u64) -> rquickjs::Result<Object<'_>> {
  let st = state(&ctx);
  let fonts = st.fonts.borrow();
  let handle = fonts.get(&font).ok_or_else(|| throw_str(&ctx, &format!("fontAtlas: unknown font {font}")))?;
  let texture = handle.texture().ok_or_else(|| throw_str(&ctx, &format!("fontAtlas: font {font} has no texture")))?;
  let (width, height) = handle.size();
  let obj = Object::new(ctx.clone())?;
  obj.set("texture", texture)?;
  obj.set("width", width)?;
  obj.set("height", height)?;
  obj.set("fontSize", handle.style().font_size)?;
  obj.set("faces", handle.families().to_vec())?;
  let hint = match handle.hint() {
    Hint::Off => "off",
    Hint::Light => "light",
    Hint::Full => "full",
  };
  obj.set("hint", hint)?;
  match handle.kind() {
    CellKind::Mask { ppem } => {
      obj.set("cells", "mask")?;
      obj.set("size", ppem)?;
      obj.set("range", 0.0f32)?;
    }
    CellKind::Msdf { ppem, range } => {
      obj.set("cells", "msdf")?;
      obj.set("size", ppem)?;
      obj.set("range", range)?;
    }
  }
  Ok(obj)
}

fn prepare_text<'js>(
  ctx: Ctx<'js>,
  font: u64,
  text: String,
  options: OptArg<Object<'js>>,
) -> rquickjs::Result<Object<'js>> {
  let st = state(&ctx);
  let mut style: RunStyle = {
    let fonts = st.fonts.borrow();
    let handle = fonts.get(&font).ok_or_else(|| throw_str(&ctx, &format!("prepareText: unknown font {font}")))?;
    handle.style().clone()
  };
  let mut carets = false;
  if let Some(opts) = options.0 {
    if let Some(size) = opts.get::<_, Option<f32>>("fontSize")? {
      if !(size > 0.0 && size.is_finite()) {
        return Err(throw_str(&ctx, &format!("prepareText: fontSize must be a positive number, got {size}")));
      }
      style.font_size = size;
    }
    if let Some(line_height) = opts.get::<_, Option<f32>>("lineHeight")? {
      if !(line_height >= 0.0 && line_height.is_finite()) {
        return Err(throw_str(
          &ctx,
          &format!("prepareText: lineHeight must be a non-negative multiplier, got {line_height}"),
        ));
      }
      style.line_height = line_height;
    }
    if let Some(letter_spacing) = opts.get::<_, Option<f32>>("letterSpacing")? {
      if !letter_spacing.is_finite() {
        return Err(throw_str(
          &ctx,
          &format!("prepareText: letterSpacing must be a finite number, got {letter_spacing}"),
        ));
      }
      style.letter_spacing = letter_spacing;
    }
    carets = opts.get::<_, bool>("carets").unwrap_or(false);
  }
  let mut columns = {
    let fonts = st.fonts.borrow();
    let handle = fonts.get(&font).ok_or_else(|| throw_str(&ctx, &format!("prepareText: unknown font {font}")))?;
    handle
      .prepare(&st.gui.platform, &text, &style, carets)
      .map_err(|e| throw_str(&ctx, &format!("prepareText: {e}")))?
  };
  // The face column is this module's: flux:rendertree's prepareText has
  // none. A face index is below the registered face count.
  let faces: Vec<u16> = columns
    .glyphs
    .as_mut()
    .map(|t| std::mem::take(&mut t.face).into_iter().map(|f| f as u16).collect())
    .unwrap_or_default();
  let prepared = super::tree::prepared_to_js(&ctx, text, columns)?;
  let glyphs: Object<'js> = prepared.get("glyphs")?;
  glyphs.set("face", TypedArray::<u16>::new(ctx.clone(), faces)?)?;
  Ok(prepared)
}

// An array-like argument of integers in 0..65535: a Uint16Array (what
// prepareText's columns are), read in place where it is used, or any other
// array-like, decoded here. Decoded before the fonts are borrowed: reading
// a plain array's elements may run the app's JS.
enum U16s<'js> {
  Typed(TypedArray<'js, u16>),
  Plain(Vec<u16>),
}

impl<'js> U16s<'js> {
  fn of(ctx: &Ctx<'js>, api: &str, what: &str, value: Value<'js>) -> rquickjs::Result<Self> {
    if let Ok(array) = TypedArray::<u16>::from_js(ctx, value.clone()) {
      return Ok(U16s::Typed(array));
    }
    let fail = || throw_str(ctx, &format!("{api}: {what} must be an array or typed array of integers in 0..65535"));
    let length = |n: f64| (n.fract() == 0.0 && n >= 0.0 && n <= u32::MAX as f64).then_some(n as u32);
    let entry = |n: f64| (n.fract() == 0.0 && n >= 0.0 && n <= u16::MAX as f64).then_some(n as u16);
    let object = value.into_object().ok_or_else(fail)?;
    let count = object.get::<_, f64>("length").ok().and_then(length).ok_or_else(fail)?;
    let entries = (0..count).map(|i| object.get::<_, f64>(i).ok().and_then(entry).ok_or_else(fail));
    Ok(U16s::Plain(entries.collect::<rquickjs::Result<Vec<u16>>>()?))
  }

  // The entries: a typed array's, borrowed while no JS runs.
  fn slice<'a>(&'a self, ctx: &Ctx<'js>, api: &str) -> rquickjs::Result<&'a [u16]> {
    match self {
      U16s::Typed(array) => elements_of(ctx, array, api),
      U16s::Plain(entries) => Ok(entries),
    }
  }
}

// The (face, glyph) pairs of two parallel array-like arguments, checked by
// the font.
fn glyph_keys<'js>(
  ctx: &Ctx<'js>,
  api: &str,
  handle: &FontHandle,
  faces: &U16s<'js>,
  glyphs: &U16s<'js>,
) -> rquickjs::Result<Vec<GlyphKey>> {
  let (faces, glyphs) = (faces.slice(ctx, api)?, glyphs.slice(ctx, api)?);
  handle.keys(faces, glyphs).map_err(|e| throw_str(ctx, &format!("{api}: {e}")))
}

fn request_glyphs<'js>(
  ctx: Ctx<'js>,
  font: u64,
  faces: Value<'js>,
  glyphs: Value<'js>,
) -> rquickjs::Result<Promise<'js>> {
  let faces = U16s::of(&ctx, "requestGlyphs", "faces", faces)?;
  let glyphs = U16s::of(&ctx, "requestGlyphs", "glyphs", glyphs)?;
  let st = state(&ctx);
  let (promise, resolve, reject) = Promise::new(&ctx)?;
  let (keys, submitted) = {
    let mut fonts = st.fonts.borrow_mut();
    let handle = fonts.get_mut(&font).ok_or_else(|| throw_str(&ctx, &format!("requestGlyphs: unknown font {font}")))?;
    let keys = glyph_keys(&ctx, "requestGlyphs", handle, &faces, &glyphs)?;
    let requests = handle.requests(&st.gui.platform.glyphs(), &keys);
    let mut submitted = true;
    for face_request in requests {
      // Each job holds the engine until its cells are made; the latch and
      // the wake bring the frame that lands them, and go first, so
      // whoever the hold's end releases finds the frame demanded. A request
      // over several faces is several jobs, and settles once the last
      // one's cells landed.
      let hold = crate::pending::PendingOps::of(&ctx).in_flight("glyph cells");
      let latch = st.gui.platform.frame_request_handle();
      let wake = st.gui.alloy.frame_wake();
      let done: Box<dyn FnOnce() + Send> = Box::new(move || {
        latch.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(wake) = &wake {
          wake();
        }
        drop(hold);
      });
      let job_id = st.next_job.get();
      st.next_job.set(job_id + 1);
      let face = face_request.face;
      let glyphs = face_request.request.glyphs.clone();
      let job = CellJob {
        owner: job_id,
        bytes: face_request.bytes,
        styles: face_request.styles,
        request: face_request.request,
        priority: JobPriority::Needed,
        done: Some(done),
      };
      if st.worker.as_ref().is_some_and(|w| w.submit(job)) {
        st.jobs.borrow_mut().insert(job_id, (font, face));
        handle.mark_requested(face, &glyphs);
      } else {
        submitted = false;
      }
    }
    (keys, submitted)
  };
  if !submitted {
    let error = Exception::from_message(ctx.clone(), "requestGlyphs: the glyph worker is not running")?;
    reject.call::<_, ()>((error,))?;
    return Ok(promise);
  }
  st.pending.borrow_mut().push(PendingRequest {
    font,
    glyphs: keys,
    resolve: Persistent::save(&ctx, resolve),
    reject: Persistent::save(&ctx, reject),
  });
  // Already-made glyphs settle now rather than a frame later.
  settle_pending(&ctx, &st);
  Ok(promise)
}

fn glyph_cells<'js>(ctx: Ctx<'js>, font: u64, faces: Value<'js>, glyphs: Value<'js>) -> rquickjs::Result<Object<'js>> {
  let faces = U16s::of(&ctx, "glyphCells", "faces", faces)?;
  let glyphs = U16s::of(&ctx, "glyphCells", "glyphs", glyphs)?;
  let st = state(&ctx);
  let fonts = st.fonts.borrow();
  let handle = fonts.get(&font).ok_or_else(|| throw_str(&ctx, &format!("glyphCells: unknown font {font}")))?;
  let keys = glyph_keys(&ctx, "glyphCells", handle, &faces, &glyphs)?;
  cell_columns(&ctx, handle, &keys)
}

// The cells of `keys` as columns parallel to them: `ready` 1 where the cell
// is in the atlas, its rect `x`, `y`, `width`, `height` (texels, exact in
// u16 under MAX_COLUMN_SIDE) and its bearings `left`, `top`; 0 in every
// column for a glyph not in the atlas.
fn cell_columns<'js>(ctx: &Ctx<'js>, handle: &FontHandle, keys: &[GlyphKey]) -> rquickjs::Result<Object<'js>> {
  let n = keys.len();
  let mut ready = vec![0u8; n];
  let (mut x, mut y, mut width, mut height) = (vec![0u16; n], vec![0u16; n], vec![0u16; n], vec![0u16; n]);
  let (mut left, mut top) = (vec![0i32; n], vec![0i32; n]);
  for (i, key) in keys.iter().enumerate() {
    let Some(placement) = handle.placement(key.face, key.glyph) else { continue };
    ready[i] = 1;
    x[i] = placement.x as u16;
    y[i] = placement.y as u16;
    width[i] = placement.width as u16;
    height[i] = placement.height as u16;
    left[i] = placement.left;
    top[i] = placement.top;
  }
  let obj = Object::new(ctx.clone())?;
  obj.set("ready", TypedArray::<u8>::new(ctx.clone(), ready)?)?;
  obj.set("x", TypedArray::<u16>::new(ctx.clone(), x)?)?;
  obj.set("y", TypedArray::<u16>::new(ctx.clone(), y)?)?;
  obj.set("width", TypedArray::<u16>::new(ctx.clone(), width)?)?;
  obj.set("height", TypedArray::<u16>::new(ctx.clone(), height)?)?;
  obj.set("left", TypedArray::<i32>::new(ctx.clone(), left)?)?;
  obj.set("top", TypedArray::<i32>::new(ctx.clone(), top)?)?;
  Ok(obj)
}

/// Reject a request's promise with an Error carrying `msg`.
fn reject_with(ctx: &Ctx<'_>, reject: Persistent<Function<'static>>, msg: &str) {
  let (Ok(func), Ok(error)) = (reject.restore(ctx), Exception::from_message(ctx.clone(), msg)) else {
    return;
  };
  if let Err(e) = func.call::<_, ()>((error,)) {
    log::warn!("[font] reject call failed: {e}");
  }
}

// Settle every pending request whose glyphs are all placed or failed. The
// cell columns are built before the fonts borrow ends and the resolve runs:
// the callback may call back into this module.
fn settle_pending(ctx: &Ctx<'_>, st: &Rc<Inner>) {
  if st.pending.borrow().is_empty() {
    return;
  }
  let pending = std::mem::take(&mut *st.pending.borrow_mut());
  for request in pending {
    enum Outcome<'js> {
      Wait,
      Gone,
      Ready(Object<'js>),
    }
    let outcome = {
      let fonts = st.fonts.borrow();
      match fonts.get(&request.font) {
        None => Outcome::Gone,
        Some(handle) => {
          if handle.settled(&request.glyphs) {
            match cell_columns(ctx, handle, &request.glyphs) {
              Ok(array) => Outcome::Ready(array),
              Err(e) => {
                log::warn!("[font] building a cells result failed: {e}");
                Outcome::Wait
              }
            }
          } else {
            Outcome::Wait
          }
        }
      }
    };
    match outcome {
      Outcome::Wait => st.pending.borrow_mut().push(request),
      Outcome::Gone => reject_with(ctx, request.reject, "requestGlyphs: the font was destroyed"),
      Outcome::Ready(array) => {
        let settle = || -> rquickjs::Result<()> { request.resolve.restore(ctx)?.call::<_, ()>((array,)) };
        if let Err(e) = settle() {
          log::warn!("[font] resolve call failed: {e}");
        }
      }
    }
  }
}

/// Per-frame hook (see `frame::advance`): land the cells the worker made
/// in their atlases, upload, and settle the requests they complete.
/// Returns true when an atlas texture changed, so the caller requests a
/// redraw.
pub(crate) fn tick(ctx: &Ctx<'_>) -> bool {
  let Some(state) = ctx.userdata::<FontPluginState>() else {
    return false;
  };
  let st = &state.0;
  let done = st.worker.as_ref().map(|w| w.drain()).unwrap_or_default();
  let mut uploaded = false;
  if !done.is_empty() {
    let mut fonts = st.fonts.borrow_mut();
    let mut changed = HashSet::new();
    for batch in done {
      let Some((font, face)) = st.jobs.borrow_mut().remove(&batch.owner) else {
        continue;
      };
      // A font destroyed while its cells were in the making: nothing to land.
      let Some(handle) = fonts.get_mut(&font) else {
        continue;
      };
      handle.land(face, batch);
      changed.insert(font);
    }
    for id in changed {
      let Some(handle) = fonts.get_mut(&id) else {
        continue;
      };
      match handle.flush(&st.gui.alloy) {
        Ok(sent) => uploaded |= sent,
        Err(e) => log::warn!("[font] atlas upload failed: {e}"),
      }
    }
  }
  settle_pending(ctx, st);
  uploaded
}

//! JS bindings for the glyph engine: `flux:font`, a thin marshaling layer
//! over `alloy::rendertree::text::glyphs::FontHandle`. A font handle is one
//! registered face at one weight and style, its explicit fallback chain,
//! and an atlas of cells of one kind keyed on (face, glyph); the app
//! prepares text over it (the engine shaper, every unit carrying its
//! glyphs), asks for the glyph cells it needs and samples the atlas texture
//! itself. Cells are made on the engine's worker thread, in jobs of at most
//! REQUEST_CHUNK glyphs of one face each, and land in the atlas at `tick` (the per-frame hook, see
//! frame::advance), which also settles the `requestGlyphs` promises whose
//! glyphs have all arrived; a request is work in flight, so `settle` waits
//! for it.
//!
//! At its cap (`maxSide`) the atlas evicts the cells nobody holds: the app
//! holds what it draws (`holdGlyphs`, `releaseGlyphs`), and a request holds
//! its own glyphs from submit until it settles, so a cell cannot go between
//! landing and its promise. `fontAtlas` reports `moves`, which grows on
//! every move of the cells (a growth or an eviction repack alike), and
//! `glyphCells` a `state` per glyph. The policy is the handle's
//! (`FontHandle`); this module marshals it.
//!
//! Cells land per request: a request's batches (its jobs, every chunk of
//! every face) wait until its last job is done and land together in that tick, which then
//! settles it. So every move of the cells is reported by a request
//! settling in the same frame, and an app that re-reads its placements
//! when `moves` changed at a settle never draws from moved cells. A
//! request whose glyph rides on an earlier request's job (already in the
//! making, so not submitted again) sees that request land first: the
//! worker runs the jobs in submission order on one thread, so the earlier
//! request's last job is done before the later request's last job. A
//! submit fails only once the worker thread is gone: the request rejects,
//! and a job of it submitted before comes back only if it was done before
//! the thread went, landing in a frame that settles nothing.
//!
//! A request is several jobs, so a `destroyFont` or an engine teardown
//! waits for one chunk at most: `destroyFont` cancels its font's queued
//! jobs (their engine holds end, nothing of them lands, and its pending
//! requests reject at the next tick), and a teardown drops every queued
//! job when the worker is dropped.
//!
//! Every font this engine created is released with it (the plugin owns
//! what it opens): its atlas texture goes, the worker thread is joined.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use alloy::rendertree::text::glyphs::{
  CellJob, CellKind, CellRequest, CellState, CellWorker, CellsDone, FallbackChain, FontHandle, FontSet, GlyphKey, Hint,
  JobPriority, WARM_CHUNK,
};
use alloy::rendertree::text::RunStyle;
use alloy::rendertree::Text;
use alloy::SamplerState;
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::Promise;
use rquickjs::{Ctx, Exception, FromJs, Function, JsLifetime, Object, Persistent, TypedArray, Value};

use crate::plugins::marshal::{define_field, elements_of, JsArray, OptArg};

/// Texels per em of a distance-field atlas when the app names none: what
/// Godot's MSDF import samples at, sharp through the zoom range labels see.
const DEFAULT_MSDF_SIZE: f32 = 48.0;
/// The distance range of a distance-field atlas in texels when the app
/// names none (Godot's pixel range): room for an outline a few pixels wide.
const DEFAULT_MSDF_RANGE: f32 = 8.0;
/// The thread the engine's cells are made on.
const WORKER_NAME: &str = "flux-glyph-cells";
/// Glyphs per worker job of a request: the text atlas's warm chunk, for
/// the same reason. The worker runs a job whole, so a chunk bounds what a
/// destroy or a teardown waits for, and a needed job of another request
/// queues behind one chunk, not behind a whole large request.
const REQUEST_CHUNK: usize = WARM_CHUNK;
/// The largest atlas side a font grows to whatever the device takes: the
/// cell columns are Uint16Array, and on an atlas this side every texel
/// coordinate and every cell size, one as large as the whole side
/// included, is at most 65535 and holds exactly.
const MAX_COLUMN_SIDE: u32 = u16::MAX as u32;

// The `state` column of `glyphCells`, the JS encoding of `CellState`: the
// numbers are the surface flux-types documents.
/// Not asked for, or evicted since.
const STATE_ABSENT: u8 = 0;
/// In the atlas.
const STATE_READY: u8 = 1;
/// Asked for, not made yet.
const STATE_PENDING: u8 = 2;
/// Nothing to make (no outline, no such id).
const STATE_MISSING: u8 = 3;
/// The atlas is full at its cap with nothing to evict.
const STATE_FULL: u8 = 4;
/// The registered fonts changed since the font was created.
const STATE_STALE: u8 = 5;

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

// The batches of one request's jobs, held until its last job is done so
// they land in one tick (see the module header).
struct Landing {
  font: u64,
  /// Jobs of the request not done yet.
  left: usize,
  /// The face and the cells of every job done so far.
  batches: Vec<(usize, CellsDone)>,
}

struct Inner {
  gui: Rc<super::Gui>,
  /// None when the thread could not start; requests then reject.
  worker: Option<CellWorker>,
  fonts: RefCell<HashMap<u64, FontHandle>>,
  next_id: std::cell::Cell<u64>,
  /// The worker jobs in flight, by job id: the font, the face (an index
  /// into its faces) their cells land under, and the request they belong to.
  jobs: RefCell<HashMap<u64, (u64, usize, u64)>>,
  next_job: std::cell::Cell<u64>,
  /// The requests with jobs in flight, by request id.
  landings: RefCell<HashMap<u64, Landing>>,
  next_request: std::cell::Cell<u64>,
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
      landings: RefCell::new(HashMap::new()),
      next_request: std::cell::Cell::new(1),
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
    decl.declare("holdGlyphs")?;
    decl.declare("releaseGlyphs")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    exports.export("createFont", Function::new(ctx.clone(), create_font)?)?;
    exports.export("destroyFont", Function::new(ctx.clone(), destroy_font)?)?;
    exports.export("fontAtlas", Function::new(ctx.clone(), font_atlas)?)?;
    exports.export("prepareText", Function::new(ctx.clone(), prepare_text)?)?;
    exports.export("requestGlyphs", Function::new(ctx.clone(), request_glyphs)?)?;
    exports.export("glyphCells", Function::new(ctx.clone(), glyph_cells)?)?;
    exports.export("holdGlyphs", Function::new(ctx.clone(), hold_glyphs)?)?;
    exports.export("releaseGlyphs", Function::new(ctx.clone(), release_glyphs)?)?;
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
  let mut max_side: Option<f64> = None;
  if let Some(opts) = options.0 {
    if let Some(value) = opts.get::<_, Option<String>>("cells")? {
      cells = value;
    }
    size = opts.get("size")?;
    range = opts.get("range")?;
    mipmap = opts.get("mipmap")?;
    label = opts.get("label")?;
    let value: Value<'js> = opts.get("maxSide")?;
    if !value.is_undefined() {
      let side = value.as_number().filter(|n| n.is_finite() && n.fract() == 0.0 && *n > 0.0).ok_or_else(|| {
        let shown = value.as_number().map_or_else(|| value.type_name().to_string(), |n| n.to_string());
        throw_str(&ctx, &format!("createFont: maxSide must be a positive integer, got {shown}"))
      })?;
      max_side = Some(side);
    }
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
  let limit = st.gui.alloy.gpu_limits().max_texture_size.min(MAX_COLUMN_SIDE);
  // Above the limit clamps to it; the cast saturates a huge integer.
  let max_side = max_side.map_or(limit, |side| (side as u32).min(limit));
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
  // Its queued jobs are dropped unmade (their holds end); one already
  // running comes back to no job and lands as nothing. Requests on it
  // settle at the next tick, rejected: the font is gone.
  let cancelled: Vec<u64> =
    st.jobs.borrow().iter().filter(|(_, (owner, _, _))| *owner == font).map(|(job, _)| *job).collect();
  if let Some(worker) = &st.worker {
    worker.cancel_owners(&cancelled);
  }
  st.jobs.borrow_mut().retain(|_, (owner, _, _)| *owner != font);
  st.landings.borrow_mut().retain(|_, landing| landing.font != font);
}

fn font_atlas(ctx: Ctx<'_>, font: u64) -> rquickjs::Result<Object<'_>> {
  let st = state(&ctx);
  let fonts = st.fonts.borrow();
  let handle = fonts.get(&font).ok_or_else(|| throw_str(&ctx, &format!("fontAtlas: unknown font {font}")))?;
  let texture = handle.texture().ok_or_else(|| throw_str(&ctx, &format!("fontAtlas: font {font} has no texture")))?;
  let (width, height) = handle.size();
  let obj = Object::new(ctx.clone())?;
  define_field(&obj, "texture", texture)?;
  define_field(&obj, "width", width)?;
  define_field(&obj, "height", height)?;
  // A count of moves; f64 is exact far past any count a font reaches.
  define_field(&obj, "moves", handle.moves() as f64)?;
  define_field(&obj, "maxSide", handle.max_side())?;
  define_field(&obj, "fontSize", handle.style().font_size)?;
  define_field(&obj, "faces", JsArray(handle.families().to_vec()))?;
  let hint = match handle.hint() {
    Hint::Off => "off",
    Hint::Light => "light",
    Hint::Full => "full",
  };
  define_field(&obj, "hint", hint)?;
  match handle.kind() {
    CellKind::Mask { ppem } => {
      define_field(&obj, "cells", "mask")?;
      define_field(&obj, "size", ppem)?;
      define_field(&obj, "range", 0.0f32)?;
    }
    CellKind::Msdf { ppem, range } => {
      define_field(&obj, "cells", "msdf")?;
      define_field(&obj, "size", ppem)?;
      define_field(&obj, "range", range)?;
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
      if !(size >= 0.0 && size.is_finite()) {
        return Err(throw_str(&ctx, &format!("prepareText: fontSize must be a non-negative number, got {size}")));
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
    carets = opts.get::<_, Value<'js>>("carets")?.as_bool().unwrap_or(false);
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
  define_field(&glyphs, "face", TypedArray::<u16>::new(ctx.clone(), faces)?)?;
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
    // A length or entry that is no number fails; a getter that throws throws.
    let count = object.get::<_, Value<'js>>("length")?.as_number().and_then(length).ok_or_else(fail)?;
    let entries = (0..count).map(|i| object.get::<_, Value<'js>>(i)?.as_number().and_then(entry).ok_or_else(fail));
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
    // The request holds its glyphs until it settles (`settle_pending`
    // releases them), so none is evicted between landing and its promise.
    handle.hold(&keys);
    let requests = handle.requests(&st.gui.platform.glyphs(), &keys);
    let request_id = st.next_request.get();
    st.next_request.set(request_id + 1);
    let mut submitted = true;
    for face_request in requests {
      let face = face_request.face;
      for chunk in face_request.request.glyphs.chunks(REQUEST_CHUNK) {
        // Each job holds the engine until its cells are made; the latch
        // and the wake bring the frame that lands them, and go first, so
        // whoever the hold's end releases finds the frame demanded. A
        // request is several jobs (a chunk of a face each), whose cells
        // land together once the last one is done (see the module header).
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
        let job = CellJob {
          owner: job_id,
          bytes: face_request.bytes.clone(),
          styles: face_request.styles.clone(),
          request: CellRequest { glyphs: chunk.to_vec(), ..face_request.request.clone() },
          priority: JobPriority::Needed,
          done: Some(done),
        };
        if st.worker.as_ref().is_some_and(|w| w.submit(job)) {
          st.jobs.borrow_mut().insert(job_id, (font, face, request_id));
          let mut landings = st.landings.borrow_mut();
          let landing = landings.entry(request_id).or_insert(Landing { font, left: 0, batches: Vec::new() });
          landing.left += 1;
          handle.mark_requested(face, chunk);
        } else {
          submitted = false;
        }
      }
    }
    (keys, submitted)
  };
  if !submitted {
    if let Some(handle) = st.fonts.borrow_mut().get_mut(&font) {
      handle.release(&keys);
    }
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
  let registered = st.gui.platform.glyphs();
  cell_columns(&ctx, handle, &registered, &keys)
}

fn hold_glyphs<'js>(ctx: Ctx<'js>, font: u64, faces: Value<'js>, glyphs: Value<'js>) -> rquickjs::Result<()> {
  let faces = U16s::of(&ctx, "holdGlyphs", "faces", faces)?;
  let glyphs = U16s::of(&ctx, "holdGlyphs", "glyphs", glyphs)?;
  let st = state(&ctx);
  let mut fonts = st.fonts.borrow_mut();
  let handle = fonts.get_mut(&font).ok_or_else(|| throw_str(&ctx, &format!("holdGlyphs: unknown font {font}")))?;
  let keys = glyph_keys(&ctx, "holdGlyphs", handle, &faces, &glyphs)?;
  handle.hold(&keys);
  Ok(())
}

fn release_glyphs<'js>(ctx: Ctx<'js>, font: u64, faces: Value<'js>, glyphs: Value<'js>) -> rquickjs::Result<()> {
  let faces = U16s::of(&ctx, "releaseGlyphs", "faces", faces)?;
  let glyphs = U16s::of(&ctx, "releaseGlyphs", "glyphs", glyphs)?;
  let st = state(&ctx);
  let mut fonts = st.fonts.borrow_mut();
  let handle = fonts.get_mut(&font).ok_or_else(|| throw_str(&ctx, &format!("releaseGlyphs: unknown font {font}")))?;
  let keys = glyph_keys(&ctx, "releaseGlyphs", handle, &faces, &glyphs)?;
  handle.release(&keys);
  Ok(())
}

// The cells of `keys` as columns parallel to them: `state` (the STATE_*
// encoding, over `fonts` for the stale check), `ready` 1 where the cell is
// in the atlas, its rect `x`, `y`, `width`, `height` (texels, exact in u16
// under MAX_COLUMN_SIDE) and its bearings `left`, `top`; 0 in every column
// but `state` for a glyph not in the atlas.
fn cell_columns<'js>(
  ctx: &Ctx<'js>,
  handle: &FontHandle,
  fonts: &FontSet,
  keys: &[GlyphKey],
) -> rquickjs::Result<Object<'js>> {
  let n = keys.len();
  let mut ready = vec![0u8; n];
  let mut states = vec![STATE_ABSENT; n];
  let (mut x, mut y, mut width, mut height) = (vec![0u16; n], vec![0u16; n], vec![0u16; n], vec![0u16; n]);
  let (mut left, mut top) = (vec![0i32; n], vec![0i32; n]);
  for (i, key) in keys.iter().enumerate() {
    states[i] = match handle.state(fonts, key.face, key.glyph) {
      CellState::Absent => STATE_ABSENT,
      CellState::Ready => STATE_READY,
      CellState::Pending => STATE_PENDING,
      CellState::Missing => STATE_MISSING,
      CellState::Full => STATE_FULL,
      CellState::Stale => STATE_STALE,
    };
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
  define_field(&obj, "state", TypedArray::<u8>::new(ctx.clone(), states)?)?;
  define_field(&obj, "ready", TypedArray::<u8>::new(ctx.clone(), ready)?)?;
  define_field(&obj, "x", TypedArray::<u16>::new(ctx.clone(), x)?)?;
  define_field(&obj, "y", TypedArray::<u16>::new(ctx.clone(), y)?)?;
  define_field(&obj, "width", TypedArray::<u16>::new(ctx.clone(), width)?)?;
  define_field(&obj, "height", TypedArray::<u16>::new(ctx.clone(), height)?)?;
  define_field(&obj, "left", TypedArray::<i32>::new(ctx.clone(), left)?)?;
  define_field(&obj, "top", TypedArray::<i32>::new(ctx.clone(), top)?)?;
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

// Settle every pending request whose glyphs are all placed or failed, and
// release the holds it took at submit (a gone font needs none released).
// The cell columns are built before the fonts borrow ends and the resolve
// runs: the callback may call back into this module.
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
      let mut fonts = st.fonts.borrow_mut();
      match fonts.get_mut(&request.font) {
        None => Outcome::Gone,
        Some(handle) => {
          if handle.settled(&request.glyphs) {
            match cell_columns(ctx, handle, &st.gui.platform.glyphs(), &request.glyphs) {
              Ok(array) => {
                handle.release(&request.glyphs);
                Outcome::Ready(array)
              }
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
/// in their atlases, a request's all at once when its last job is done,
/// upload, and settle the requests they complete.
/// Returns true when an atlas texture changed, so the caller requests a
/// redraw.
pub(crate) fn tick(ctx: &Ctx<'_>) -> bool {
  let Some(state) = ctx.userdata::<FontPluginState>() else {
    return false;
  };
  let st = &state.0;
  // A new frame for every font before its cells land: what landed a frame
  // ago is past the eviction grace from here.
  for handle in st.fonts.borrow_mut().values_mut() {
    handle.tick();
  }
  let done = st.worker.as_ref().map(|w| w.drain()).unwrap_or_default();
  let mut uploaded = false;
  if !done.is_empty() {
    let mut fonts = st.fonts.borrow_mut();
    let mut changed = HashSet::new();
    // In the order the jobs were done, which is the order they were
    // submitted in: a request lands after every request it rides on.
    for batch in done {
      let Some((_, face, request)) = st.jobs.borrow_mut().remove(&batch.owner) else {
        continue;
      };
      let mut landings = st.landings.borrow_mut();
      let Some(landing) = landings.get_mut(&request) else {
        continue;
      };
      landing.batches.push((face, batch));
      landing.left -= 1;
      if landing.left > 0 {
        continue;
      }
      let Some(landing) = landings.remove(&request) else {
        continue;
      };
      // A font destroyed while its cells were in the making: the stash
      // goes, nothing to land.
      let Some(handle) = fonts.get_mut(&landing.font) else {
        continue;
      };
      for (face, batch) in landing.batches {
        handle.land(face, batch);
      }
      changed.insert(landing.font);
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

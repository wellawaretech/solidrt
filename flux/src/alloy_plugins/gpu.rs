use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::Promise;
use rquickjs::{Array, ArrayBuffer, Ctx, Exception, Function, JsLifetime, Object, Persistent, TypedArray, Value};

use super::properties::{decode_params, decode_texture_bindings};
use super::tree::to_prop_value;
use crate::pending::PendingOps;
use crate::plugins::marshal::{array_buffer_over, bytes_of, define_element, define_field, elements_of, OptArg};
use alloy::{CaptureInfo, TextureBox, TextureRect, TextureShape};

// Per-engine texture bookkeeping, held in context userdata so engine teardown
// (which clears userdata while the runtime is still alive) destroys the GPU
// textures this engine created.
#[derive(Clone, JsLifetime)]
struct TextureState(#[qjs(skip_trace)] Rc<TextureInner>);

struct TextureInner {
  // The shared host handles: alloy for every resource call and the teardown
  // release in Drop, platform for the frame request after a content write.
  gui: Rc<super::Gui>,
  // Every texture id this engine created (immutable, mutable, and shader).
  // The alloy texture registry outlives the engine, so without this a reload
  // leaks the previous app's textures - the app rarely calls destroyTexture
  // itself.
  created: RefCell<HashSet<u64>>,
  // Same bookkeeping for vertex buffers (their own id space in alloy).
  created_buffers: RefCell<HashSet<u64>>,
  // Open buffer write leases (beginBufferWrite): the minted JS view, kept so
  // end/destroy can detach it before the staging block moves or dies. The
  // block's bytes are pinned by alloy's Context (its WriteLeases), never by
  // QuickJS - the view has no free callback (see array_buffer_over).
  open_buffer_writes: RefCell<HashMap<u64, OpenLease>>,
  // Same bookkeeping for linked programs, render pipelines, and compiled raw
  // stages (each their own id space in alloy).
  created_programs: RefCell<HashSet<u64>>,
  created_pipelines: RefCell<HashSet<u64>>,
  created_stages: RefCell<HashSet<u64>>,
  // Same bookkeeping for paint shaders (createPaintShader, their own id
  // space in alloy).
  created_paint_shaders: RefCell<HashSet<u64>>,
  // The settle queue. captureSnapshot is async: alloy services the request on
  // a later paint pass and invokes our completion callback (during
  // `deliver_captures`), which moves the outcome plus the promise sides here;
  // an async GPU job's callback does the same during `deliver_gpu_jobs`.
  // `tick` then drains this and settles each promise with the live `Ctx` it
  // holds (the callback has none). Two hops because a JS promise can only be
  // touched from the JS thread with a `Ctx`.
  settles: RefCell<Vec<Settle>>,
  // The async GPU jobs in flight, by job key: their promise sides and what
  // they reserved. Kept here, in context userdata, and never in the job's
  // alloy callback: that callback outlives this engine when a reload comes
  // during a compile, and a Persistent it held would be dropped on a freed
  // runtime (flux/CLAUDE.md, "Persistent handles"). The callback holds this
  // state weakly and a key.
  job_promises: RefCell<HashMap<u64, JobPromise>>,
  next_job: Cell<u64>,
}

struct OpenLease {
  view: Persistent<ArrayBuffer<'static>>,
  size: usize,
}

/// An outcome waiting for `tick`, with the sides of the promise it
/// settles.
struct Settle {
  result: Result<SettleValue, String>,
  resolve: Persistent<Function<'static>>,
  reject: Persistent<Function<'static>>,
}

/// What a settled promise resolves to: a readback's `{ width, height, data }`
/// (captureSnapshot, readTextureAsync) or a created id (the compiling
/// twins).
enum SettleValue {
  Pixels { width: u32, height: u32, data: Vec<u8> },
  Id(u64),
}

/// An async GPU job's promise sides, the twin's name its rejection is
/// prefixed with, and the id it reserved with the set that tracks it for
/// reload cleanup (None for a readback, which reserves nothing).
struct JobPromise {
  api: &'static str,
  resolve: Persistent<Function<'static>>,
  reject: Persistent<Function<'static>>,
  tracked: Option<(Tracked, u64)>,
}

/// The created-id sets an async job's reserved id joins at the call.
#[derive(Clone, Copy)]
enum Tracked {
  Textures,
  Programs,
  Stages,
  PaintShaders,
}

impl TextureInner {
  fn tracked(&self, set: Tracked) -> &RefCell<HashSet<u64>> {
    match set {
      Tracked::Textures => &self.created,
      Tracked::Programs => &self.created_programs,
      Tracked::Stages => &self.created_stages,
      Tracked::PaintShaders => &self.created_paint_shaders,
    }
  }
}

impl Drop for TextureInner {
  fn drop(&mut self) {
    // The window shader first, unconditionally: it is raster-thread state
    // cleared only by an explicit command, and a dying app's declaration is
    // stale by definition. Without this, an app that declared one leaves the
    // next app (or the player) rendering through it - the raster thread
    // holds the program by Rc, so even the program destroys below would not
    // stop the pass.
    self.gui.alloy.set_window_shader(None).ok();
    // Then textures before buffers: destroying a pipeline before its buffer
    // is the documented order for destroy_gpu_buffer. Pipelines, programs and
    // stages are order-safe (targets keep their pipeline alive, pipelines
    // their program, programs their own compiled stage copies), released last
    // for symmetry.
    for id in self.created.borrow_mut().drain() {
      self.gui.alloy.destroy_texture(id);
    }
    for id in self.created_buffers.borrow_mut().drain() {
      self.gui.alloy.destroy_gpu_buffer(id);
    }
    for id in self.created_pipelines.borrow_mut().drain() {
      self.gui.alloy.destroy_render_pipeline(id);
    }
    for id in self.created_programs.borrow_mut().drain() {
      self.gui.alloy.destroy_shader_program(id);
    }
    for id in self.created_stages.borrow_mut().drain() {
      self.gui.alloy.destroy_shader_stage(id);
    }
    for id in self.created_paint_shaders.borrow_mut().drain() {
      self.gui.alloy.destroy_paint_shader(id);
    }
  }
}

fn throw_str(ctx: &Ctx<'_>, msg: &str) -> rquickjs::Error {
  rquickjs::Exception::throw_message(ctx, msg)
}

/// The plugin state every binding reads: stored by `store_state` before any
/// import, so a missing entry is a registration bug, not JS input.
fn state(ctx: &Ctx<'_>) -> Rc<TextureInner> {
  ctx.userdata::<TextureState>().expect("texture state userdata").0.clone()
}

// A JS { name: number | number[] } params object as the (name, value) pairs
// alloy validates against the program's reflected uniform table and dispatches
// by the declared GLSL type. The shape has one decoder, the property
// adapter's (`properties::decode_params`, shared with the `<texture params>`
// and shader props): the object crosses the same PropValue boundary a tree
// write does, so the imperative and the prop path accept and reject
// identically (an undefined entry is skipped, a non-numeric one throws).
// Errors carry the api name. Name-level validation (unknown uniform,
// component count) is alloy's.
fn collect_params(ctx: &Ctx<'_>, obj: &Object<'_>, api: &str) -> rquickjs::Result<Vec<(String, alloy::ParamValue)>> {
  let value = to_prop_value(obj.as_value())?;
  decode_params(&value).map_err(|e| throw_str(ctx, &format!("{api}: {e}")))
}

// A JS { samplerName: textureId | { id, filter?, wrap? } } object as the
// bindings alloy validates against the program's sampler uniforms; the same
// one-decoder rule as collect_params (`properties::decode_texture_bindings`).
fn collect_textures(ctx: &Ctx<'_>, obj: &Object<'_>, api: &str) -> rquickjs::Result<Vec<alloy::TextureBinding>> {
  let value = to_prop_value(obj.as_value())?;
  decode_texture_bindings(&value).map_err(|e| throw_str(ctx, &format!("{api}: {e}")))
}

// Decode the { filter?, wrap?, mipmap?, anisotropy?, baseLevel? } sampling
// options every create path accepts ("linear"/"nearest", "clamp"/"repeat",
// bool, number >= 1, integer >= 0; defaults linear/clamp/false/1/0); an
// unknown value throws at the create call site. Resolved against the texture's format: float formats default to
// nearest and refuse linear/mipmap/anisotropy (alloy's parse_for invariant);
// paths without a format option are always rgba8.
fn collect_sampler(
  ctx: &Ctx<'_>,
  opts: &Option<Object<'_>>,
  format: alloy::TextureFormat,
  api: &str,
) -> rquickjs::Result<alloy::SamplerState> {
  collect_sampler_defaulting(ctx, opts, format, api, None)
}

// collect_sampler with `mipmap_default` standing in for an absent `mipmap`
// option (an explicit mip chain implies it).
fn collect_sampler_defaulting(
  ctx: &Ctx<'_>,
  opts: &Option<Object<'_>>,
  format: alloy::TextureFormat,
  api: &str,
  mipmap_default: Option<bool>,
) -> rquickjs::Result<alloy::SamplerState> {
  let (filter, wrap, mipmap, anisotropy, base_level) = match opts {
    Some(o) => (
      o.get::<_, Option<String>>("filter")?,
      o.get::<_, Option<String>>("wrap")?,
      o.get::<_, Option<bool>>("mipmap")?,
      o.get::<_, Option<f64>>("anisotropy")?,
      o.get::<_, Option<f64>>("baseLevel")?,
    ),
    None => (None, None, None, None, None),
  };
  let mipmap = mipmap.or(mipmap_default);
  let state = alloy::SamplerState::parse_for(
    format,
    &alloy::SamplerOptions { filter: filter.as_deref(), wrap: wrap.as_deref(), mipmap, anisotropy, base_level },
  )
  .map_err(|e| throw_str(ctx, &format!("{api}: {e}")))?;
  // Not invalid (GL accepts it), but almost always a forgotten flag: the
  // level filters through the mip chain, and without one it does next to
  // nothing at the grazing angles it is set for.
  if state.anisotropy > 1 && !state.mipmap {
    log::warn!("[gpu] {api}: anisotropy {} without mipmap: true has little effect - set both", state.anisotropy);
  }
  Ok(state)
}

// The `header` option of a compile entry (the header rule: the call
// states it, the source is never sniffed); `default` when absent, which
// differs by who owns the vertex stage.
fn collect_header(opts: &Option<Object<'_>>, default: bool) -> rquickjs::Result<bool> {
  match opts {
    Some(o) => Ok(o.get::<_, Option<bool>>("header")?.unwrap_or(default)),
    None => Ok(default),
  }
}

// Decode the { label? } debug name every create path accepts: free-form, not
// unique, surfaced in the resource inventory and engine log messages.
fn collect_label(opts: &Option<Object<'_>>) -> rquickjs::Result<Option<String>> {
  match opts {
    Some(o) => o.get::<_, Option<String>>("label"),
    None => Ok(None),
  }
}

// Decode the { format? } pixel format the pixel-upload creates accept
// ("rgba8" default | "rgba8-srgb" | "r8" | "r32f" | "rgba32f" | "rgba16f" |
// the integer "rgba32ui" | "r8ui" | "rg8ui" | "rgba8ui" | the compressed
// "etc2-rgba8"/"bc7-rgba8" and their "-srgb" twins); an unknown value
// throws at the create call site.
fn collect_format(ctx: &Ctx<'_>, opts: &Option<Object<'_>>, api: &str) -> rquickjs::Result<alloy::TextureFormat> {
  let format = match opts {
    Some(o) => o.get::<_, Option<String>>("format")?,
    None => None,
  };
  alloy::TextureFormat::parse(format.as_deref()).map_err(|e| throw_str(ctx, &format!("{api}: {e}")))
}

// The pixel payload of a texture create/upload. The view type must match the
// id's format - byte formats (the 8-bit integer formats included) take a
// Uint8Array, float formats a Float32Array, the 32-bit integer format a
// Uint32Array - so float data handed as raw bytes (or
// the reverse) throws at the call site instead of uploading a
// reinterpretation. Held (not just borrowed) so the JS buffer stays pinned
// while the bytes are read. The half-float format takes the same
// Float32Array and packs it here, so alloy sees every payload at the
// format's stored size.
enum PixelData<'js> {
  Bytes(TypedArray<'js, u8>),
  Floats(TypedArray<'js, f32>),
  Uints(TypedArray<'js, u32>),
  Halves(Vec<u8>),
}

impl<'js> PixelData<'js> {
  fn collect(ctx: &Ctx<'_>, data: Value<'js>, format: alloy::TextureFormat, api: &str) -> rquickjs::Result<Self> {
    if format.is_uint32() {
      return TypedArray::<u32>::from_value(data)
        .map(PixelData::Uints)
        .map_err(|_| throw_str(ctx, &format!("{api}: {} data must be a Uint32Array", format.name())));
    }
    if format.is_float() {
      let floats = TypedArray::<f32>::from_value(data)
        .map_err(|_| throw_str(ctx, &format!("{api}: {} data must be a Float32Array", format.name())))?;
      if format == alloy::TextureFormat::Rgba16f {
        return Ok(PixelData::Halves(alloy::TextureFormat::f16_bytes(bytes_of(ctx, &floats, api)?)));
      }
      Ok(PixelData::Floats(floats))
    } else {
      TypedArray::<u8>::from_value(data)
        .map(PixelData::Bytes)
        .map_err(|_| throw_str(ctx, &format!("{api}: {} data must be a Uint8Array", format.name())))
    }
  }

  // The viewed range as raw bytes. Zero-copy but for the packed halves;
  // valid while self is held.
  fn bytes(&self, ctx: &Ctx<'_>, api: &str) -> rquickjs::Result<&[u8]> {
    match self {
      PixelData::Bytes(a) => bytes_of(ctx, a, api),
      PixelData::Floats(a) => bytes_of(ctx, a, api),
      PixelData::Uints(a) => bytes_of(ctx, a, api),
      PixelData::Halves(v) => Ok(v.as_slice()),
    }
  }
}

// Decode a target create's positional params argument (the live-data half;
// null and undefined both mean none) and its per-target options -
// { textures, buffer, vertexCount, clearColor, render, loadOp, samples,
// filter, wrap, label }, everything optional - into the alloy target spec. `render`
// ("auto" | "manual") and `loadOp` ("clear" | "load") are vocabulary,
// validated here at the boundary like the pipeline words; the
// load-requires-manual invariant is alloy's (Context rejects it).
// The target half of a create's options: size, clear, render mode, loadOp,
// sampling, label. Shared by every mesh-target create.
fn collect_target_half(
  ctx: &Ctx<'_>,
  opts: &Option<Object<'_>>,
  width: u32,
  height: u32,
  api: &str,
) -> rquickjs::Result<alloy::TargetSpec> {
  let mut clear_color = [0f32; 4];
  if let Some(opts) = opts {
    if let Some(arr) = opts.get::<_, Option<Vec<f64>>>("clearColor")? {
      for (slot, v) in clear_color.iter_mut().zip(arr) {
        *slot = v as f32;
      }
    }
  }
  let manual = match opts {
    Some(o) => match o.get::<_, Option<String>>("render")?.as_deref() {
      None | Some("auto") => false,
      Some("manual") => true,
      Some(other) => {
        return Err(throw_str(ctx, &format!("{api}: render must be \"auto\" or \"manual\", got \"{other}\"")))
      }
    },
    None => false,
  };
  let load = match opts {
    Some(o) => match o.get::<_, Option<String>>("loadOp")?.as_deref() {
      None | Some("clear") => false,
      Some("load") => true,
      Some(other) => {
        return Err(throw_str(ctx, &format!("{api}: loadOp must be \"clear\" or \"load\", got \"{other}\"")))
      }
    },
    None => false,
  };
  let samples = match opts {
    Some(o) => match o.get::<_, Option<f64>>("samples")? {
      None => 1,
      Some(n) if n == 1.0 || n == 2.0 || n == 4.0 || n == 8.0 => n as u32,
      Some(n) => return Err(throw_str(ctx, &format!("{api}: samples must be 1, 2, 4 or 8, got {n}"))),
    },
    None => 1,
  };
  let sampler = collect_sampler(ctx, opts, alloy::TextureFormat::Rgba8, api)?;
  let label = collect_label(opts)?;
  Ok(alloy::TargetSpec { width, height, clear_color, sampler, manual, load, samples, label })
}

// The draw-entry half: params (its own argument), textures, buffers, and
// the draw range. Shared by the single-draw creates and addDraw; `pipeline`
// is 0 on the fused path (anonymous) and the registry id everywhere else.
// `fused_buffers` is the fused create's buffer ids, taken off its layouts
// (the `buffers` key there lists layouts, not ids); None reads `buffers`
// from opts as the id list.
fn collect_entry_half(
  ctx: &Ctx<'_>,
  pipeline: u64,
  params: &Option<Object<'_>>,
  opts: &Option<Object<'_>>,
  fused_buffers: Option<[u64; alloy::MAX_BUFFERS]>,
  api: &str,
) -> rquickjs::Result<alloy::DrawSpec> {
  // Params is its own argument (before opts): a params key left in the bag
  // would be silently ignored - the shader renders with defaults - so its
  // presence throws.
  if let Some(o) = opts {
    if !o.get::<_, rquickjs::Value>("params")?.is_undefined() {
      return Err(throw_str(
        ctx,
        &format!("{api}: 'params' is not an option; pass it as its own argument before opts"),
      ));
    }
  }
  let get_obj = |name: &str| -> rquickjs::Result<Option<Object<'_>>> {
    match opts {
      Some(o) => o.get::<_, Option<Object>>(name),
      None => Ok(None),
    }
  };
  let params = match params {
    Some(o) => collect_params(ctx, o, api)?,
    None => Vec::new(),
  };
  let textures = match get_obj("textures")? {
    Some(o) => collect_textures(ctx, &o, api)?,
    None => Vec::new(),
  };
  // The buffers the pipeline's layouts read, one id per layout in
  // declaration order; the pairing with the layouts is validated in alloy
  // against the pipeline mirror (the desc is not in this bag on the split
  // paths).
  let buffers = match fused_buffers {
    Some(ids) => ids,
    None => collect_buffer_ids(ctx, opts, api)?,
  };
  // The index binding: indexBuffer + indexFormat arrive together (the
  // buffer is typeless - any createBuffer result - so the format must be
  // declared, as WebGPU does at setIndexBuffer). Presence switches the
  // range vocabulary below.
  let index_buffer = match opts {
    Some(o) => o.get::<_, Option<u64>>("indexBuffer")?,
    None => None,
  };
  let index_format = match opts {
    Some(o) => o.get::<_, Option<String>>("indexFormat")?,
    None => None,
  };
  let index = match (index_buffer, index_format) {
    (Some(ib), Some(f)) => {
      let format = alloy::IndexFormat::parse(&f).map_err(|e| throw_str(ctx, &format!("{api}: {e}")))?;
      Some((ib, format))
    }
    (None, None) => None,
    (Some(_), None) => {
      return Err(throw_str(ctx, &format!("{api}: indexBuffer requires indexFormat (\"uint16\" | \"uint32\")")))
    }
    (None, Some(_)) => return Err(throw_str(ctx, &format!("{api}: indexFormat requires indexBuffer"))),
  };
  // The draw range, in the entry's vocabulary: firstVertex + vertexCount
  // pick the vertices on a plain entry, firstIndex + indexCount pick the
  // indices on an indexed one (WebGPU's spellings for both draw calls);
  // instanceCount repeats the range (gl_InstanceID; 1 = the plain draw, 0
  // draws nothing). The wrong pair throws here, where the fix is visible.
  // A count omitted means "the rest of the buffer" - alloy derives it - and
  // an omitted instanceCount means "one instance per instance-buffer
  // record" (1 without one), so explicit negatives are rejected here, where
  // "omit it" is still meaningful advice; the other sign checks are alloy's.
  let has = |name: &str| -> rquickjs::Result<bool> {
    match opts {
      Some(o) => Ok(!o.get::<_, rquickjs::Value>(name)?.is_undefined()),
      None => Ok(false),
    }
  };
  let (first_key, count_key) = if index.is_some() {
    for key in ["firstVertex", "vertexCount"] {
      if has(key)? {
        return Err(throw_str(
          ctx,
          &format!("{api}: '{key}' does not apply - the entry is indexed; use firstIndex/indexCount (the range counts indices)"),
        ));
      }
    }
    ("firstIndex", "indexCount")
  } else {
    for key in ["firstIndex", "indexCount"] {
      if has(key)? {
        return Err(throw_str(ctx, &format!("{api}: '{key}' needs indexBuffer; use firstVertex/vertexCount")));
      }
    }
    ("firstVertex", "vertexCount")
  };
  let count = match opts {
    Some(o) => o.get::<_, Option<i32>>(count_key)?,
    None => None,
  };
  if let Some(v) = count {
    if v < 0 {
      return Err(throw_str(
        ctx,
        &format!("{api}: {count_key} must be >= 0, got {v} (omit it to draw the whole buffer)"),
      ));
    }
  }
  let instances = match opts {
    Some(o) => o.get::<_, Option<i32>>("instanceCount")?,
    None => None,
  };
  if let Some(v) = instances {
    if v < 0 {
      return Err(throw_str(
        ctx,
        &format!(
          "{api}: instanceCount must be >= 0, got {v} (omit it to draw one instance per instance-buffer record)"
        ),
      ));
    }
  }
  let draw = alloy::DrawRange {
    first_vertex: match opts {
      Some(o) => o.get::<_, Option<i32>>(first_key)?.unwrap_or(0),
      None => 0,
    },
    vertex_count: count.unwrap_or(-1),
    instance_count: instances.unwrap_or(-1),
  };
  let order = collect_instance_order(ctx, opts, api)?;
  let label = collect_label(opts)?;
  let stand_in = collect_stand_in(ctx, opts, api)?;
  Ok(alloy::DrawSpec { pipeline, buffers, index, draw, params, textures, order, label, stand_in })
}

// An entry's `standIn: { draw, record }` (addDraw only): the host entry and
// the record of it the entry draws in place of. The shape is checked here;
// alloy checks the host and the layouts.
pub(crate) fn collect_stand_in(
  ctx: &Ctx<'_>,
  opts: &Option<Object<'_>>,
  api: &str,
) -> rquickjs::Result<Option<alloy::StandIn>> {
  let Some(o) = opts else { return Ok(None) };
  let value: rquickjs::Value = o.get("standIn")?;
  if value.is_undefined() || value.is_null() {
    return Ok(None);
  }
  if api != "addDraw" {
    return Err(throw_str(ctx, &format!("{api}: 'standIn' is an addDraw option")));
  }
  let Some(spec) = value.as_object() else {
    return Err(throw_str(ctx, &format!("{api}: standIn must be {{ draw, record }}")));
  };
  let whole = |key: &str, min: f64| -> rquickjs::Result<u64> {
    let v: rquickjs::Value = spec.get(key)?;
    match v.as_number() {
      Some(n) if n.fract() == 0.0 && n >= min && n <= u32::MAX as f64 => Ok(n as u64),
      _ => Err(throw_str(ctx, &format!("{api}: standIn.{key} must be an integer >= {min}"))),
    }
  };
  let draw = whole("draw", 0.0)?;
  let record = whole("record", 0.0)? as u32;
  Ok(Some(alloy::StandIn { draw, record }))
}

// An entry's order options: `instanceOrder`, the key - a field key
// ({ field }) or a projected key ({ position, direction }), float offsets
// into one instance record, plus descending, the key's buffer ({ buffer }),
// the index materialization ({ indices: { stride } }, the handed-off
// record's byte stride) and its LOD ({ lod: { threshold } }); and `cells`,
// how the population is cut into cells ({ size } one number or [x, y, z],
// { origin }, { extent } the record fields the cull boxes are read from,
// and { margin } the record units every box grows by) with { cull }, the
// switch that culls by them. Only the object shapes
// are checked here; the order rules (exactly one key, offset values,
// direction values, buffer index bounds, stride fit, what combines with
// what) are alloy's (`InstanceOrder::from_options`).
fn collect_instance_order(
  ctx: &Ctx<'_>,
  opts: &Option<Object<'_>>,
  api: &str,
) -> rquickjs::Result<Option<alloy::InstanceOrder>> {
  let Some(opts) = opts else {
    return Ok(None);
  };
  let key = match opts.get::<_, Option<Object>>("instanceOrder")? {
    None => None,
    Some(o) => Some(alloy::KeyOptions {
      field: o.get::<_, Option<f64>>("field")?,
      position: o.get::<_, Option<f64>>("position")?,
      direction: collect_direction(ctx, &o, "direction", api)?,
      descending: o.get::<_, Option<bool>>("descending")?.unwrap_or(false),
      buffer: o.get::<_, Option<f64>>("buffer")?,
      indices: match o.get::<_, Option<Object>>("indices")? {
        None => None,
        Some(i) => match i.get::<_, Option<f64>>("stride")? {
          Some(stride) => Some(stride),
          None => {
            return Err(throw_str(
              ctx,
              &format!("{api}: instanceOrder indices needs a stride (bytes per handed-off record)"),
            ))
          }
        },
      },
      lod: collect_lod(ctx, &o, "lod", api)?,
    }),
  };
  let cells = match opts.get::<_, Option<Object>>("cells")? {
    None => None,
    Some(c) => Some(alloy::CellOptions {
      size: collect_cell_size(ctx, &c, api)?,
      origin: collect_vec3(ctx, &c, "origin", api)?,
      extent: collect_extent(ctx, &c, api)?,
      cull: c.get::<_, Option<bool>>("cull")?,
      margin: c.get::<_, Option<f64>>("margin")?,
    }),
  };
  alloy::InstanceOrder::from_options(alloy::OrderOptions { key, cells })
    .map_err(|e| throw_str(ctx, &format!("{api}: {e}")))
}

// The `size` of an entry's cells: one number or an [x, y, z].
fn collect_cell_size(ctx: &Ctx<'_>, cells: &Object<'_>, api: &str) -> rquickjs::Result<Option<alloy::CellSize>> {
  match cells.get::<_, Value>("size")?.as_number() {
    Some(size) => Ok(Some(alloy::CellSize::Square(size))),
    None => Ok(collect_vec3(ctx, cells, "size", api)?.map(alloy::CellSize::Lattice)),
  }
}

// A `{ threshold }` LOD object under `key`: the threshold in pixels,
// whose value rules (finite, non-negative, an indexed order) are alloy's.
fn collect_lod(ctx: &Ctx<'_>, obj: &Object<'_>, key: &str, api: &str) -> rquickjs::Result<Option<f64>> {
  let Some(o) = obj.get::<_, Option<Object>>(key)? else {
    return Ok(None);
  };
  match o.get::<_, Option<f64>>("threshold")? {
    Some(t) => Ok(Some(t)),
    None => Err(throw_str(ctx, &format!("{api}: {key} needs a threshold (a contribution in pixels)"))),
  }
}

// The `extent` of an instanceOrder's cells: the record fields, as float
// offsets, the cull boxes are read from; the offset rules are alloy's.
fn collect_extent(ctx: &Ctx<'_>, cells: &Object<'_>, api: &str) -> rquickjs::Result<Option<alloy::RecordExtent>> {
  let Some(e) = cells.get::<_, Option<Object>>("extent")? else {
    return Ok(None);
  };
  let (Some(position), Some(size)) = (e.get::<_, Option<f64>>("position")?, e.get::<_, Option<f64>>("size")?) else {
    return Err(throw_str(ctx, &format!("{api}: cells extent needs position and size (float offsets)")));
  };
  let rotation = e.get::<_, Option<f64>>("rotation")?;
  let min_screen_px = e.get::<_, Option<f64>>("minScreenPx")?;
  alloy::RecordExtent::parse(position, size, rotation, min_screen_px)
    .map(Some)
    .map_err(|e| throw_str(ctx, &format!("{api}: {e}")))
}

// An [x, y, z] of numbers under `key`, exactly 3 when present.
fn collect_vec3(ctx: &Ctx<'_>, obj: &Object<'_>, key: &str, api: &str) -> rquickjs::Result<Option<[f64; 3]>> {
  let Some(list) = obj.get::<_, Option<Vec<f64>>>(key)? else {
    return Ok(None);
  };
  if list.len() != 3 {
    return Err(throw_str(ctx, &format!("{api}: {key} must be [x, y, z] (3 numbers), got {}", list.len())));
  }
  Ok(Some([list[0], list[1], list[2]]))
}

// A [width, height] in pixels under `key`, exactly 2 numbers when present;
// the value rules are alloy's.
fn collect_size2(ctx: &Ctx<'_>, obj: &Object<'_>, key: &str, api: &str) -> rquickjs::Result<Option<[f32; 2]>> {
  let Some(list) = obj.get::<_, Option<Vec<f64>>>(key)? else {
    return Ok(None);
  };
  if list.len() != 2 {
    return Err(throw_str(ctx, &format!("{api}: {key} must be [width, height] (2 numbers), got {}", list.len())));
  }
  Ok(Some([list[0] as f32, list[1] as f32]))
}

// A column-major 4x4 matrix under `key`: exactly 16 numbers when present.
fn collect_matrix(ctx: &Ctx<'_>, obj: &Object<'_>, key: &str, api: &str) -> rquickjs::Result<Option<[f32; 16]>> {
  let Some(list) = obj.get::<_, Option<Vec<f64>>>(key)? else {
    return Ok(None);
  };
  if list.len() != 16 {
    return Err(throw_str(
      ctx,
      &format!("{api}: {key} must be a column-major 4x4 matrix (16 numbers), got {}", list.len()),
    ));
  }
  let mut m = [0.0f32; 16];
  for (o, v) in m.iter_mut().zip(list) {
    *o = v as f32;
  }
  Ok(Some(m))
}

// An [x, y, z] direction: exactly 3 numbers when the key is present. The
// value semantics (finite, nonzero) are alloy's.
fn collect_direction(ctx: &Ctx<'_>, obj: &Object<'_>, key: &str, api: &str) -> rquickjs::Result<Option<[f32; 3]>> {
  let Some(list) = obj.get::<_, Option<Vec<f64>>>(key)? else {
    return Ok(None);
  };
  if list.len() != 3 {
    return Err(throw_str(ctx, &format!("{api}: {key} must be [x, y, z] (3 numbers), got {}", list.len())));
  }
  Ok(Some([list[0] as f32, list[1] as f32, list[2] as f32]))
}

// An entry's `buffers` list at create or swap: one buffer id per pipeline
// layout, in declaration order (the pairing is alloy's check). A layout
// object where an id belongs is the split-object mistake worth naming.
fn collect_buffer_ids(
  ctx: &Ctx<'_>,
  opts: &Option<Object<'_>>,
  api: &str,
) -> rquickjs::Result<[u64; alloy::MAX_BUFFERS]> {
  let list = match opts {
    Some(o) => o.get::<_, Option<Array>>("buffers")?,
    None => None,
  };
  let mut ids = [0u64; alloy::MAX_BUFFERS];
  let Some(list) = list else {
    return Ok(ids);
  };
  if list.len() > alloy::MAX_BUFFERS {
    return Err(throw_str(
      ctx,
      &format!("{api}: buffers holds {} ids; a pipeline declares at most {}", list.len(), alloy::MAX_BUFFERS),
    ));
  }
  for (i, item) in list.iter::<rquickjs::Value>().enumerate() {
    let item = item?;
    if item.is_object() {
      return Err(throw_str(
        ctx,
        &format!("{api}: buffers lists buffer ids here; layouts belong to createRenderPipeline"),
      ));
    }
    let id = match item.as_number() {
      Some(n) if n.fract() == 0.0 && n >= 1.0 => n as u64,
      _ => return Err(throw_str(ctx, &format!("{api}: buffers[{i}] must be a buffer id"))),
    };
    ids[i] = id;
  }
  Ok(ids)
}

fn collect_target_spec(
  ctx: &Ctx<'_>,
  params: &Option<Object<'_>>,
  opts: &Option<Object<'_>>,
  width: u32,
  height: u32,
  api: &str,
) -> rquickjs::Result<(alloy::TargetSpec, alloy::DrawSpec)> {
  reject_layout_buffers(ctx, opts, api)?;
  Ok((collect_target_half(ctx, opts, width, height, api)?, collect_entry_half(ctx, 0, params, opts, None, api)?))
}

// Decode a partial draw-range update (setDraw / setDrawRange). Both range
// spellings marshal through untouched; alloy owns the mode rule (the entry
// state lives in its mirror) and rejects the pair that does not match.
// A draw-entry update, both halves: the range keys and the buffer keys
// (see collect_buffer_update), each absent = keep. Alloy applies them as one
// validated transaction.
fn collect_draw_update(ctx: &Ctx<'_>, update: &Object<'_>, api: &str) -> rquickjs::Result<alloy::DrawUpdate> {
  Ok(alloy::DrawUpdate {
    first_vertex: update.get::<_, Option<i32>>("firstVertex")?,
    vertex_count: update.get::<_, Option<i32>>("vertexCount")?,
    first_index: update.get::<_, Option<i32>>("firstIndex")?,
    index_count: update.get::<_, Option<i32>>("indexCount")?,
    instance_count: update.get::<_, Option<i32>>("instanceCount")?,
    buffers: collect_buffer_update(ctx, update, api)?,
    order_direction: collect_direction(ctx, update, "orderDirection", api)?,
    view: collect_matrix(ctx, update, "view", api)?.map(|clip| alloy::OrderView { clip }),
    order_lod: collect_lod(ctx, update, "orderLod", api)?,
    viewport: collect_size2(ctx, update, "viewport", api)?,
  })
}

// The buffer half of a draw-entry update: buffers / indexBuffer +
// indexFormat, each absent = keep. The index pair travels together as at
// create; alloy applies the replace-only rule (the list must fill exactly
// the declared layouts, an index buffer only replaces one).
fn collect_buffer_update(ctx: &Ctx<'_>, update: &Object<'_>, api: &str) -> rquickjs::Result<alloy::BufferUpdate> {
  let index = match (update.get::<_, Option<u64>>("indexBuffer")?, update.get::<_, Option<String>>("indexFormat")?) {
    (Some(ib), Some(f)) => {
      let format = alloy::IndexFormat::parse(&f).map_err(|e| throw_str(ctx, &format!("{api}: {e}")))?;
      Some((ib, format))
    }
    (None, None) => None,
    (Some(_), None) => {
      return Err(throw_str(ctx, &format!("{api}: indexBuffer requires indexFormat (\"uint16\" | \"uint32\")")))
    }
    (None, Some(_)) => return Err(throw_str(ctx, &format!("{api}: indexFormat requires indexBuffer"))),
  };
  let has_buffers = !update.get::<_, rquickjs::Value>("buffers")?.is_undefined();
  let buffers = if has_buffers { Some(collect_buffer_ids(ctx, &Some(update.clone()), api)?) } else { None };
  Ok(alloy::BufferUpdate { buffers, index })
}

// Decode createDrawTarget's options: the target half, `depth` (the
// target-OWNED depth storage every entry shares - distinct from the depth
// STATE a pipeline declares on createRenderPipeline), and `textures` (the
// SHARED target-level sampler bindings setTargetTextures drives later - in
// opts like every create's textures). Entry keys throw with a pointer to
// addDraw; draw-state keys with a pointer to createRenderPipeline; a
// `params` key with a pointer to the positional argument (shared
// target-level params, like every create's params).
fn collect_draw_target_spec(
  ctx: &Ctx<'_>,
  opts: &Option<Object<'_>>,
  width: u32,
  height: u32,
  api: &str,
) -> rquickjs::Result<(alloy::TargetSpec, alloy::DepthStorage, Vec<alloy::TextureBinding>, Option<(u64, i32, i32)>)> {
  // `into` makes a sub-target: the parent's id plus the tile's top-left
  // origin `x`/`y` (default 0). Depth and format are the parent's, so the
  // keys are rejected here; render/loadOp/samples are alloy's to reject.
  let into = match opts {
    Some(o) => match o.get::<_, Option<f64>>("into")? {
      Some(parent) => {
        for key in ["depth", "format"] {
          if !o.get::<_, rquickjs::Value>(key)?.is_undefined() {
            return Err(throw_str(
              ctx,
              &format!("{api}: '{key}' is the parent's on a sub-target; create the parent with it"),
            ));
          }
        }
        let x = o.get::<_, Option<f64>>("x")?.unwrap_or(0.0);
        let y = o.get::<_, Option<f64>>("y")?.unwrap_or(0.0);
        Some((parent as u64, x as i32, y as i32))
      }
      None => None,
    },
    None => None,
  };
  if let Some(o) = opts {
    if !o.get::<_, rquickjs::Value>("params")?.is_undefined() {
      return Err(throw_str(
        ctx,
        &format!("{api}: 'params' is not an option; pass it as its own argument before opts"),
      ));
    }
    for key in [
      "buffers",
      "indexBuffer",
      "indexFormat",
      "firstVertex",
      "vertexCount",
      "firstIndex",
      "indexCount",
      "instanceCount",
      "instanceOrder",
    ] {
      if !o.get::<_, rquickjs::Value>(key)?.is_undefined() {
        return Err(throw_str(ctx, &format!("{api}: '{key}' is draw-entry state; pass it to addDraw")));
      }
    }
    for key in ["topology", "blend", "cull", "depthWrite"] {
      if !o.get::<_, rquickjs::Value>(key)?.is_undefined() {
        return Err(throw_str(ctx, &format!("{api}: '{key}' is pipeline state; pass it to createRenderPipeline")));
      }
    }
  }
  // depth: false (default) | true (a private depth buffer) | "texture" (a
  // sampleable depth texture, reachable through depthTexture(target)).
  let depth = match opts {
    Some(o) => {
      let v: rquickjs::Value<'_> = o.get("depth")?;
      if v.is_undefined() || v.is_null() {
        alloy::DepthStorage::None
      } else if let Some(b) = v.as_bool() {
        if b {
          alloy::DepthStorage::Buffer
        } else {
          alloy::DepthStorage::None
        }
      } else if let Some(s) = v.as_string() {
        match s.to_string()?.as_str() {
          "texture" => alloy::DepthStorage::Texture,
          other => {
            return Err(throw_str(ctx, &format!("{api}: depth must be a boolean or \"texture\", got \"{other}\"")));
          }
        }
      } else {
        return Err(throw_str(ctx, &format!("{api}: depth must be a boolean or \"texture\"")));
      }
    }
    None => alloy::DepthStorage::None,
  };
  let textures = match opts {
    Some(o) => match o.get::<_, Option<Object<'_>>>("textures")? {
      Some(t) => collect_textures(ctx, &t, api)?,
      None => Vec::new(),
    },
    None => Vec::new(),
  };
  Ok((collect_target_half(ctx, opts, width, height, api)?, depth, textures, into))
}

// Decode the draw-state options of createRenderPipeline and
// createPipelineTexture - { buffers: [{ stepMode?, arrayStride?,
// attributes: [{ name, format, offset? }] }], topology, blend, depth,
// depthWrite, cull }, everything optional - into the typed alloy desc. The
// vocabulary parses here, at the boundary, so `blend: "addd"` (or an
// invalid depth/depthWrite combination) throws at the call site instead of
// failing on the raster thread; the layout arithmetic (offsets within the
// stride, unique names, the buffer cap) is alloy's. On the fused create
// (`fused`) each layout also carries `buffer`, the id it reads, returned
// as the entry's buffer list; on the split create that key is rejected
// with a pointer to the entry side.
fn collect_pipeline_desc(
  ctx: &Ctx<'_>,
  opts: &Option<Object<'_>>,
  fused: bool,
  api: &str,
) -> rquickjs::Result<(alloy::PipelineDesc, [u64; alloy::MAX_BUFFERS])> {
  let mut buffers: Vec<alloy::BufferLayout> = Vec::new();
  let mut ids = [0u64; alloy::MAX_BUFFERS];
  if let Some(o) = opts {
    if let Some(arr) = o.get::<_, Option<Array>>("buffers")? {
      for (i, item) in arr.iter::<rquickjs::Value>().enumerate() {
        let item = item?;
        let Some(layout) = item.as_object() else {
          return Err(throw_str(
            ctx,
            &format!("{api}: buffers[{i}] is not a layout object ({{ attributes, stepMode?, arrayStride? }})"),
          ));
        };
        let step = match layout.get::<_, Option<String>>("stepMode")? {
          Some(s) => alloy::StepMode::parse(&s).map_err(|e| throw_str(ctx, &format!("{api}: buffers[{i}]: {e}")))?,
          None => alloy::StepMode::Vertex,
        };
        let Some(attrs) = layout.get::<_, Option<Array>>("attributes")? else {
          return Err(throw_str(ctx, &format!("{api}: buffers[{i}] has no attributes list")));
        };
        let mut attributes: Vec<alloy::VertexAttr> = Vec::new();
        let mut next_offset = 0i32;
        for entry in attrs.iter::<Object>() {
          let entry = entry?;
          let name: String = entry.get("name")?;
          let format: String = entry.get("format")?;
          let format = alloy::AttrFormat::parse(&format).map_err(|e| throw_str(ctx, &format!("{api}: {e}")))?;
          let offset = match entry.get::<_, Option<i32>>("offset")? {
            Some(offset) => offset,
            None => next_offset,
          };
          next_offset = offset + format.bytes();
          attributes.push(alloy::VertexAttr { name, format, offset });
        }
        let stride = match layout.get::<_, Option<i32>>("arrayStride")? {
          Some(stride) => stride,
          None => next_offset,
        };
        match (fused, layout.get::<_, Option<u64>>("buffer")?) {
          (true, Some(id)) => {
            if i < alloy::MAX_BUFFERS {
              ids[i] = id;
            }
          }
          (true, None) => {
            return Err(throw_str(ctx, &format!("{api}: buffers[{i}] names no buffer (the id its layout reads)")))
          }
          (false, Some(_)) => {
            return Err(throw_str(
              ctx,
              &format!("{api}: buffers[{i}].buffer is entry state; bind ids through the entry's buffers list"),
            ))
          }
          (false, None) => {}
        }
        buffers.push(alloy::BufferLayout { step, stride, attributes });
      }
    }
  }
  let topology = match opts {
    Some(o) => match o.get::<_, Option<String>>("topology")? {
      Some(s) => alloy::Topology::parse(&s).map_err(|e| throw_str(ctx, &format!("{api}: {e}")))?,
      None => alloy::Topology::Triangles,
    },
    None => alloy::Topology::Triangles,
  };
  let blend = match opts {
    Some(o) => match o.get::<_, Option<String>>("blend")? {
      Some(s) => alloy::parse_blend(&s).map_err(|e| throw_str(ctx, &format!("{api}: {e}")))?,
      None => None,
    },
    None => None,
  };
  let cull = match opts {
    Some(o) => match o.get::<_, Option<String>>("cull")? {
      Some(s) => alloy::parse_cull(&s).map_err(|e| throw_str(ctx, &format!("{api}: {e}")))?,
      None => None,
    },
    None => None,
  };
  let (depth, depth_write) = match opts {
    Some(o) => (o.get::<_, Option<bool>>("depth")?.unwrap_or(false), o.get::<_, Option<bool>>("depthWrite")?),
    None => (false, None),
  };
  let depth = match (depth, depth_write) {
    (true, write) => Some(alloy::DepthState { write: write.unwrap_or(true) }),
    (false, Some(false)) => {
      return Err(throw_str(
        ctx,
        &format!("{api}: depthWrite: false requires depth: true (there is no depth buffer to leave unwritten)"),
      ))
    }
    (false, _) => None,
  };
  Ok((alloy::PipelineDesc { buffers, topology, blend, depth, cull }, ids))
}

// The entry-side twin of collect_pipeline_desc's `buffer` rejection: a
// layout object in an entry's `buffers` list is the split-object mistake
// (draw state on a target create), named with a pointer.
fn reject_layout_buffers(ctx: &Ctx<'_>, opts: &Option<Object<'_>>, api: &str) -> rquickjs::Result<()> {
  if let Some(o) = opts {
    if let Some(arr) = o.get::<_, Option<Array>>("buffers")? {
      if let Some(first) = arr.iter::<rquickjs::Value>().next() {
        if first?.is_object() {
          return Err(throw_str(
            ctx,
            &format!("{api}: buffers lists buffer ids here; layouts belong to createRenderPipeline"),
          ));
        }
      }
    }
  }
  Ok(())
}

// The migration guard for the split object model: draw state belongs to
// createRenderPipeline, and a target create silently ignoring these keys is
// exactly the bug class the split removes - so their presence throws.
fn reject_pipeline_keys(ctx: &Ctx<'_>, opts: &Option<Object<'_>>, api: &str) -> rquickjs::Result<()> {
  if let Some(o) = opts {
    for key in ["topology", "blend", "cull", "depth", "depthWrite"] {
      if !o.get::<_, rquickjs::Value>(key)?.is_undefined() {
        return Err(throw_str(ctx, &format!("{api}: '{key}' is pipeline state; pass it to createRenderPipeline")));
      }
    }
  }
  Ok(())
}

/// Store the texture plugin state (alloy context, platform, and the created-id
/// set for reload cleanup) in userdata, before any module import. The
/// `flux:gpu` surface is registered separately via `module`.
pub(crate) fn store_state(ctx: &Ctx<'_>) {
  ctx
    .store_userdata(TextureState(Rc::new(TextureInner {
      gui: super::gui(ctx),
      created: RefCell::new(HashSet::new()),
      created_buffers: RefCell::new(HashSet::new()),
      open_buffer_writes: RefCell::new(HashMap::new()),
      created_programs: RefCell::new(HashSet::new()),
      created_pipelines: RefCell::new(HashSet::new()),
      created_stages: RefCell::new(HashSet::new()),
      created_paint_shaders: RefCell::new(HashSet::new()),
      settles: RefCell::new(Vec::new()),
      job_promises: RefCell::new(HashMap::new()),
      next_job: Cell::new(1),
    })))
    .expect("store texture state");
}

/// The `flux:gpu` module: texture creation/upload/destruction and fragment
/// shaders. Texture ids are the public token (used as `<texture src>` and shader
/// sampler inputs), so there is no handle to hide here. Every export is a free
/// function reading the plugin state from userdata (`state`); the ones that
/// return a `'js`-bound handle name the lifetime explicitly so it unifies with
/// the `Ctx` argument (see flux/CLAUDE.md, "Ctx and the 'js lifetime").
pub struct GpuModule;

impl ModuleDef for GpuModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare("createTexture")?;
    decl.declare("createCubeTexture")?;
    decl.declare("createTexture3D")?;
    decl.declare("createArrayTexture")?;
    decl.declare("createMutableTexture")?;
    decl.declare("uploadTexture")?;
    decl.declare("resizeTexture")?;
    decl.declare("destroyTexture")?;
    decl.declare("createShaderTexture")?;
    decl.declare("compileShader")?;
    decl.declare("linkProgram")?;
    decl.declare("compileFragmentProgram")?;
    decl.declare("compileShaderAsync")?;
    decl.declare("createShaderTextureAsync")?;
    decl.declare("createPipelineTextureAsync")?;
    decl.declare("linkProgramAsync")?;
    decl.declare("compileFragmentProgramAsync")?;
    decl.declare("destroyShader")?;
    decl.declare("createShaderTarget")?;
    decl.declare("createRenderPipeline")?;
    decl.declare("destroyRenderPipeline")?;
    decl.declare("destroyProgram")?;
    decl.declare("programAttributes")?;
    decl.declare("createPaintShader")?;
    decl.declare("createPaintShaderAsync")?;
    decl.declare("destroyPaintShader")?;
    decl.declare("createPipelineTexture")?;
    decl.declare("createBuffer")?;
    decl.declare("beginBufferWrite")?;
    decl.declare("endBufferWrite")?;
    decl.declare("writeBuffer")?;
    decl.declare("transferRecords")?;
    decl.declare("destroyBuffer")?;
    decl.declare("setDraw")?;
    decl.declare("createDrawTarget")?;
    decl.declare("createCubeDrawTarget")?;
    decl.declare("depthTexture")?;
    decl.declare("addDraw")?;
    decl.declare("removeDraw")?;
    decl.declare("setDrawParams")?;
    decl.declare("setTargetParams")?;
    decl.declare("carryTargetParams")?;
    decl.declare("setTargetTextures")?;
    decl.declare("setTargetSize")?;
    decl.declare("setTargetSamples")?;
    decl.declare("setTextureSampling")?;
    decl.declare("setTargetRect")?;
    decl.declare("setDrawTextures")?;
    decl.declare("setDrawRange")?;
    decl.declare("setDrawBuffers")?;
    decl.declare("setDrawOrder")?;
    decl.declare("renderTarget")?;
    decl.declare("copyTexture")?;
    decl.declare("captureSnapshot")?;
    decl.declare("readTexture")?;
    decl.declare("readTextureAsync")?;
    decl.declare("retiredFrames")?;
    decl.declare("submittedFrames")?;
    decl.declare("limits")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    exports.export("createTexture", Function::new(ctx.clone(), create_texture)?)?;
    exports.export("createCubeTexture", Function::new(ctx.clone(), create_cube_texture)?)?;
    exports.export("createTexture3D", Function::new(ctx.clone(), create_texture_3d)?)?;
    exports.export("createArrayTexture", Function::new(ctx.clone(), create_array_texture)?)?;
    exports.export("createMutableTexture", Function::new(ctx.clone(), create_mutable_texture)?)?;
    exports.export("uploadTexture", Function::new(ctx.clone(), upload_texture)?)?;
    exports.export("resizeTexture", Function::new(ctx.clone(), resize_texture)?)?;
    exports.export("destroyTexture", Function::new(ctx.clone(), destroy_texture)?)?;
    exports.export("createShaderTexture", Function::new(ctx.clone(), create_shader_texture)?)?;
    exports.export("compileShader", Function::new(ctx.clone(), compile_shader)?)?;
    exports.export("linkProgram", Function::new(ctx.clone(), link_program)?)?;
    exports.export("compileFragmentProgram", Function::new(ctx.clone(), compile_fragment_program)?)?;
    exports.export("compileShaderAsync", Function::new(ctx.clone(), compile_shader_async)?)?;
    exports.export("createShaderTextureAsync", Function::new(ctx.clone(), create_shader_texture_async)?)?;
    exports.export("createPipelineTextureAsync", Function::new(ctx.clone(), create_pipeline_texture_async)?)?;
    exports.export("linkProgramAsync", Function::new(ctx.clone(), link_program_async)?)?;
    exports.export("compileFragmentProgramAsync", Function::new(ctx.clone(), compile_fragment_program_async)?)?;
    exports.export("destroyShader", Function::new(ctx.clone(), destroy_shader)?)?;
    exports.export("createShaderTarget", Function::new(ctx.clone(), create_shader_target)?)?;
    exports.export("createRenderPipeline", Function::new(ctx.clone(), create_render_pipeline)?)?;
    exports.export("destroyRenderPipeline", Function::new(ctx.clone(), destroy_render_pipeline)?)?;
    exports.export("destroyProgram", Function::new(ctx.clone(), destroy_program)?)?;
    exports.export("programAttributes", Function::new(ctx.clone(), program_attributes)?)?;
    exports.export("createPaintShader", Function::new(ctx.clone(), create_paint_shader)?)?;
    exports.export("createPaintShaderAsync", Function::new(ctx.clone(), create_paint_shader_async)?)?;
    exports.export("destroyPaintShader", Function::new(ctx.clone(), destroy_paint_shader)?)?;
    exports.export("createPipelineTexture", Function::new(ctx.clone(), create_pipeline_texture)?)?;
    exports.export("createBuffer", Function::new(ctx.clone(), create_buffer)?)?;
    exports.export("beginBufferWrite", Function::new(ctx.clone(), begin_buffer_write)?)?;
    exports.export("endBufferWrite", Function::new(ctx.clone(), end_buffer_write)?)?;
    exports.export("writeBuffer", Function::new(ctx.clone(), write_buffer)?)?;
    exports.export("transferRecords", Function::new(ctx.clone(), transfer_records)?)?;
    exports.export("destroyBuffer", Function::new(ctx.clone(), destroy_buffer)?)?;
    exports.export("setDraw", Function::new(ctx.clone(), set_draw)?)?;
    exports.export("createDrawTarget", Function::new(ctx.clone(), create_draw_target)?)?;
    exports.export("createCubeDrawTarget", Function::new(ctx.clone(), create_cube_draw_target)?)?;
    exports.export("depthTexture", Function::new(ctx.clone(), depth_texture)?)?;
    exports.export("addDraw", Function::new(ctx.clone(), add_draw)?)?;
    exports.export("removeDraw", Function::new(ctx.clone(), remove_draw)?)?;
    exports.export("setDrawParams", Function::new(ctx.clone(), set_draw_params)?)?;
    exports.export("setTargetParams", Function::new(ctx.clone(), set_target_params)?)?;
    exports.export("carryTargetParams", Function::new(ctx.clone(), carry_target_params)?)?;
    exports.export("setTargetTextures", Function::new(ctx.clone(), set_target_textures)?)?;
    exports.export("setTargetSize", Function::new(ctx.clone(), set_target_size)?)?;
    exports.export("setTargetSamples", Function::new(ctx.clone(), set_target_samples)?)?;
    exports.export("setTextureSampling", Function::new(ctx.clone(), set_texture_sampling)?)?;
    exports.export("setTargetRect", Function::new(ctx.clone(), set_target_rect)?)?;
    exports.export("setDrawTextures", Function::new(ctx.clone(), set_draw_textures)?)?;
    exports.export("setDrawRange", Function::new(ctx.clone(), set_draw_range)?)?;
    exports.export("setDrawBuffers", Function::new(ctx.clone(), set_draw_buffers)?)?;
    exports.export("setDrawOrder", Function::new(ctx.clone(), set_draw_order)?)?;
    exports.export("renderTarget", Function::new(ctx.clone(), render_target)?)?;
    exports.export("copyTexture", Function::new(ctx.clone(), copy_texture)?)?;
    exports.export("captureSnapshot", Function::new(ctx.clone(), capture_snapshot)?)?;
    exports.export("readTexture", Function::new(ctx.clone(), read_texture)?)?;
    exports.export("readTextureAsync", Function::new(ctx.clone(), read_texture_async)?)?;
    exports.export("retiredFrames", Function::new(ctx.clone(), retired_frames)?)?;
    exports.export("submittedFrames", Function::new(ctx.clone(), submitted_frames)?)?;

    // The device ceilings, process constants queried once at raster startup
    // (module evaluate runs at import time, warming alloy's UI-side cache
    // before any app code validates against it). Exported as a plain object:
    // there is nothing to call, the values never change.
    let limits = state(ctx).gui.alloy.gpu_limits();
    let limits_obj = Object::new(ctx.clone())?;
    define_field(&limits_obj, "maxTextureSize", limits.max_texture_size)?;
    define_field(&limits_obj, "maxCubeMapSize", limits.max_cube_map_size)?;
    define_field(&limits_obj, "max3DTextureSize", limits.max_3d_texture_size)?;
    define_field(&limits_obj, "maxArrayTextureLayers", limits.max_array_texture_layers)?;
    define_field(&limits_obj, "maxTextureUnits", limits.max_texture_units)?;
    define_field(&limits_obj, "maxVertexAttribs", limits.max_vertex_attribs)?;
    define_field(&limits_obj, "maxAnisotropy", limits.max_anisotropy)?;
    define_field(&limits_obj, "maxVertexUniformVectors", limits.max_vertex_uniform_vectors)?;
    define_field(&limits_obj, "halfFloatRenderable", limits.half_float_renderable)?;
    define_field(&limits_obj, "bc7Textures", limits.bc7_textures)?;
    define_field(&limits_obj, "parallelShaderCompile", limits.parallel_shader_compile)?;
    exports.export("limits", limits_obj)?;
    Ok(())
  }
}

fn create_texture(
  ctx: Ctx<'_>,
  data: Value<'_>,
  width: u32,
  height: u32,
  opts: OptArg<Object<'_>>,
) -> rquickjs::Result<u64> {
  let format = collect_format(&ctx, &opts.0, "createTexture")?;
  let data = PixelData::collect(&ctx, data, format, "createTexture")?;
  let pixels = data.bytes(&ctx, "createTexture")?;
  let sampler = collect_sampler(&ctx, &opts.0, format, "createTexture")?;
  // A compressed create with a chain takes the whole chain (its levels are
  // uploaded, never generated); every other create takes exactly one frame.
  let expected = if format.is_compressed() && sampler.mipmap {
    format.chain_byte_len(width, height)
  } else {
    format.byte_len(width, height)
  };
  if pixels.len() != expected {
    let what = if format.is_compressed() && sampler.mipmap {
      format!("{} full mip chain, {} levels", format.name(), alloy::mip_levels(width.max(height)))
    } else {
      format.name().to_string()
    };
    return Err(throw_str(&ctx, &format!("createTexture: expected {expected} bytes ({what}), got {}", pixels.len())));
  }
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .create_texture_from_pixels(width, height, pixels, sampler, format, label)
    .map_err(|e| throw_str(&ctx, &format!("createTexture: {e}")))?;
  st.created.borrow_mut().insert(id);
  Ok(id)
}

// A cube map: six faces in GL order (+X, -X, +Y, -Y, +Z, -Z), each one
// frame of `size` x `size` at the declared format (same view-type rule as
// createTexture), sampled by direction through a `samplerCube` - or an
// explicit mip chain, an array of such six-face arrays from level 0 down
// to the 1x1 level (the full chain, level-major to alloy), uploaded as
// given: the prefiltered environment map's path, which also needs no
// generated chain and so no color-renderable format. Sampler options are
// the createTexture set; `wrap` parses but has no effect (GLES 3.0 cube
// filtering is seamless); explicit levels imply `mipmap: true`.
fn create_cube_texture(ctx: Ctx<'_>, faces: Array<'_>, size: u32, opts: OptArg<Object<'_>>) -> rquickjs::Result<u64> {
  let format = collect_format(&ctx, &opts.0, "createCubeTexture")?;
  let explicit = faces.len() > 0 && faces.get::<Value>(0)?.is_array();
  let mut pixels = Vec::with_capacity(alloy::CUBE_FACES);
  if explicit {
    let chain = alloy::mip_levels(size) as usize;
    if faces.len() != chain {
      return Err(throw_str(
        &ctx,
        &format!(
          "createCubeTexture: an explicit mip chain for {size}x{size} faces has {chain} levels (down to 1x1), got {}",
          faces.len()
        ),
      ));
    }
    for (level, entry) in faces.iter::<Value>().enumerate() {
      let level_faces = entry?
        .into_array()
        .ok_or_else(|| throw_str(&ctx, &format!("createCubeTexture: level {level} must be an array of 6 faces")))?;
      let edge = alloy::mip_size(size, level as u32);
      collect_faces(&ctx, &level_faces, edge, format, &mut pixels, &format!("level {level} "))?;
    }
  } else {
    collect_faces(&ctx, &faces, size, format, &mut pixels, "")?;
  }
  let sampler = collect_sampler_defaulting(&ctx, &opts.0, format, "createCubeTexture", explicit.then_some(true))?;
  if explicit && !sampler.mipmap {
    return Err(throw_str(
      &ctx,
      "createCubeTexture: explicit mip levels are the chain mipmap sampling reads; drop mipmap: false",
    ));
  }
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .create_cube_texture(size, pixels, sampler, format, label)
    .map_err(|e| throw_str(&ctx, &format!("createCubeTexture: {e}")))?;
  st.created.borrow_mut().insert(id);
  Ok(id)
}

// Six faces of one cube level, each `edge` x `edge` at `format`, appended
// to `pixels` in GL order; `where` prefixes the face index in messages
// ("level 2 face 1") for a chain upload.
fn collect_faces(
  ctx: &Ctx<'_>,
  faces: &Array<'_>,
  edge: u32,
  format: alloy::TextureFormat,
  pixels: &mut Vec<Vec<u8>>,
  where_: &str,
) -> rquickjs::Result<()> {
  if faces.len() != alloy::CUBE_FACES {
    return Err(throw_str(
      ctx,
      &format!("createCubeTexture: {where_}faces must be 6 buffers (+X, -X, +Y, -Y, +Z, -Z), got {}", faces.len()),
    ));
  }
  let expected = format.byte_len(edge, edge);
  for (i, face) in faces.iter::<Value>().enumerate() {
    let data = PixelData::collect(ctx, face?, format, "createCubeTexture")?;
    let bytes = data.bytes(ctx, "createCubeTexture")?;
    if bytes.len() != expected {
      return Err(throw_str(
        ctx,
        &format!(
          "createCubeTexture: {where_}face {i} is {} bytes, expected {expected} ({edge}x{edge} {})",
          bytes.len(),
          format.name()
        ),
      ));
    }
    pixels.push(bytes.to_vec());
  }
  Ok(())
}

// A 3D texture: `depth` slices of `width` x `height` at the declared
// format, `data` the whole volume slice-major (texel (x, y, z) at
// ((z * height + y) * width + x) texels; same view-type rule as
// createTexture), sampled by position through a `sampler3D` with hardware
// trilinear filtering. Mutable: uploadTexture rewrites the whole volume or
// a box of it. Sampler options are the createTexture set; `wrap` applies on
// all three axes; a chain halves depth too.
fn create_texture_3d(
  ctx: Ctx<'_>,
  data: Value<'_>,
  width: u32,
  height: u32,
  depth: u32,
  opts: OptArg<Object<'_>>,
) -> rquickjs::Result<u64> {
  create_volume(ctx, TextureShape::D3, data, width, height, depth, opts, "createTexture3D")
}

// An array texture: `layers` same-size layers of `width` x `height` at the
// declared format, `data` the layers back to back (layer-major; same
// view-type rule as createTexture), sampled by layer through a
// `sampler2DArray` (the layer coordinate is an unnormalized index). Mutable
// like a 3D texture: uploadTexture rewrites the whole array or a box of it
// (`z` the layer). `wrap` applies within a layer; a chain is per layer.
fn create_array_texture(
  ctx: Ctx<'_>,
  data: Value<'_>,
  width: u32,
  height: u32,
  layers: u32,
  opts: OptArg<Object<'_>>,
) -> rquickjs::Result<u64> {
  create_volume(ctx, TextureShape::D2Array, data, width, height, layers, opts, "createArrayTexture")
}

// The one create behind both volume shapes: exactly one volume of pixels
// (`depth` x the frame size - a wrong size is the likelier bug, so no
// "at least" like createMutableTexture; alloy sizes it), the shared
// sampler, format and label options, alloy's limit and shape validation.
#[allow(clippy::too_many_arguments)]
fn create_volume(
  ctx: Ctx<'_>,
  shape: TextureShape,
  data: Value<'_>,
  width: u32,
  height: u32,
  depth: u32,
  opts: OptArg<Object<'_>>,
  api: &str,
) -> rquickjs::Result<u64> {
  let format = collect_format(&ctx, &opts.0, api)?;
  if format.is_compressed() {
    return Err(throw_str(
      &ctx,
      &format!("{api}: {} is a 2D format; {} takes the uncompressed formats", format.name(), shape.describe()),
    ));
  }
  let data = PixelData::collect(&ctx, data, format, api)?;
  let pixels = data.bytes(&ctx, api)?;
  let sampler = collect_sampler(&ctx, &opts.0, format, api)?;
  // The byte count is alloy's check, after the extent: an over-limit depth
  // names the limit, not the byte count it implies.
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .create_volume_texture(shape, width, height, depth, pixels, sampler, format, label)
    .map_err(|e| throw_str(&ctx, &format!("{api}: {e}")))?;
  st.created.borrow_mut().insert(id);
  Ok(id)
}

// A mutable texture is created exactly like an immutable one; "mutable" only
// signals intent to update it later via uploadTexture. The seed buffer may be
// larger than one frame (uploadTexture takes an offset), so only require that
// the first frame fits.
// A mutable texture seeded with `data`, or - `data` null or undefined -
// allocated at its size with unspecified contents, for a texture its
// owner fills through uploadTexture before anything samples it (a large
// block uploaded in row bands, a stream whose producer writes the first
// frame).
fn create_mutable_texture(
  ctx: Ctx<'_>,
  data: OptArg<Value<'_>>,
  width: u32,
  height: u32,
  opts: OptArg<Object<'_>>,
) -> rquickjs::Result<u64> {
  let format = collect_format(&ctx, &opts.0, "createMutableTexture")?;
  if format.is_compressed() {
    return Err(throw_str(
      &ctx,
      &format!(
        "createMutableTexture: {} is create-once (no uploadTexture into compressed storage); use createTexture",
        format.name()
      ),
    ));
  }
  let frame_size = format.byte_len(width, height);
  let seed = match data.0 {
    Some(value) if !value.is_null() => Some(PixelData::collect(&ctx, value, format, "createMutableTexture")?),
    _ => None,
  };
  let all = match &seed {
    Some(data) => data.bytes(&ctx, "createMutableTexture")?,
    None => &[],
  };
  if seed.is_some() && all.len() < frame_size {
    return Err(throw_str(
      &ctx,
      &format!("createMutableTexture: need at least {frame_size} bytes ({}), got {}", format.name(), all.len()),
    ));
  }
  let sampler = collect_sampler(&ctx, &opts.0, format, "createMutableTexture")?;
  let label = collect_label(&opts.0)?;
  let pixels = if seed.is_some() { &all[..frame_size] } else { all };
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .create_texture_from_pixels(width, height, pixels, sampler, format, label)
    .map_err(|e| throw_str(&ctx, &format!("createMutableTexture: {e}")))?;
  st.created.borrow_mut().insert(id);
  Ok(id)
}

// The region an upload's third argument names: a rect of a 2D texture or
// a box of a volume (a 3D or array texture), told apart by the box's own
// fields (`z`, `depth`); alloy rejects the form that does not fit the id.
enum UploadRegion {
  Rect { x: u32, y: u32, width: u32, height: u32 },
  Box { x: u32, y: u32, z: u32, width: u32, height: u32, depth: u32 },
}

// Decode a rect `{ x, y, width, height }` or a box `{ x, y, z, width,
// height, depth }`: every field a non-negative integer.
fn collect_upload_region(ctx: &Ctx<'_>, obj: &Object<'_>) -> rquickjs::Result<UploadRegion> {
  let is_box = obj.contains_key("z")? || obj.contains_key("depth")?;
  let kind = if is_box { "box" } else { "rect" };
  let field = |name: &str| -> rquickjs::Result<u32> {
    let v: f64 =
      obj.get(name).map_err(|_| throw_str(ctx, &format!("uploadTexture: the {kind} needs a numeric {name}")))?;
    if v.fract() != 0.0 || v < 0.0 || v > u32::MAX as f64 {
      return Err(throw_str(ctx, &format!("uploadTexture: {kind} {name} must be a non-negative integer, got {v}")));
    }
    Ok(v as u32)
  };
  if is_box {
    Ok(UploadRegion::Box {
      x: field("x")?,
      y: field("y")?,
      z: field("z")?,
      width: field("width")?,
      height: field("height")?,
      depth: field("depth")?,
    })
  } else {
    Ok(UploadRegion::Rect { x: field("x")?, y: field("y")?, width: field("width")?, height: field("height")? })
  }
}

// The caller passes the pixel buffer on every upload (it already holds it),
// so nothing is pinned on the Rust side. `data` may hold multiple frames
// (or volumes); a numeric `at` selects the one to upload by offset. A rect
// `at` (`{ x, y, width, height }`) uploads `data` as exactly that rect of
// a 2D texture instead (GL's texSubImage2D with an offset): what a runtime
// atlas packer writes a cell with. A box `at` (`{ x, y, z, width, height,
// depth }`) is the same for a 3D or array texture (texSubImage3D; `z` the
// slice or layer): one brick of a pool, one layer of an array. Reading the
// buffer is zero-copy.
fn upload_texture<'js>(ctx: Ctx<'js>, id: u64, data: Value<'js>, at: OptArg<Value<'js>>) -> rquickjs::Result<()> {
  let st = state(&ctx);
  let format = st.gui.alloy.texture_format(id).map_err(|e| throw_str(&ctx, &format!("uploadTexture: {e}")))?;
  let data = PixelData::collect(&ctx, data, format, "uploadTexture")?;
  let pixels = data.bytes(&ctx, "uploadTexture")?;
  let region = match at.0 {
    Some(value) if value.is_object() => {
      let obj = value.into_object().expect("checked is_object");
      Some(collect_upload_region(&ctx, &obj)?)
    }
    Some(value) if value.is_undefined() => None,
    Some(value) => {
      let offset: f64 = value.as_number().ok_or_else(|| {
        throw_str(
          &ctx,
          "uploadTexture: the third argument is a frame offset (number), a rect ({ x, y, width, height }) or a box ({ x, y, z, width, height, depth })",
        )
      })?;
      if offset.fract() != 0.0 || offset < 0.0 {
        return Err(throw_str(&ctx, &format!("uploadTexture: offset must be a non-negative integer, got {offset}")));
      }
      st.gui
        .alloy
        .update_texture(id, pixels, offset as usize)
        .map_err(|e| throw_str(&ctx, &format!("uploadTexture: {e}")))?;
      st.gui.platform.request_frame();
      return Ok(());
    }
    None => None,
  };
  match region {
    Some(UploadRegion::Rect { x, y, width, height }) => st
      .gui
      .alloy
      .update_texture_rects(id, vec![TextureRect { x, y, width, height, pixels: pixels.to_vec() }])
      .map_err(|e| throw_str(&ctx, &format!("uploadTexture: {e}")))?,
    Some(UploadRegion::Box { x, y, z, width, height, depth }) => st
      .gui
      .alloy
      .update_texture_box(id, TextureBox { x, y, z, width, height, depth, pixels: pixels.to_vec() })
      .map_err(|e| throw_str(&ctx, &format!("uploadTexture: {e}")))?,
    None => st.gui.alloy.update_texture(id, pixels, 0).map_err(|e| throw_str(&ctx, &format!("uploadTexture: {e}")))?,
  }
  // New texture content changes the screen without any tree mutation.
  st.gui.platform.request_frame();
  Ok(())
}

// An id-stable resize: replaces the texture's storage at the same id, so
// `<texture src>` references and shader sampler bindings stay valid (the
// sampling shaders re-render). `data` seeds the new size and, like
// createMutableTexture, must hold at least one frame. Alloy validates the
// id (render targets are rejected there; those resize via setTargetSize).
fn resize_texture(ctx: Ctx<'_>, id: u64, data: Value<'_>, width: u32, height: u32) -> rquickjs::Result<()> {
  let st = state(&ctx);
  let format = st.gui.alloy.texture_format(id).map_err(|e| throw_str(&ctx, &format!("resizeTexture: {e}")))?;
  let data = PixelData::collect(&ctx, data, format, "resizeTexture")?;
  let pixels = data.bytes(&ctx, "resizeTexture")?;
  st.gui
    .alloy
    .resize_texture(id, width, height, pixels)
    .map_err(|e| throw_str(&ctx, &format!("resizeTexture: {e}")))?;
  // The replacement changes the screen without any tree mutation.
  st.gui.platform.request_frame();
  Ok(())
}

fn create_shader_texture(
  ctx: Ctx<'_>,
  fragment_src: String,
  width: u32,
  height: u32,
  params: Option<Object<'_>>,
  opts: OptArg<Object<'_>>,
) -> rquickjs::Result<u64> {
  let params = match &params {
    Some(o) => collect_params(&ctx, o, "createShaderTexture")?,
    None => Vec::new(),
  };
  let textures = match &opts.0 {
    Some(o) => match o.get::<_, Option<Object>>("textures")? {
      Some(t) => collect_textures(&ctx, &t, "createShaderTexture")?,
      None => Vec::new(),
    },
    None => Vec::new(),
  };
  let sampler = collect_sampler(&ctx, &opts.0, alloy::TextureFormat::Rgba8, "createShaderTexture")?;
  let header = collect_header(&opts.0, true)?;
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .create_shader_texture(width, height, &fragment_src, header, &params, &textures, sampler, label)
    .map_err(|e| throw_str(&ctx, &format!("createShaderTexture: {e}")))?;
  st.created.borrow_mut().insert(id);
  Ok(id)
}

// createPipelineTexture(vertexSrc, fragmentSrc, width, height, params?,
// opts?) -> texture id: the fused convenience, taking the draw-state
// options AND the target options in one bag (params is its own argument).
// Vocabulary parses here; alloy validates the rest.
fn create_pipeline_texture(
  ctx: Ctx<'_>,
  vertex_src: String,
  fragment_src: String,
  width: u32,
  height: u32,
  params: Option<Object<'_>>,
  opts: OptArg<Object<'_>>,
) -> rquickjs::Result<u64> {
  let (pipeline, buffers) = collect_pipeline_desc(&ctx, &opts.0, true, "createPipelineTexture")?;
  let target = collect_target_half(&ctx, &opts.0, width, height, "createPipelineTexture")?;
  let entry = collect_entry_half(&ctx, 0, &params, &opts.0, Some(buffers), "createPipelineTexture")?;
  let header = collect_header(&opts.0, true)?;
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .create_pipeline_texture(alloy::PipelineSpec { vertex_src, fragment_src, header, pipeline, target, entry })
    .map_err(|e| throw_str(&ctx, &format!("createPipelineTexture: {e}")))?;
  st.created.borrow_mut().insert(id);
  Ok(id)
}

// createRenderPipeline(program, opts?) -> pipeline id: pair a linked
// program with draw state. Its own id space (like programs and buffers);
// creating one compiles nothing.
fn create_render_pipeline(ctx: Ctx<'_>, program: u64, opts: OptArg<Object<'_>>) -> rquickjs::Result<u64> {
  let (desc, _) = collect_pipeline_desc(&ctx, &opts.0, false, "createRenderPipeline")?;
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .create_render_pipeline(program, desc, label)
    .map_err(|e| throw_str(&ctx, &format!("createRenderPipeline: {e}")))?;
  st.created_pipelines.borrow_mut().insert(id);
  Ok(id)
}

fn destroy_render_pipeline(ctx: Ctx<'_>, id: u64) {
  let st = state(&ctx);
  st.created_pipelines.borrow_mut().remove(&id);
  st.gui.alloy.destroy_render_pipeline(id);
}

// Raw stage compile: complete GLSL ES by default, the standard header on
// explicit request. Compile errors throw here, at a call site the app
// chose.
fn compile_shader(ctx: Ctx<'_>, stage: String, source: String, opts: OptArg<Object<'_>>) -> rquickjs::Result<u64> {
  let stage = alloy::ShaderStage::parse(&stage).map_err(|e| throw_str(&ctx, &format!("compileShader: {e}")))?;
  let header = collect_header(&opts.0, false)?;
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .compile_shader_stage(stage, &source, header)
    .map_err(|e| throw_str(&ctx, &format!("compileShader: {e}")))?;
  st.created_stages.borrow_mut().insert(id);
  Ok(id)
}

// Link two compiled stages into a program: the handle targets (and later
// the window effect) are created from. Link errors throw here.
fn link_program(ctx: Ctx<'_>, vertex: u64, fragment: u64, opts: OptArg<Object<'_>>) -> rquickjs::Result<u64> {
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .link_shader_program(vertex, fragment, label)
    .map_err(|e| throw_str(&ctx, &format!("linkProgram: {e}")))?;
  st.created_programs.borrow_mut().insert(id);
  Ok(id)
}

// compileFragmentProgram(fragmentSrc, opts?) -> program id: the fragment
// contract over the runtime's covering-triangle vertex stage, as one
// linked program (compile and link errors throw here). `header` defaults
// to true: the fragment contract header is prepended.
fn compile_fragment_program(ctx: Ctx<'_>, source: String, opts: OptArg<Object<'_>>) -> rquickjs::Result<u64> {
  let header = collect_header(&opts.0, true)?;
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .compile_fragment_program(&source, header, label)
    .map_err(|e| throw_str(&ctx, &format!("compileFragmentProgram: {e}")))?;
  st.created_programs.borrow_mut().insert(id);
  Ok(id)
}

// The async twins of the compiling calls (okf/done/
// gpu-async-compile-readback.md): the sync form's checks throw here, at the
// call, under the twin's name; the reserved id is tracked for reload
// cleanup at once; the compile or link runs as an alloy job and settles the
// promise from `tick`, with the sync form's message on a failure.

/// The in-flight hold of an async job, handed to alloy as the job's
/// `landed`: taken at the call, dropped on the raster thread once the
/// result is in the mailbox and its frame requested (the glyph cells'
/// pattern, font.rs). Settle waits for the work, then runs the frame that
/// delivers it; a hold kept until the delivery would leave it waiting for a
/// frame it never steps.
fn job_landed(ctx: &Ctx<'_>, kind: &'static str) -> alloy::GpuJobLanded {
  let hold = PendingOps::of(ctx).in_flight(kind);
  Box::new(move || drop(hold))
}

/// A promise for an async job of `api`, its sides stored under a fresh key.
fn job_promise<'js>(ctx: &Ctx<'js>, st: &TextureInner, api: &'static str) -> rquickjs::Result<(Promise<'js>, u64)> {
  let (promise, resolve, reject) = Promise::new(ctx)?;
  let key = st.next_job.get();
  st.next_job.set(key + 1);
  let sides =
    JobPromise { api, resolve: Persistent::save(ctx, resolve), reject: Persistent::save(ctx, reject), tracked: None };
  st.job_promises.borrow_mut().insert(key, sides);
  Ok((promise, key))
}

/// The alloy callback of job `key`: at delivery, move its outcome and its
/// promise sides into the settle queue, and on a failure untrack the id it
/// reserved. Holds the state weakly: after a reload the engine is gone and
/// the outcome with it (the reload destroyed the reserved id, which frees
/// the result).
fn job_done<T: 'static>(st: &Rc<TextureInner>, key: u64, value: fn(T) -> SettleValue) -> alloy::GpuJobDone<T> {
  let weak = Rc::downgrade(st);
  Box::new(move |result| {
    let Some(st) = weak.upgrade() else { return };
    let Some(JobPromise { api, resolve, reject, tracked }) = st.job_promises.borrow_mut().remove(&key) else { return };
    if let (Err(_), Some((set, id))) = (&result, tracked) {
      st.tracked(set).borrow_mut().remove(&id);
    }
    let result = result.map(value).map_err(|e| format!("{api}: {e}"));
    st.settles.borrow_mut().push(Settle { result, resolve, reject });
  })
}

/// Close an async job's call: on Ok, track the reserved id (`set`) for
/// reload cleanup and hand out the promise; on Err (a check at the call),
/// drop the promise sides and throw under the twin's name.
fn job_issued<'js>(
  ctx: &Ctx<'js>,
  st: &TextureInner,
  key: u64,
  set: Tracked,
  issued: Result<u64, String>,
  promise: Promise<'js>,
) -> rquickjs::Result<Promise<'js>> {
  match issued {
    Ok(id) => {
      st.tracked(set).borrow_mut().insert(id);
      if let Some(sides) = st.job_promises.borrow_mut().get_mut(&key) {
        sides.tracked = Some((set, id));
      }
      Ok(promise)
    }
    Err(e) => {
      let api = st.job_promises.borrow_mut().remove(&key).map_or("gpu", |sides| sides.api);
      Err(throw_str(ctx, &format!("{api}: {e}")))
    }
  }
}

// compileShaderAsync(stage, source, opts?) -> Promise<stage id>.
fn compile_shader_async<'js>(
  ctx: Ctx<'js>,
  stage: String,
  source: String,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
  const API: &str = "compileShaderAsync";
  let stage = alloy::ShaderStage::parse(&stage).map_err(|e| throw_str(&ctx, &format!("{API}: {e}")))?;
  let header = collect_header(&opts.0, false)?;
  let st = state(&ctx);
  let (promise, key) = job_promise(&ctx, &st, API)?;
  let done = job_done(&st, key, SettleValue::Id);
  let landed = job_landed(&ctx, "gpu compile");
  let issued = st.gui.alloy.compile_shader_stage_async(stage, &source, header, landed, done);
  job_issued(&ctx, &st, key, Tracked::Stages, issued, promise)
}

// linkProgramAsync(vertex, fragment, opts?) -> Promise<program id>.
fn link_program_async<'js>(
  ctx: Ctx<'js>,
  vertex: u64,
  fragment: u64,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
  const API: &str = "linkProgramAsync";
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let (promise, key) = job_promise(&ctx, &st, API)?;
  let done = job_done(&st, key, SettleValue::Id);
  let landed = job_landed(&ctx, "gpu compile");
  let issued = st.gui.alloy.link_shader_program_async(vertex, fragment, label, landed, done);
  job_issued(&ctx, &st, key, Tracked::Programs, issued, promise)
}

// compileFragmentProgramAsync(fragmentSrc, opts?) -> Promise<program id>;
// `header` defaults to true, as on the sync form.
fn compile_fragment_program_async<'js>(
  ctx: Ctx<'js>,
  source: String,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
  const API: &str = "compileFragmentProgramAsync";
  let header = collect_header(&opts.0, true)?;
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let (promise, key) = job_promise(&ctx, &st, API)?;
  let done = job_done(&st, key, SettleValue::Id);
  let landed = job_landed(&ctx, "gpu compile");
  let issued = st.gui.alloy.compile_fragment_program_async(&source, header, label, landed, done);
  job_issued(&ctx, &st, key, Tracked::Programs, issued, promise)
}

// createShaderTextureAsync(fragmentSrc, width, height, params?, opts?) ->
// Promise<texture id>: createShaderTexture's arguments, decoded the same way.
fn create_shader_texture_async<'js>(
  ctx: Ctx<'js>,
  fragment_src: String,
  width: u32,
  height: u32,
  params: Option<Object<'js>>,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
  const API: &str = "createShaderTextureAsync";
  let params = match &params {
    Some(o) => collect_params(&ctx, o, API)?,
    None => Vec::new(),
  };
  let textures = match &opts.0 {
    Some(o) => match o.get::<_, Option<Object>>("textures")? {
      Some(t) => collect_textures(&ctx, &t, API)?,
      None => Vec::new(),
    },
    None => Vec::new(),
  };
  let sampler = collect_sampler(&ctx, &opts.0, alloy::TextureFormat::Rgba8, API)?;
  let header = collect_header(&opts.0, true)?;
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let (promise, key) = job_promise(&ctx, &st, API)?;
  let done = job_done(&st, key, SettleValue::Id);
  let landed = job_landed(&ctx, "gpu compile");
  let issued = st.gui.alloy.create_shader_texture_async(
    width,
    height,
    &fragment_src,
    header,
    &params,
    &textures,
    sampler,
    label,
    landed,
    done,
  );
  job_issued(&ctx, &st, key, Tracked::Textures, issued, promise)
}

// createPipelineTextureAsync(vertexSrc, fragmentSrc, width, height, params?,
// opts?) -> Promise<texture id>: createPipelineTexture's arguments, decoded
// the same way.
fn create_pipeline_texture_async<'js>(
  ctx: Ctx<'js>,
  vertex_src: String,
  fragment_src: String,
  width: u32,
  height: u32,
  params: Option<Object<'js>>,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
  const API: &str = "createPipelineTextureAsync";
  let (pipeline, buffers) = collect_pipeline_desc(&ctx, &opts.0, true, API)?;
  let target = collect_target_half(&ctx, &opts.0, width, height, API)?;
  let entry = collect_entry_half(&ctx, 0, &params, &opts.0, Some(buffers), API)?;
  let header = collect_header(&opts.0, true)?;
  let st = state(&ctx);
  let (promise, key) = job_promise(&ctx, &st, API)?;
  let done = job_done(&st, key, SettleValue::Id);
  let landed = job_landed(&ctx, "gpu compile");
  let spec = alloy::PipelineSpec { vertex_src, fragment_src, header, pipeline, target, entry };
  let issued = st.gui.alloy.create_pipeline_texture_async(spec, landed, done);
  job_issued(&ctx, &st, key, Tracked::Textures, issued, promise)
}

fn destroy_shader(ctx: Ctx<'_>, id: u64) {
  let st = state(&ctx);
  st.created_stages.borrow_mut().remove(&id);
  st.gui.alloy.destroy_shader_stage(id);
}

// createShaderTarget(pipeline, width, height, params?, opts?) -> texture
// id: the per-target half over a render pipeline. Draw-state keys in opts
// throw (they belong to createRenderPipeline).
fn create_shader_target(
  ctx: Ctx<'_>,
  pipeline: u64,
  width: u32,
  height: u32,
  params: Option<Object<'_>>,
  opts: OptArg<Object<'_>>,
) -> rquickjs::Result<u64> {
  reject_pipeline_keys(&ctx, &opts.0, "createShaderTarget")?;
  let (spec, entry) = collect_target_spec(&ctx, &params, &opts.0, width, height, "createShaderTarget")?;
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .create_shader_target(pipeline, spec, entry)
    .map_err(|e| throw_str(&ctx, &format!("createShaderTarget: {e}")))?;
  st.created.borrow_mut().insert(id);
  Ok(id)
}

// programAttributes(program) -> [{ name, format }]: the vertex attributes
// the linked program actually reads, as the compiler left them - the
// list a pipeline's buffer layouts must cover. Answered from the UI-side
// mirror, no raster round trip.
fn program_attributes<'js>(ctx: Ctx<'js>, id: u64) -> rquickjs::Result<Array<'js>> {
  let table =
    state(&ctx).gui.alloy.program_attributes(id).map_err(|e| throw_str(&ctx, &format!("programAttributes: {e}")))?;
  let arr = Array::new(ctx.clone())?;
  for (i, (name, format)) in table.iter().enumerate() {
    let obj = Object::new(ctx.clone())?;
    define_field(&obj, "name", name.as_str())?;
    define_field(&obj, "format", format.name())?;
    define_element(&arr, i, obj)?;
  }
  Ok(arr)
}

fn destroy_program(ctx: Ctx<'_>, id: u64) {
  let st = state(&ctx);
  st.created_programs.borrow_mut().remove(&id);
  st.gui.alloy.destroy_shader_program(id);
}

// createPaintShader(fragmentSrc, opts?) -> paint shader id: a fragment
// program a `<shader>` element draws straight into the frame, linked
// behind the renderer's own vertex stage. Link errors throw here.
fn create_paint_shader(ctx: Ctx<'_>, source: String, opts: OptArg<Object<'_>>) -> rquickjs::Result<u64> {
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .create_paint_shader(&source, label)
    .map_err(|e| throw_str(&ctx, &format!("createPaintShader: {e}")))?;
  st.created_paint_shaders.borrow_mut().insert(id);
  Ok(id)
}

// createPaintShaderAsync(fragmentSrc, opts?) -> Promise<paint shader id>:
// the source rule throws here; the link settles the promise from `tick`.
fn create_paint_shader_async<'js>(
  ctx: Ctx<'js>,
  source: String,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
  const API: &str = "createPaintShaderAsync";
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let (promise, key) = job_promise(&ctx, &st, API)?;
  let done = job_done(&st, key, SettleValue::Id);
  let landed = job_landed(&ctx, "gpu compile");
  let issued = st.gui.alloy.create_paint_shader_async(&source, label, landed, done);
  job_issued(&ctx, &st, key, Tracked::PaintShaders, issued, promise)
}

fn destroy_paint_shader(ctx: Ctx<'_>, id: u64) {
  let st = state(&ctx);
  st.created_paint_shaders.borrow_mut().remove(&id);
  st.gui.alloy.destroy_paint_shader(id);
}

// createBuffer(data | byteLength): bytes seed the buffer; a number makes
// a zeroed one, the natural create for buffers filled through the write
// lease (beginBufferWrite) where initial contents would be dead weight.
fn create_buffer(ctx: Ctx<'_>, data: Value<'_>, opts: OptArg<Object<'_>>) -> rquickjs::Result<u64> {
  let label = collect_label(&opts.0)?;
  let st = state(&ctx);
  let id = if let Some(n) = data.as_number() {
    if !(n.is_finite() && n >= 0.0 && n.fract() == 0.0) {
      return Err(throw_str(&ctx, &format!("createBuffer: byteLength must be a non-negative integer, got {n}")));
    }
    st.gui
      .alloy
      .create_gpu_buffer_zeroed(n as usize, label)
      .map_err(|e| throw_str(&ctx, &format!("createBuffer: {e}")))?
  } else {
    let data = TypedArray::<u8>::from_value(data)
      .map_err(|_| throw_str(&ctx, "createBuffer: expected a Uint8Array or a byteLength number"))?;
    let bytes = bytes_of(&ctx, &data, "createBuffer")?;
    st.gui.alloy.create_gpu_buffer(bytes, label).map_err(|e| throw_str(&ctx, &format!("createBuffer: {e}")))?
  };
  st.created_buffers.borrow_mut().insert(id);
  Ok(id)
}

// The zero-copy write pair. begin hands JS a view over a runtime-owned
// staging block (contents UNSPECIFIED - a recycled block holds what was
// published the time before last, so fill everything you publish); end
// detaches the view FIRST, then publishes the prefix by moving the block
// to the raster thread - no copy anywhere on the CPU path. end always
// closes the lease, error or not; byteLength 0 cancels.
// begin returns an ArrayBuffer whose 'js lifetime must unify with the Ctx
// arg, hence the explicit lifetime (the readTexture/captureSnapshot rule).
fn begin_buffer_write<'js>(ctx: Ctx<'js>, id: u64) -> rquickjs::Result<ArrayBuffer<'js>> {
  let st = state(&ctx);
  if st.open_buffer_writes.borrow().contains_key(&id) {
    return Err(throw_str(&ctx, &format!("beginBufferWrite: buffer {id} already has an open write")));
  }
  let (ptr, len) =
    st.gui.alloy.begin_buffer_write(id).map_err(|e| throw_str(&ctx, &format!("beginBufferWrite: {e}")))?;
  let view = match array_buffer_over(&ctx, ptr, len) {
    Ok(view) => view,
    Err(e) => {
      // The lease is open in alloy but no JS view exists: cancel it so the
      // id is not wedged.
      st.gui.alloy.end_buffer_write(id, 0).ok();
      return Err(e);
    }
  };
  let saved = Persistent::save(&ctx, view.clone());
  st.open_buffer_writes.borrow_mut().insert(id, OpenLease { view: saved, size: len });
  Ok(view)
}

fn end_buffer_write(ctx: Ctx<'_>, id: u64, byte_length: OptArg<usize>) -> rquickjs::Result<()> {
  let st = state(&ctx);
  let lease = st
    .open_buffer_writes
    .borrow_mut()
    .remove(&id)
    .ok_or_else(|| throw_str(&ctx, &format!("endBufferWrite: buffer {id} has no open write")))?;
  // Detach before the block moves: a JS write after this point lands in
  // a zero-length view, never in bytes the raster thread is reading.
  if let Ok(mut view) = lease.view.restore(&ctx) {
    view.detach();
  }
  let len = byte_length.0.unwrap_or(lease.size);
  st.gui.alloy.end_buffer_write(id, len).map_err(|e| throw_str(&ctx, &format!("endBufferWrite: {e}")))?;
  if len > 0 {
    // New buffer contents change the screen without any tree mutation.
    st.gui.platform.request_frame();
  }
  Ok(())
}

// A write re-renders the pipelines drawing from the buffer (alloy does
// that), so the screen changes without any tree mutation: request a frame.
fn write_buffer(ctx: Ctx<'_>, id: u64, data: TypedArray<'_, u8>, offset: OptArg<usize>) -> rquickjs::Result<()> {
  let bytes = bytes_of(&ctx, &data, "writeBuffer")?;
  let st = state(&ctx);
  st.gui
    .alloy
    .write_gpu_buffer(id, bytes, offset.0.unwrap_or(0))
    .map_err(|e| throw_str(&ctx, &format!("writeBuffer: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

// Hand a buffer's full record set to the engine (the record-transfer
// form): the core's order mirror takes ownership of a copy, so the app
// keeps none - the ordered entry sorts and republishes from the mirror
// (first publish at attach, re-sorts on direction changes, prefix
// republishes on instance-count changes). The optional key ({ stride,
// position | field }: the record's byte stride and the key's float
// offset) is the index form's: the mirror then keeps the records' key
// column only. A packed position ({ packed: { format, chunk, bounds },
// order }) brings its chunk table (a Float32Array of six floats per
// chunk) and the draw order (a Uint32Array of record ids), both copied.
// Only the object shape is checked here; the values are alloy's. No
// frame request: nothing draws until an entry attaches over the buffer,
// and that attach requests one.
fn transfer_records(
  ctx: Ctx<'_>,
  id: u64,
  records: TypedArray<'_, u8>,
  key: OptArg<Object<'_>>,
) -> rquickjs::Result<()> {
  let mut packed = None;
  let key = match &key.0 {
    None => None,
    Some(o) => {
      let Some(stride) = o.get::<_, Option<f64>>("stride")? else {
        return Err(throw_str(&ctx, "transferRecords: the record key needs a stride (bytes per record)"));
      };
      let field = o.get::<_, Option<f64>>("field")?;
      let position = o.get::<_, Option<f64>>("position")?;
      let packing = match o.get::<_, Option<Object>>("packed")? {
        None => None,
        Some(p) => {
          let Some(format) = p.get::<_, Option<String>>("format")? else {
            return Err(throw_str(&ctx, "transferRecords: a packed key needs a format"));
          };
          let format =
            alloy::PackedFormat::parse(&format).map_err(|e| throw_str(&ctx, &format!("transferRecords: {e}")))?;
          let Some(bounds) = p.get::<_, Option<TypedArray<f32>>>("bounds")? else {
            return Err(throw_str(&ctx, "transferRecords: a packed key needs its run boxes (bounds, a Float32Array)"));
          };
          let Some(runs) = p.get::<_, Option<TypedArray<u32>>>("runs")? else {
            return Err(throw_str(&ctx, "transferRecords: a packed key needs its run starts (runs, a Uint32Array)"));
          };
          let Some(ramp) = p.get::<_, Option<TypedArray<f32>>>("ramp")? else {
            return Err(throw_str(&ctx, "transferRecords: a packed key needs its run ramp (ramp, a Float32Array)"));
          };
          let floats = elements_of(&ctx, &bounds, "transferRecords")?;
          if floats.len() % 6 != 0 {
            return Err(throw_str(&ctx, "transferRecords: the run boxes are six floats per run (min xyz, max xyz)"));
          }
          let bounds: Vec<[f32; 6]> = floats.chunks_exact(6).map(|b| [b[0], b[1], b[2], b[3], b[4], b[5]]).collect();
          let starts = elements_of(&ctx, &runs, "transferRecords")?.to_vec();
          let ramp = elements_of(&ctx, &ramp, "transferRecords")?.to_vec();
          packed = Some(alloy::RunTable { bounds, starts, ramp });
          Some(alloy::PackedKey { format })
        }
      };
      Some(
        alloy::KeyColumn::parse(stride, field, position, packing)
          .map_err(|e| throw_str(&ctx, &format!("transferRecords: {e}")))?,
      )
    }
  };
  let bytes = bytes_of(&ctx, &records, "transferRecords")?;
  let st = state(&ctx);
  st.gui
    .alloy
    .instance_order_records(id, bytes, key, packed)
    .map_err(|e| throw_str(&ctx, &format!("transferRecords: {e}")))?;
  Ok(())
}

fn destroy_buffer(ctx: Ctx<'_>, id: u64) {
  let st = state(&ctx);
  // A destroy mid-lease detaches the JS view before the block dies with
  // the Context-side lease state.
  if let Some(lease) = st.open_buffer_writes.borrow_mut().remove(&id) {
    if let Ok(mut view) = lease.view.restore(&ctx) {
      view.detach();
    }
  }
  st.created_buffers.borrow_mut().remove(&id);
  st.gui.alloy.destroy_gpu_buffer(id);
}

// Partial draw-entry update: keys present overwrite, absent keys keep
// their current value (the params merge rule). Both range spellings
// marshal through; alloy rejects the pair that does not match the
// entry's mode and validates the merged range against the mirrored
// fetch bound, all at this call site. Buffer keys swap the entry's
// buffers (replace-only, see Context::update_draw) in the same
// transaction, so one call can grow a buffer and extend the range into
// it, and a rejected call changes nothing.
fn set_draw(ctx: Ctx<'_>, id: u64, draw: Object<'_>) -> rquickjs::Result<()> {
  let update = collect_draw_update(&ctx, &draw, "setDraw")?;
  let st = state(&ctx);
  st.gui.alloy.set_draw(id, update).map_err(|e| throw_str(&ctx, &format!("setDraw: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

// createDrawTarget(width, height, params?, opts?) -> texture id: a mesh
// target whose contents are an ordered, mutable list of draws (addDraw /
// removeDraw), over color plus optional target-owned depth storage.
// `params` seeds the SHARED (target-level) params setTargetParams drives
// later - positional like every create's params - and `opts.textures`
// seeds the shared sampler bindings setTargetTextures drives; the rest
// of the options are the target half only, entries carry everything
// else.
fn create_draw_target(
  ctx: Ctx<'_>,
  width: u32,
  height: u32,
  params: Option<Object<'_>>,
  opts: OptArg<Object<'_>>,
) -> rquickjs::Result<u64> {
  let (spec, depth, textures, into) = collect_draw_target_spec(&ctx, &opts.0, width, height, "createDrawTarget")?;
  let format = collect_format(&ctx, &opts.0, "createDrawTarget")?;
  let params = match &params {
    Some(o) => collect_params(&ctx, o, "createDrawTarget")?,
    None => Vec::new(),
  };
  let st = state(&ctx);
  let id = match into {
    Some((parent, x, y)) => st.gui.alloy.create_sub_target(parent, x, y, spec),
    None => st.gui.alloy.create_draw_target(spec, depth, format),
  }
  .map_err(|e| throw_str(&ctx, &format!("createDrawTarget: {e}")))?;
  if !params.is_empty() {
    st.gui.alloy.set_target_params(id, &params).map_err(|e| throw_str(&ctx, &format!("createDrawTarget: {e}")))?;
  }
  if !textures.is_empty() {
    st.gui.alloy.set_target_textures(id, &textures).map_err(|e| throw_str(&ctx, &format!("createDrawTarget: {e}")))?;
  }
  st.created.borrow_mut().insert(id);
  Ok(id)
}

// createCubeDrawTarget(size, params?, opts?) -> texture id: a draw target
// whose output is a `size` x `size` cube map rendered one face at a time
// (renderTarget(id, face)) - the reflection-probe primitive. Options are
// createDrawTarget's minus `into` (no tiles) and with `render` defaulting
// to (and required to be) "manual"; alloy rejects samples and depth
// "texture". `mipmap: true` allocates the chain, renderable level by level
// (renderTarget(id, face, level)); `format` is rgba8 (default) or
// rgba8-srgb (encodes on write, decodes on sample). The face pass inverts the front-face
// rule, so the app renders through an x-mirrored projection (see alloy).
fn create_cube_draw_target(
  ctx: Ctx<'_>,
  size: u32,
  params: Option<Object<'_>>,
  opts: OptArg<Object<'_>>,
) -> rquickjs::Result<u64> {
  if let Some(o) = &opts.0 {
    if !o.get::<_, rquickjs::Value>("into")?.is_undefined() {
      return Err(throw_str(&ctx, "createCubeDrawTarget: a cube draw target has no tiles; drop 'into'"));
    }
    if o.get::<_, Option<String>>("render")?.as_deref() == Some("auto") {
      return Err(throw_str(
        &ctx,
        "createCubeDrawTarget: a cube draw target is manual (rendered face by face); drop render: \"auto\"",
      ));
    }
  }
  let (mut spec, depth, textures, _) = collect_draw_target_spec(&ctx, &opts.0, size, size, "createCubeDrawTarget")?;
  spec.manual = true;
  let format = collect_format(&ctx, &opts.0, "createCubeDrawTarget")?;
  let params = match &params {
    Some(o) => collect_params(&ctx, o, "createCubeDrawTarget")?,
    None => Vec::new(),
  };
  let st = state(&ctx);
  let id = st
    .gui
    .alloy
    .create_cube_draw_target(size, spec, depth, format)
    .map_err(|e| throw_str(&ctx, &format!("createCubeDrawTarget: {e}")))?;
  if !params.is_empty() {
    st.gui.alloy.set_target_params(id, &params).map_err(|e| throw_str(&ctx, &format!("createCubeDrawTarget: {e}")))?;
  }
  if !textures.is_empty() {
    st.gui
      .alloy
      .set_target_textures(id, &textures)
      .map_err(|e| throw_str(&ctx, &format!("createCubeDrawTarget: {e}")))?;
  }
  st.created.borrow_mut().insert(id);
  Ok(id)
}

// depthTexture(target) -> texture id: the depth texture of a draw target
// created with depth: "texture" - a sampler-only id (bind it anywhere a
// texture binds; it dies with its target, destroyTexture on it throws).
fn depth_texture(ctx: Ctx<'_>, target: u64) -> rquickjs::Result<u64> {
  state(&ctx).gui.alloy.depth_texture(target).map_err(|e| throw_str(&ctx, &format!("depthTexture: {e}")))
}

// addDraw(target, pipeline, params?, opts?) -> draw id: add a draw
// entry (same shape as createShaderTarget's per-entry arguments),
// appended, or inserted via opts.before. The returned id is stable
// across add/remove - the handle every per-entry update takes. Alloy
// validates everything at this call site.
fn add_draw(
  ctx: Ctx<'_>,
  target: u64,
  pipeline: u64,
  params: Option<Object<'_>>,
  opts: OptArg<Object<'_>>,
) -> rquickjs::Result<u64> {
  reject_pipeline_keys(&ctx, &opts.0, "addDraw")?;
  reject_layout_buffers(&ctx, &opts.0, "addDraw")?;
  let entry = collect_entry_half(&ctx, pipeline, &params, &opts.0, None, "addDraw")?;
  let before = match &opts.0 {
    Some(o) => o.get::<_, Option<u64>>("before")?,
    None => None,
  };
  let st = state(&ctx);
  let id = st.gui.alloy.add_draw(target, entry, before).map_err(|e| throw_str(&ctx, &format!("addDraw: {e}")))?;
  st.gui.platform.request_frame();
  Ok(id)
}

// setDrawOrder(target, order): reorder the list to a full permutation of
// the current entry ids - the sorting verb.
fn set_draw_order(ctx: Ctx<'_>, target: u64, order: Vec<u64>) -> rquickjs::Result<()> {
  let st = state(&ctx);
  st.gui.alloy.set_draw_order(target, &order).map_err(|e| throw_str(&ctx, &format!("setDrawOrder: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

fn remove_draw(ctx: Ctx<'_>, target: u64, draw: u64) -> rquickjs::Result<()> {
  let st = state(&ctx);
  st.gui.alloy.remove_draw(target, draw).map_err(|e| throw_str(&ctx, &format!("removeDraw: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

// Per-entry params update: setTargetParams addressed to one draw entry.
fn set_draw_params(ctx: Ctx<'_>, target: u64, draw: u64, params: Object<'_>) -> rquickjs::Result<()> {
  let params = collect_params(&ctx, &params, "setDrawParams")?;
  let st = state(&ctx);
  st.gui.alloy.set_draw_params(target, draw, &params).map_err(|e| throw_str(&ctx, &format!("setDrawParams: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

// Target-level params update on any target kind; alloy routes. On a
// single-program target (fragment texture, fixed pipeline target) these
// are the one pass's params, validated strictly. On a draw target they
// are the SHARED params: values every entry reads (a camera's
// view-projection), applied before each entry's own params - an entry
// naming the same uniform overrides the shared value - and coverage may
// be partial down to zero (the apply skips undeclared names; a name no
// entry declares yet is stored for entries added later). Arity is
// validated wherever a name IS declared.
fn set_target_params(ctx: Ctx<'_>, target: u64, params: Object<'_>) -> rquickjs::Result<()> {
  let params = collect_params(&ctx, &params, "setTargetParams")?;
  let st = state(&ctx);
  st.gui.alloy.set_target_params(target, &params).map_err(|e| throw_str(&ctx, &format!("setTargetParams: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

// Params meant for another target: this one gets those it takes
// (Context::carry_target_params). A value of no params shape still throws.
fn carry_target_params(ctx: Ctx<'_>, target: u64, params: Object<'_>) -> rquickjs::Result<()> {
  let params = collect_params(&ctx, &params, "carryTargetParams")?;
  let st = state(&ctx);
  st.gui.alloy.carry_target_params(target, &params);
  st.gui.platform.request_frame();
  Ok(())
}

// Target-level sampler rebind on any target kind; alloy routes (the
// sampler analog of setTargetParams). On a draw target these are the
// SHARED bindings: sources every entry reads (an environment map, a
// LUT), applied where an entry's program declares the name and its own
// bindings do not override it. Alloy validates at this call site
// (coverage, sources, unit budget, cycles).
fn set_target_textures(ctx: Ctx<'_>, target: u64, textures: Object<'_>) -> rquickjs::Result<()> {
  let textures = collect_textures(&ctx, &textures, "setTargetTextures")?;
  let st = state(&ctx);
  st.gui
    .alloy
    .set_target_textures(target, &textures)
    .map_err(|e| throw_str(&ctx, &format!("setTargetTextures: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

// Resize a target of any kind in place: the id, compiled programs,
// last-applied params, sampler bindings, and draw state all carry over,
// and the output re-renders at the new size.
fn set_target_size(ctx: Ctx<'_>, id: u64, width: u32, height: u32) -> rquickjs::Result<()> {
  let st = state(&ctx);
  st.gui.alloy.resize_target(id, width, height).map_err(|e| throw_str(&ctx, &format!("setTargetSize: {e}")))?;
  // New target output changes the screen without any tree mutation.
  st.gui.platform.request_frame();
  Ok(())
}

// setTargetRect(id, { x, y, width, height }): move and resize a
// sub-target's rectangle in its parent (top-left origin). Every key is
// required; the parent re-renders in full.
// Give a mesh target new multisample storage at `samples` in place: the
// resize path with the count changed, everything else carried over.
fn set_target_samples(ctx: Ctx<'_>, id: u64, samples: u32) -> rquickjs::Result<()> {
  let st = state(&ctx);
  st.gui.alloy.set_target_samples(id, samples).map_err(|e| throw_str(&ctx, &format!("setTargetSamples: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

// Change a texture's declared sampling in place: { filter?, wrap?,
// anisotropy?, baseLevel? }, each given or kept (the create options'
// vocabulary). The mip chain is storage, fixed at creation, so `mipmap`
// throws here.
fn set_texture_sampling(ctx: Ctx<'_>, id: u64, update: Object<'_>) -> rquickjs::Result<()> {
  if update.get::<_, Option<Value>>("mipmap")?.is_some_and(|v| !v.is_undefined()) {
    return Err(throw_str(&ctx, "setTextureSampling: mipmap is the chain's storage, fixed at creation"));
  }
  let filter = update.get::<_, Option<String>>("filter")?;
  let wrap = update.get::<_, Option<String>>("wrap")?;
  let anisotropy = update.get::<_, Option<f64>>("anisotropy")?;
  let base_level = update.get::<_, Option<f64>>("baseLevel")?;
  let st = state(&ctx);
  st.gui
    .alloy
    .set_texture_sampling(
      id,
      &alloy::SamplerUpdate { filter: filter.as_deref(), wrap: wrap.as_deref(), anisotropy, base_level },
    )
    .map_err(|e| throw_str(&ctx, &format!("setTextureSampling: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

fn set_target_rect(ctx: Ctx<'_>, id: u64, rect: Object<'_>) -> rquickjs::Result<()> {
  let mut values = [0f64; 4];
  for (slot, key) in values.iter_mut().zip(["x", "y", "width", "height"]) {
    *slot = rect
      .get::<_, Option<f64>>(key)?
      .ok_or_else(|| throw_str(&ctx, &format!("setTargetRect: '{key}' is required")))?;
  }
  let [x, y, width, height] = values;
  if width < 1.0 || height < 1.0 {
    return Err(throw_str(&ctx, "setTargetRect: width and height must be at least 1"));
  }
  let st = state(&ctx);
  st.gui
    .alloy
    .set_target_rect(id, x as i32, y as i32, width as u32, height as u32)
    .map_err(|e| throw_str(&ctx, &format!("setTargetRect: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

// Per-entry sampler rebind: setTargetTextures addressed to one draw entry.
fn set_draw_textures(ctx: Ctx<'_>, target: u64, draw: u64, textures: Object<'_>) -> rquickjs::Result<()> {
  let textures = collect_textures(&ctx, &textures, "setDrawTextures")?;
  let st = state(&ctx);
  st.gui
    .alloy
    .set_draw_textures(target, draw, &textures)
    .map_err(|e| throw_str(&ctx, &format!("setDrawTextures: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

// Per-entry draw range: setDraw addressed to one draw entry, same partial
// merge and mode rule.
fn set_draw_range(ctx: Ctx<'_>, target: u64, draw: u64, update: Object<'_>) -> rquickjs::Result<()> {
  let update = collect_draw_update(&ctx, &update, "setDrawRange")?;
  let st = state(&ctx);
  st.gui.alloy.set_draw_range(target, draw, update).map_err(|e| throw_str(&ctx, &format!("setDrawRange: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

// Per-entry buffer swap: the buffer half of setDraw addressed to one draw
// entry (replace-only; the entry's range is kept and rechecked against
// the new buffers). The same transaction as setDrawRange with only
// buffer keys.
fn set_draw_buffers(ctx: Ctx<'_>, target: u64, draw: u64, update: Object<'_>) -> rquickjs::Result<()> {
  let buffers = collect_buffer_update(&ctx, &update, "setDrawBuffers")?;
  let update = alloy::DrawUpdate { buffers, ..Default::default() };
  let st = state(&ctx);
  st.gui.alloy.set_draw_range(target, draw, update).map_err(|e| throw_str(&ctx, &format!("setDrawBuffers: {e}")))?;
  st.gui.platform.request_frame();
  Ok(())
}

// The explicit render verb for manual targets (render: "manual"); alloy
// validates the mode and queues the pass in call order.
// renderTarget(id, face?): a manual target rendered once, now; `face`
// (0..5) selects the face of a cube draw target and is rejected on a 2D
// one (alloy validates both ways).
// renderTarget(id, face?, level?): `face` is a cube draw target's face,
// `level` the mip level of that face to render into (a mipmapped cube
// target; alloy validates both).
fn render_target(ctx: Ctx<'_>, id: u64, face: OptArg<u32>, level: OptArg<u32>) -> rquickjs::Result<()> {
  let st = state(&ctx);
  st.gui.alloy.render_target(id, face.0, level.0).map_err(|e| throw_str(&ctx, &format!("renderTarget: {e}")))?;
  // New target output changes the screen without any tree mutation.
  st.gui.platform.request_frame();
  Ok(())
}

// The GPU-side seed/history write into a manual target; alloy validates
// ids, sizes, and the mode, and queues the copy in call order.
fn copy_texture(ctx: Ctx<'_>, src: u64, dst: u64) -> rquickjs::Result<()> {
  let st = state(&ctx);
  st.gui.alloy.copy_texture(src, dst).map_err(|e| throw_str(&ctx, &format!("copyTexture: {e}")))?;
  // New target output changes the screen without any tree mutation.
  st.gui.platform.request_frame();
  Ok(())
}

fn destroy_texture(ctx: Ctx<'_>, id: u64) -> rquickjs::Result<()> {
  let st = state(&ctx);
  // A runtime-owned id (snapshot boundary, camera, video) is released by
  // its owner: the boundary's unmount, the session's close.
  if st.gui.alloy.is_borrowed(id) {
    return Err(rquickjs::Exception::throw_message(
      &ctx,
      &format!(
        "Texture {id} is owned by the runtime (a snapshot boundary, camera or video) and is released by its owner"
      ),
    ));
  }
  // A depth texture id is the target's storage, reclaimed with it.
  if let Some(owner) = st.gui.alloy.depth_owner(id) {
    return Err(throw_str(
      &ctx,
      &format!("destroyTexture: texture {id} is the depth texture of target {owner} and dies with it"),
    ));
  }
  st.created.borrow_mut().remove(&id);
  st.gui.alloy.destroy_texture(id);
  // Destruction is deferred to the paint loop's reclamation sweep, which
  // only runs when a frame is produced - request one so a destroy on an
  // otherwise idle app is not stranded.
  st.gui.platform.request_frame();
  Ok(())
}

/// Queue a node capture and return a promise settled from `tick` once alloy
/// renders it on a later paint pass. The completion callback (run on the UI
/// thread with no `Ctx`) only stashes the outcome and the promise sides into
/// `settles`; `tick` does the JS-facing settle (see Settle).
fn capture_snapshot<'js>(ctx: Ctx<'js>, node_id: u64) -> rquickjs::Result<Promise<'js>> {
  let st = state(&ctx);
  let (promise, resolve, reject) = Promise::new(&ctx)?;
  let resolve = Persistent::save(&ctx, resolve);
  let reject = Persistent::save(&ctx, reject);
  // The callback holds an Rc to our state so it can enqueue the outcome. Alloy
  // owns the callback until the capture is serviced, keeping the state alive
  // while the request is in flight (no cycle: alloy is not owned by the state).
  let inner = st.clone();
  st.gui.alloy.request_capture(
    node_id,
    Box::new(move |result| {
      let result =
        result.map(|CaptureInfo { pixels, width, height }| SettleValue::Pixels { width, height, data: pixels });
      inner.settles.borrow_mut().push(Settle { result, resolve, reject });
    }),
  );
  // The capture is serviced during a paint; make sure one happens.
  st.gui.platform.request_frame();
  Ok(promise)
}

/// Frames whose GPU work has completed, as a count (alloy's
/// `Context::retired_frames`): every frame numbered below it has retired.
fn retired_frames(ctx: Ctx<'_>) -> u64 {
  state(&ctx).gui.alloy.retired_frames()
}

/// Frames handed to the raster thread so far, as a count (alloy's
/// `Context::submitted_frames`).
fn submitted_frames(ctx: Ctx<'_>) -> u64 {
  state(&ctx).gui.alloy.submitted_frames()
}

/// Read back any registered texture's current RGBA8 pixels (tightly packed,
/// top-to-bottom) as `{ width, height, data }`. Synchronous: the texture was
/// already rendered on this thread's GL context at creation time, so there is
/// nothing to wait for.
fn read_texture<'js>(ctx: Ctx<'js>, id: u64) -> rquickjs::Result<Object<'js>> {
  let (width, height, pixels) =
    state(&ctx).gui.alloy.read_texture_by_id(id).map_err(|e| throw_str(&ctx, &format!("readTexture: {e}")))?;
  let obj = Object::new(ctx.clone())?;
  define_field(&obj, "width", width)?;
  define_field(&obj, "height", height)?;
  define_field(&obj, "data", TypedArray::new(ctx.clone(), pixels)?)?;
  Ok(obj)
}

/// The async twin of `readTexture`: the same checks throw here; the pixels
/// as of this call are read into a pack buffer and the promise resolves
/// `{ width, height, data }` at the start of a later frame. The read
/// reserves nothing, so there is nothing to track for reload cleanup.
fn read_texture_async<'js>(ctx: Ctx<'js>, id: u64) -> rquickjs::Result<Promise<'js>> {
  const API: &str = "readTextureAsync";
  let st = state(&ctx);
  let (promise, key) = job_promise(&ctx, &st, API)?;
  let done = job_done(&st, key, |(width, height, data)| SettleValue::Pixels { width, height, data });
  let landed = job_landed(&ctx, "gpu readback");
  match st.gui.alloy.read_texture_async(id, landed, done) {
    Ok(()) => Ok(promise),
    Err(e) => {
      st.job_promises.borrow_mut().remove(&key);
      Err(throw_str(&ctx, &format!("{API}: {e}")))
    }
  }
}

/// Reject a settled promise (a capture, an async job) with an Error carrying
/// `msg`.
fn reject_with(ctx: &Ctx<'_>, reject: Persistent<Function<'static>>, msg: &str) {
  let (Ok(func), Ok(error)) = (reject.restore(ctx), Exception::from_message(ctx.clone(), msg)) else {
    return;
  };
  if let Err(e) = func.call::<_, ()>((error,)) {
    log::warn!("[gpu] reject call failed: {e}");
  }
}

/// Whether a captureSnapshot is under way: queued for a paint, or painted
/// and waiting for the frame that settles its promise (see `tick`). Either
/// way it needs a frame to move on.
pub(crate) fn capture_pending(ctx: &Ctx<'_>) -> bool {
  let Some(state) = ctx.userdata::<TextureState>() else {
    return false;
  };
  state.0.gui.alloy.has_pending_captures() || !state.0.settles.borrow().is_empty()
}

/// Whether an async GPU job's result waits for the frame that delivers it
/// (`tick`): what keeps a frame demanded, so a result landing after this
/// frame's delivery is not left waiting on an idle app.
pub(crate) fn jobs_ready(ctx: &Ctx<'_>) -> bool {
  let Some(state) = ctx.userdata::<TextureState>() else {
    return false;
  };
  state.0.gui.alloy.gpu_jobs_ready()
}

/// Per-frame hook (see `frame::advance`). Delivers the async GPU jobs the
/// raster thread completed (their callbacks enqueue the outcomes), then
/// drains the outcomes those and the capture callbacks enqueued and settles
/// each promise.
pub(crate) fn tick(ctx: &Ctx<'_>) {
  let Some(state) = ctx.userdata::<TextureState>() else {
    return;
  };
  state.0.gui.alloy.deliver_gpu_jobs();
  let settles = std::mem::take(&mut *state.0.settles.borrow_mut());
  for Settle { result, resolve, reject } in settles {
    match result {
      Ok(value) => {
        // Plain bytes or an id tracked at the call: nothing to track here.
        let settle = || -> rquickjs::Result<()> {
          let resolve = resolve.restore(ctx)?;
          match value {
            SettleValue::Pixels { width, height, data } => {
              let obj = Object::new(ctx.clone())?;
              define_field(&obj, "width", width)?;
              define_field(&obj, "height", height)?;
              define_field(&obj, "data", TypedArray::new(ctx.clone(), data)?)?;
              resolve.call::<_, ()>((obj,))
            }
            SettleValue::Id(id) => resolve.call::<_, ()>((id,)),
          }
        };
        if let Err(e) = settle() {
          log::warn!("[gpu] resolve failed: {e}");
        }
      }
      Err(error) => reject_with(ctx, reject, &error),
    }
  }
}

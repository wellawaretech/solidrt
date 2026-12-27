use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::{Array, Ctx, Function, IntoJs, JsLifetime, Object, TypedArray, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use taffy::prelude::*;

use crate::alloy_plugins::value::PropValue;
use crate::plugins::marshal::{bytes_of, define_field, elements, elements_of, or_null, OptArg};
use alloy::rendertree::text::glyphs::Hint;
use alloy::rendertree::text::layout::{Run, RunMetrics, Wrap};
use alloy::rendertree::text::{prepare_units, Fallback, PreparedColumns, PreparedRun, RunStyle};
use alloy::rendertree::{
  AnimValue, Element, EventInterest, FrameDriver, Measurable, MeasureContext, Observation, Rect, RenderTree, Text,
  Vector,
};
use alloy::AlloyCommand;
use ore::cursor::{CursorFrame, CursorImage};

thread_local! {
  // setProperty (FFI prop write) calls since the last frame. Bumped in the
  // native setProperty handler below; read and reset each frame by the draw
  // bridge (in lattice) for the debug overlay. Lives on the single JS thread,
  // so no timing call crosses into JS.
  pub static SETPROP_COUNT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

// Marshals a JavaScript value into the engine-independent PropValue that
// rendertree setters consume. This is the FFI boundary: rquickjs types stay on
// this side of it. Errors are real JS exceptions raised while reading the
// value (e.g. a Proxy getter throwing) and propagate to the caller unchanged.
// Shared with the spatial plugin, whose setTransition speaks the same
// transition vocabulary.
pub(crate) fn to_prop_value(value: &Value<'_>) -> rquickjs::Result<PropValue> {
  Ok(if value.is_null() || value.is_undefined() {
    PropValue::Null
  } else if let Some(b) = value.as_bool() {
    PropValue::Bool(b)
  } else if let Some(n) = value.as_number() {
    PropValue::Number(n)
  } else if let Some(s) = value.as_string() {
    match s.to_string() {
      Ok(text) => PropValue::Text(text),
      // A JS string with unpaired surrogates (possible from UTF-16 slicing in
      // text-editing code) is not valid UTF-8; degrade to a lossy copy instead
      // of failing the whole property write over string CONTENT.
      Err(_) => {
        let c = s.clone().to_cstring()?;
        // SAFETY: as_ptr/len delimit the engine-owned byte buffer of this
        // string, alive until `c` drops at the end of this block; the bytes
        // are read once and copied out by from_utf8_lossy.
        let bytes = unsafe { std::slice::from_raw_parts(c.as_ptr() as *const u8, c.len()) };
        PropValue::Text(String::from_utf8_lossy(bytes).into_owned())
      }
    }
  } else if let Some(arr) = value.as_array() {
    let mut items = Vec::with_capacity(arr.len());
    for i in 0..arr.len() {
      items.push(to_prop_value(&arr.get::<Value>(i)?)?);
    }
    PropValue::List(items)
  } else if value.as_function().is_some() {
    // Functions (event handlers) are bound in the JS renderer, not marshalled as
    // data; ignore any that reach here.
    PropValue::Null
  } else if let Some(items) = float_array_items(value) {
    PropValue::List(items)
  } else if let Some(obj) = value.as_object() {
    // Arrays and functions are already handled above, so this is a plain object:
    // marshal its own enumerable keys into a Map, recursing on each value.
    let entries = obj
      .props::<String, Value>()
      .map(|entry| {
        let (k, v) = entry?;
        Ok((k, to_prop_value(&v)?))
      })
      .collect::<rquickjs::Result<Vec<_>>>()?;
    PropValue::Map(entries)
  } else {
    PropValue::Null
  })
}

// A Float32Array/Float64Array marshals as a list of numbers, so the flat
// coordinate props (line `points`) take either. Typed arrays are objects, not
// arrays, so without this they would fall into the Map branch as index-keyed
// entries. The bytes are read through `elements` (None for a detached buffer,
// which marshals as an empty list) rather than `as_slice`, which panics on
// one. Other typed arrays keep falling through.
fn float_array_items(value: &Value<'_>) -> Option<Vec<PropValue>> {
  let obj = value.as_object()?;
  if let Some(ta) = obj.as_typed_array::<f32>() {
    return Some(elements(ta).unwrap_or(&[]).iter().map(|&f| PropValue::Number(f as f64)).collect());
  }
  if let Some(ta) = obj.as_typed_array::<f64>() {
    return Some(elements(ta).unwrap_or(&[]).iter().map(|&f| PropValue::Number(f)).collect());
  }
  None
}

// The font options measureText and prepareText share, onto a Text, through
// the JSX property decoders (one parser for fontWeight and friends). Throws
// on a value that does not decode.
pub(crate) fn apply_font_options<'js>(ctx: &Ctx<'js>, node: &mut Text, opts: &Object<'js>) -> rquickjs::Result<()> {
  for name in
    ["fontFamily", "fontSize", "fontStyle", "fontWeight", "fontStretch", "letterSpacing", "lineHeight", "maxLines"]
  {
    let value: Value<'js> = opts.get(name)?;
    if value.is_undefined() {
      continue;
    }
    super::properties::apply_font_options(node, name, &to_prop_value(&value)?)
      .map_err(|msg| rquickjs::Exception::throw_message(ctx, &msg))?;
  }
  Ok(())
}

// The `runs` option of prepareText: styled ranges in JS (UTF-16) offsets over
// `text`, each object carrying the font options it overrides on `base`.
// Returned in byte offsets for alloy; throws on a range that is out of
// order, overlapping, empty or outside the text.
fn prepared_runs<'js>(
  ctx: &Ctx<'js>,
  text: &str,
  base: &Text,
  list: rquickjs::Array<'js>,
) -> rquickjs::Result<Vec<PreparedRun>> {
  // UTF-16 offset -> byte offset, rounding up to the next char boundary.
  let mut bytes = Vec::with_capacity(text.len() + 1);
  for (at, ch) in text.char_indices() {
    for _ in 0..ch.len_utf16() {
      bytes.push(at);
    }
  }
  bytes.push(text.len());
  let mut runs: Vec<PreparedRun> = Vec::with_capacity(list.len());
  for entry in list.iter::<Object<'js>>() {
    let entry = entry?;
    // A bound that is no number reads as out of range; a getter that throws
    // throws out of the call.
    let start = entry.get::<_, Value<'js>>("start")?.as_number().unwrap_or(-1.0);
    let end = entry.get::<_, Value<'js>>("end")?.as_number().unwrap_or(-1.0);
    let previous_end = runs.last().map_or(0, |r| r.end);
    let len = (bytes.len() - 1) as f64;
    let in_text = start >= 0.0 && end > start && end <= len;
    let (start, end) = if in_text { (bytes[start as usize], bytes[end as usize]) } else { (0, 0) };
    if !in_text || start >= end || start < previous_end {
      return Err(rquickjs::Exception::throw_message(
        ctx,
        &format!("prepareText: runs must be sorted, disjoint, non-empty ranges within the text (run {})", runs.len()),
      ));
    }
    let mut node = base.clone();
    apply_font_options(ctx, &mut node, &entry)?;
    runs.push(PreparedRun { start, end, style: node.run_style() });
  }
  Ok(runs)
}

struct TextSize {
  width: f32,
  height: f32,
}

impl<'js> IntoJs<'js> for TextSize {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let obj = Object::new(ctx.clone())?;
    define_field(&obj, "width", self.width)?;
    define_field(&obj, "height", self.height)?;
    Ok(obj.into_value())
  }
}

// Rect lives in alloy (engine-free), so the rquickjs IntoJs conversion cannot
// be a trait impl on it (orphan rule). Wrap it locally for marshalling; the
// nested origin/size flattens to the JS `{x, y, width, height}` shape here.
struct JsBoundingBox(Rect);

impl<'js> IntoJs<'js> for JsBoundingBox {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let obj = Object::new(ctx.clone())?;
    define_field(&obj, "x", self.0.origin.x)?;
    define_field(&obj, "y", self.0.origin.y)?;
    define_field(&obj, "width", self.0.size.width)?;
    define_field(&obj, "height", self.0.size.height)?;
    Ok(obj.into_value())
  }
}

/// A view's scroll offset as the plain `{ x, y }` object JS reads.
struct JsScrollOffset(Vector);

impl<'js> IntoJs<'js> for JsScrollOffset {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let obj = Object::new(ctx.clone())?;
    define_field(&obj, "x", self.0.x)?;
    define_field(&obj, "y", self.0.y)?;
    Ok(obj.into_value())
  }
}

// The packed 0xRRGGBBAA form parseColor hands back to JS (the inverse of
// properties::packed_to_color).
fn color_to_packed(c: alloy::renderer::Color) -> u32 {
  let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
  (b(c.red) << 24) | (b(c.green) << 16) | (b(c.blue) << 8) | b(c.alpha)
}

/// Emit the engine event of one observation: "nodeScroll" with
/// `{ target, x, y }`, "nodeResize" with `{ target, width, height }`. The JS
/// side routes it to the node's onScroll or onResize handler.
pub(crate) fn emit_observation(ctx: &Ctx<'_>, observation: &Observation) {
  let (event, target, [(a, va), (b, vb)]) = match *observation {
    Observation::Scroll { node, offset } => ("nodeScroll", node, [("x", offset.x), ("y", offset.y)]),
    Observation::Resize { node, size } => ("nodeResize", node, [("width", size.width), ("height", size.height)]),
  };
  let obj = Object::new(ctx.clone()).expect("create observation object");
  define_field(&obj, "target", target).expect("set target");
  define_field(&obj, a, va).expect("set the first extent");
  define_field(&obj, b, vb).expect("set the second extent");
  crate::emit_event(ctx, event, obj);
}

/// Emit one "transitionEnd" engine event per settled track, payload
/// `{ target, property }` (JSX property name). `tick` calls this right after
/// the frame's transition advance; the JS side routes each to the node's
/// onTransitionEnd handler.
pub(crate) fn emit_transition_ends(ctx: &Ctx<'_>, settled: &[(u64, alloy::rendertree::AnimProp)]) {
  for &(node, prop) in settled {
    let obj = Object::new(ctx.clone()).expect("create transitionEnd object");
    define_field(&obj, "target", node).expect("set target");
    define_field(&obj, "property", super::properties::transition::anim_prop_name(prop)).expect("set property");
    crate::emit_event(ctx, "transitionEnd", obj);
  }
}

/// The render tree handle the input plugin hit-tests against; every reader
/// outside the crate goes through the functions below and `frame::draw`.
#[derive(Clone, JsLifetime)]
pub(crate) struct SharedRenderTree(#[qjs(skip_trace)] pub Rc<RefCell<RenderTree>>);

/// Stamp the transition animation clock with this frame's app time (the
/// frame module, once per frame before the frame's JS runs, beside the
/// spatial arena's stamp): property writes during the flush start their
/// tracks at this time and `tick` advances to it. No-op before the GUI is
/// installed.
pub(crate) fn stamp_clock(ctx: &Ctx<'_>, now_ms: f64) {
  if let Some(tree) = ctx.userdata::<SharedRenderTree>() {
    tree.0.borrow_mut().set_transition_now(now_ms);
  }
}

/// Advance every running transition track to the stamped clock and report
/// the settled ones to JS as "transitionEnd" events (`frame::draw`, before
/// the demand gate). Returns whether a track is still running (frame
/// demand). The tree borrow is released before the handlers run: they call
/// back in.
pub(crate) fn tick(ctx: &Ctx<'_>) -> bool {
  let Some(tree) = ctx.userdata::<SharedRenderTree>() else {
    return false;
  };
  let active = tree.0.borrow_mut().advance_transitions();
  let settled = tree.0.borrow_mut().take_settled_transitions();
  if !settled.is_empty() {
    emit_transition_ends(ctx, &settled);
  }
  active
}

/// Mounted and total node counts (the runner's stats query). The mounted
/// count walks the tree, so a per-frame reader takes `node_total`. None
/// before the GUI is installed.
pub fn node_counts(ctx: &Ctx<'_>) -> Option<(usize, usize)> {
  let tree = ctx.userdata::<SharedRenderTree>()?;
  let tree = tree.0.borrow();
  Some((tree.mounted_count(), tree.node_count()))
}

/// Total node count alone, the map's length with no walk (the per-frame
/// stats record). None before the GUI is installed.
pub fn node_total(ctx: &Ctx<'_>) -> Option<usize> {
  let tree = ctx.userdata::<SharedRenderTree>()?;
  let total = tree.0.borrow().node_count();
  Some(total)
}

/// The textures the snapshot boundaries hold (`RenderTree::snapshot_textures`),
/// for the GPU inventory and the stats query's texture count; a walk of every
/// node, on demand only. None before the GUI is installed.
pub fn snapshot_textures(ctx: &Ctx<'_>) -> Option<Vec<alloy::SnapshotTextureInfo>> {
  let atx = super::alloy_context(ctx)?;
  with_tree(ctx, |tree| tree.snapshot_textures(&atx))
}

/// Run `f` over the render tree (the runner's tree query). None before the
/// GUI is installed.
pub fn with_tree<R>(ctx: &Ctx<'_>, f: impl FnOnce(&RenderTree) -> R) -> Option<R> {
  let tree = ctx.userdata::<SharedRenderTree>()?;
  let result = f(&tree.0.borrow());
  Some(result)
}

// State the `flux:rendertree` module binds, stashed in userdata by `store_state`
// before any import so the module's `evaluate` can build its exports. The
// frame module draws from it too (`frame::draw`).
#[derive(Clone, JsLifetime)]
struct RenderTreeState(#[qjs(skip_trace)] Rc<RenderTreeInner>);

pub(crate) struct RenderTreeInner {
  pub(crate) tree: Rc<RefCell<RenderTree>>,
  pub(crate) gui: Rc<super::Gui>,
  pub(crate) alloy_cmd_tx: Sender<alloy::AlloyCommand>,
  // The one frame driver over this tree (`frame::draw`): every draw path
  // shares its retained display list.
  pub(crate) render_driver: RefCell<FrameDriver>,
  // Why the last frame asked for the next one (`frame::demand`): written by
  // the frame protocol, read by whoever waits for the app to come to rest.
  pub(crate) demand: RefCell<Vec<String>>,
  // Image cursors this engine registered (createCursor): the next handle
  // and the live ones, dropped with the engine so a reload leaves nothing
  // behind in the loop's cursor cache.
  next_cursor_id: Cell<u64>,
  live_cursors: RefCell<Vec<u64>>,
}

impl Drop for RenderTreeInner {
  // Engine teardown: the tree goes whole, destroying no node, so what a
  // node destroy would have queued is released here: the snapshot textures
  // its boundaries vended (okf/done/snapshot-texture-leak-reload.md), and
  // the cursors.
  fn drop(&mut self) {
    for id in self.tree.borrow_mut().drain_snapshot_textures() {
      self.gui.alloy.release_borrowed(id);
    }
    for id in self.live_cursors.get_mut().drain(..) {
      self.alloy_cmd_tx.send(AlloyCommand::DropCursor(id)).ok();
    }
  }
}

/// Create the shared render tree and stash the state the `flux:rendertree`
/// module binds, before any import.
pub(crate) fn store_state(ctx: &Ctx<'_>, tree: RenderTree, alloy_cmd_tx: Sender<alloy::AlloyCommand>) {
  let shared = SharedRenderTree(Rc::new(RefCell::new(tree)));
  ctx.store_userdata(shared.clone()).expect("store render tree");
  let inner = RenderTreeInner {
    tree: shared.0,
    gui: super::gui(ctx),
    alloy_cmd_tx,
    render_driver: RefCell::new(FrameDriver::new()),
    demand: RefCell::new(Vec::new()),
    next_cursor_id: Cell::new(1),
    live_cursors: RefCell::new(Vec::new()),
  };
  ctx.store_userdata(RenderTreeState(Rc::new(inner))).expect("store rendertree state");
}

fn state(ctx: &Ctx<'_>) -> Rc<RenderTreeInner> {
  ctx.userdata::<RenderTreeState>().expect("rendertree state userdata").0.clone()
}

/// The tree state for the frame module; None before the GUI is installed.
pub(crate) fn try_state(ctx: &Ctx<'_>) -> Option<Rc<RenderTreeInner>> {
  ctx.userdata::<RenderTreeState>().map(|s| s.0.clone())
}

/// The `flux:rendertree` module: the render-tree bridge the renderer drives to
/// build and mutate the native tree (create/insert/delete nodes, write
/// properties, query layout, measure text). Marshalling only - all domain logic
/// lives in alloy's rendertree. Displaying the built tree is the runner's
/// concern (`sol:render`), not part of this module.
pub struct RenderTreeModule;

impl ModuleDef for RenderTreeModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare("createRoot")?;
    decl.declare("setRoot")?;
    decl.declare("createNode")?;
    decl.declare("detachNode")?;
    decl.declare("destroyNode")?;
    decl.declare("insertNode")?;
    decl.declare("setProperty")?;
    decl.declare("setEventInterest")?;
    decl.declare("requestFrame")?;
    decl.declare("render")?;
    decl.declare("setTextInputActive")?;
    decl.declare("setPointerLock")?;
    decl.declare("createCursor")?;
    decl.declare("dropCursor")?;
    decl.declare("measureText")?;
    decl.declare("prepareText")?;
    decl.declare("breakLines")?;
    decl.declare("warmText")?;
    decl.declare("setTextRendering")?;
    decl.declare("textRendering")?;
    decl.declare("getBoundingBox")?;
    decl.declare("getBoundingBoxViewport")?;
    decl.declare("getLayoutBox")?;
    decl.declare("getScrollOffset")?;
    decl.declare("shiftScroll")?;
    decl.declare("requestLayout")?;
    decl.declare("timeRate")?;
    decl.declare("snapshotTexture")?;
    decl.declare("parseColor")?;
    decl.declare("mixColors")?;
    decl.declare("brightness")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    exports.export("createRoot", Function::new(ctx.clone(), create_root)?)?;
    exports.export("setRoot", Function::new(ctx.clone(), set_root)?)?;
    exports.export("createNode", Function::new(ctx.clone(), create_node)?)?;
    exports.export("detachNode", Function::new(ctx.clone(), detach_node)?)?;
    exports.export("destroyNode", Function::new(ctx.clone(), destroy_node)?)?;
    exports.export("insertNode", Function::new(ctx.clone(), insert_node)?)?;
    exports.export("setProperty", Function::new(ctx.clone(), set_property)?)?;
    exports.export("setEventInterest", Function::new(ctx.clone(), set_event_interest)?)?;
    exports.export("requestFrame", Function::new(ctx.clone(), request_frame)?)?;
    exports.export("render", Function::new(ctx.clone(), render)?)?;
    exports.export("setTextInputActive", Function::new(ctx.clone(), set_text_input_active)?)?;
    exports.export("setPointerLock", Function::new(ctx.clone(), set_pointer_lock)?)?;
    exports.export("createCursor", Function::new(ctx.clone(), create_cursor)?)?;
    exports.export("dropCursor", Function::new(ctx.clone(), drop_cursor)?)?;
    exports.export("measureText", Function::new(ctx.clone(), measure_text)?)?;
    exports.export("prepareText", Function::new(ctx.clone(), prepare_text)?)?;
    exports.export("breakLines", Function::new(ctx.clone(), break_lines)?)?;
    exports.export("warmText", Function::new(ctx.clone(), warm_text)?)?;
    exports.export("setTextRendering", Function::new(ctx.clone(), set_text_rendering)?)?;
    exports.export("textRendering", Function::new(ctx.clone(), text_rendering)?)?;
    exports.export("getBoundingBox", Function::new(ctx.clone(), get_bounding_box)?)?;
    exports.export("getBoundingBoxViewport", Function::new(ctx.clone(), get_bounding_box_viewport)?)?;
    exports.export("getLayoutBox", Function::new(ctx.clone(), get_layout_box)?)?;
    exports.export("getScrollOffset", Function::new(ctx.clone(), get_scroll_offset)?)?;
    exports.export("shiftScroll", Function::new(ctx.clone(), shift_scroll)?)?;
    exports.export("requestLayout", Function::new(ctx.clone(), request_layout)?)?;
    exports.export("timeRate", Function::new(ctx.clone(), time_rate)?)?;
    exports.export("snapshotTexture", Function::new(ctx.clone(), snapshot_texture)?)?;
    exports.export("parseColor", Function::new(ctx.clone(), parse_color)?)?;
    exports.export("mixColors", Function::new(ctx.clone(), mix_colors)?)?;
    exports.export("brightness", Function::new(ctx.clone(), brightness)?)?;
    Ok(())
  }
}

fn create_root(ctx: Ctx<'_>, id: u64) -> rquickjs::Result<()> {
  let s = state(&ctx);
  s.tree.borrow_mut().create_root(id).map_err(|msg| rquickjs::Exception::throw_message(&ctx, &msg))?;
  s.gui.platform.request_frame();
  Ok(())
}

fn set_root(ctx: Ctx<'_>, id: u64) -> rquickjs::Result<()> {
  let s = state(&ctx);
  s.tree.borrow_mut().set_root(id).map_err(|msg| rquickjs::Exception::throw_message(&ctx, &msg))?;
  s.gui.platform.request_frame();
  Ok(())
}

fn create_node(ctx: Ctx<'_>, id: u64, kind: String) -> rquickjs::Result<()> {
  let Some(element) = Element::from_kind(&kind) else {
    return Err(rquickjs::Exception::throw_message(&ctx, &format!("Unknown node kind: <{kind}>")));
  };
  let s = state(&ctx);
  s.tree.borrow_mut().try_create_node(id, element).map_err(|msg| rquickjs::Exception::throw_message(&ctx, &msg))?;
  s.gui.platform.request_frame();
  Ok(())
}

fn detach_node(ctx: Ctx<'_>, parent_id: u64, node_id: u64) -> rquickjs::Result<()> {
  let s = state(&ctx);
  s.tree.borrow_mut().detach_node(parent_id, node_id).map_err(|msg| rquickjs::Exception::throw_message(&ctx, &msg))?;
  s.gui.platform.request_frame();
  Ok(())
}

fn destroy_node(ctx: Ctx<'_>, node_id: u64) -> rquickjs::Result<()> {
  let s = state(&ctx);
  s.tree.borrow_mut().destroy_node(node_id).map_err(|msg| rquickjs::Exception::throw_message(&ctx, &msg))?;
  s.gui.platform.request_frame();
  Ok(())
}

fn insert_node(ctx: Ctx<'_>, parent_id: u64, node_id: u64, anchor_id: OptArg<u64>) -> rquickjs::Result<()> {
  let s = state(&ctx);
  s.tree
    .borrow_mut()
    .insert_node(parent_id, node_id, anchor_id.0)
    .map_err(|msg| rquickjs::Exception::throw_message(&ctx, &msg))?;
  s.gui.platform.request_frame();
  Ok(())
}

fn set_property(ctx: Ctx<'_>, node_id: u64, property: String, value: Value<'_>) -> rquickjs::Result<()> {
  SETPROP_COUNT.with(|c| c.set(c.get() + 1));
  let s = state(&ctx);
  if property == "timeScale" {
    return set_time_scale(&ctx, node_id, &value);
  }
  // On a text, a refused line limit is a TypeError naming the accepted
  // values; the write itself goes the property path (properties/text.rs),
  // which is also what any other kind meets, as with every text-only prop.
  if property == "balanceMaxLines" {
    let site = match s.tree.borrow().try_node(node_id).map(|el| (&el.kind, el.has_layout())) {
      Some((alloy::rendertree::ElementKind::Text(_), true)) => Some("<text>"),
      Some((alloy::rendertree::ElementKind::Text(_), false)) => Some("<d-text>"),
      _ => None,
    };
    if let Some(site) = site {
      balance_max_lines_arg(&ctx, &value, site)?;
    }
  }
  // Native transitions: a numeric write to an animatable property on
  // an element declaring a transition for it becomes a track target
  // (Rust interpolates from the next frame on) instead of a snap. A
  // false consumes nothing and has cancelled any running track for
  // the pair, so the normal write below is authoritative.
  if let Some(prop) = super::properties::transition::anim_prop(&property) {
    // Colors arrive as raw CSS strings (or packed 0xRRGGBBAA numbers
    // for compatibility); the scalar properties as plain numbers; a shadow
    // as the property's object, or null for none. Anything else (a null
    // scalar, a gradient object, an unparsable string, a bad shadow object)
    // never animates - the normal write path raises the proper error.
    // A box is the layout slide's, which anim_prop never maps a name to:
    // no JS write reaches that arm.
    let target = match prop.kind() {
      alloy::rendertree::AnimKind::Color => {
        let packed = value.as_number().map(|n| super::properties::packed_to_color(n as u32));
        let parsed = || {
          let css = value.as_string()?.to_string().ok()?;
          alloy::color::parse_css(&css).ok()
        };
        packed.or_else(parsed).map(AnimValue::Color)
      }
      // Only a number with a place to move to animates: a motion to NaN
      // never arrives. The others go the normal way, which refuses them or
      // sets them.
      alloy::rendertree::AnimKind::Scalar => {
        value.as_number().map(|n| n as f32).filter(|n| n.is_finite()).map(AnimValue::Scalar)
      }
      alloy::rendertree::AnimKind::Shadow => {
        // Decoded as the property path decodes it, including the path
        // rule (no spread), so a refused object goes the normal way and
        // fails with that path's error.
        let on_path = s
          .tree
          .borrow()
          .try_node(node_id)
          .is_some_and(|el| matches!(el.kind, alloy::rendertree::ElementKind::Path(_)));
        super::properties::decode_shadow(&to_prop_value(&value)?, !on_path)
          .ok()
          .map(|shadow| AnimValue::Shadow(shadow.unwrap_or(alloy::rendertree::ShadowState::NONE)))
      }
      alloy::rendertree::AnimKind::Box => None,
    };
    if s.tree.borrow_mut().transition_write(node_id, prop, target) {
      s.gui.platform.request_frame();
      return Ok(());
    }
  }
  let value = to_prop_value(&value)?;
  s.tree
    .borrow_mut()
    .try_edit(node_id, |el| {
      super::properties::apply_jsx(
        el,
        &property,
        &value,
        &s.alloy_cmd_tx,
        &|id, params| match params {
          alloy::rendertree::TargetParams::Write(params) => s.gui.alloy.set_target_params(id, params),
          alloy::rendertree::TargetParams::Carry(params) => {
            s.gui.alloy.carry_target_params(id, params);
            Ok(())
          }
        },
        &|id, check| match check {
          super::properties::PaintCheck::Params(params) => s.gui.alloy.validate_paint_params(id, params),
          super::properties::PaintCheck::Inputs(textures) => s.gui.alloy.validate_paint_inputs(id, textures),
        },
      )
    })
    .map_err(|msg| rquickjs::Exception::throw_message(&ctx, &msg))?;
  s.gui.platform.request_frame();
  Ok(())
}

// A balance line limit as alloy's rule reads it (layout::balance_max_lines_of):
// a number or null/undefined, the limit back; a refusal is a TypeError named
// for `site`.
fn balance_max_lines_arg(ctx: &Ctx<'_>, value: &Value<'_>, site: &str) -> rquickjs::Result<Option<u32>> {
  use alloy::rendertree::text::layout::{balance_max_lines_of, BALANCE_MAX_LINES_RULE};
  let number = if value.is_null() || value.is_undefined() {
    None
  } else {
    match value.as_number() {
      Some(n) => Some(n),
      None => {
        let shown = value.type_name();
        return Err(rquickjs::Exception::throw_type(ctx, &format!("{site}: {BALANCE_MAX_LINES_RULE}; got {shown}")));
      }
    }
  };
  balance_max_lines_of(number).map_err(|msg| rquickjs::Exception::throw_type(ctx, &format!("{site}: {msg}")))
}

// `timeScale`: the rate of the native motion in the element's subtree
// (RenderTree::set_time_scale). A value that is no rate throws a TypeError
// named for the element; an unknown node stays a plain Error. A changed rate
// requests the frame that resumes (or freezes) the subtree's motion.
fn set_time_scale(ctx: &Ctx<'_>, node_id: u64, value: &Value<'_>) -> rquickjs::Result<()> {
  let s = state(ctx);
  let site = match s.tree.borrow().try_node(node_id) {
    Some(el) if el.has_layout() || matches!(el.kind, alloy::rendertree::ElementKind::Span(_)) => {
      format!("<{}>", el.kind.name())
    }
    Some(el) => format!("<d-{}>", el.kind.name()),
    None => return Err(rquickjs::Exception::throw_message(ctx, &format!("Node {node_id} not found"))),
  };
  let scale = super::time_scale_arg(ctx, value, &site)?;
  let changed =
    s.tree.borrow_mut().set_time_scale(node_id, scale).map_err(|msg| rquickjs::Exception::throw_message(ctx, &msg))?;
  if changed {
    s.gui.platform.request_frame();
  }
  Ok(())
}

/// The rate the element's native motion runs at (`timeScale`, inherited),
/// null (not undefined, which an Option would give) for a node the tree
/// does not hold.
fn time_rate(ctx: Ctx<'_>, id: u64) -> Value<'_> {
  match state(&ctx).tree.borrow().time_rate(id) {
    Some(rate) => Value::new_number(ctx.clone(), rate),
    None => Value::new_null(ctx.clone()),
  }
}

// Pure dispatch metadata (which deliveries the node's handlers want; see
// alloy's EventInterest): no visual change, so no frame request.
fn set_event_interest(ctx: Ctx<'_>, node_id: u64, bits: u32) -> rquickjs::Result<()> {
  if bits & !EventInterest::KNOWN != 0 {
    return Err(rquickjs::Exception::throw_message(
      &ctx,
      &format!("setEventInterest: unknown bits 0x{:x}", bits & !EventInterest::KNOWN),
    ));
  }
  state(&ctx)
    .tree
    .borrow_mut()
    .set_event_interest(node_id, EventInterest(bits))
    .map_err(|msg| rquickjs::Exception::throw_message(&ctx, &msg))?;
  Ok(())
}

// The JS-facing frame request (core's `onFrame` registration): a pending
// frame callback is a standing request for the next frame, so it declares
// standing demand as well as latching the request (see
// PlatformContext::declare_standing_demand). One-shot demand never comes
// through here; property writes latch on the tree edit path.
fn request_frame(ctx: Ctx<'_>) {
  let platform = &state(&ctx).gui.platform;
  platform.request_frame();
  platform.declare_standing_demand();
}

// The direct draw path: put the current tree on screen now. Lets a
// flux + alloy app render without the runner's frame loop. Runs the frame
// protocol (`frame::draw`), so when nothing changed since the last call the
// retained display list is re-presented instead of rebuilt (fresh texture
// contents are still sampled at the raster flush); the call itself is the
// demand, so the gate never skips it.
fn render(ctx: Ctx<'_>) {
  // No frame signal behind this path: the frame presents as soon as it can,
  // under the number of the frame whose state it repaints.
  super::frame::draw(&ctx, true, alloy::clock::now(), super::frame::current_frame(&ctx), |frame| {
    let Some(frame) = frame else { return };
    match frame.commit() {
      Err(()) => log::warn!("render: render thread unavailable, dropping frame"),
      Ok(super::frame::Commit::Reused { .. }) => {}
      Ok(super::frame::Commit::Build(mut b)) => {
        // The paint phase runs layout itself; the direct path has no
        // between-phase hooks to sequence. What an observed node has to
        // hear of it waits for the runner's next frame.
        b.paint();
        if b.has_observations() {
          b.carry_over("a size or scroll offset to report");
        }
        if b.finish().is_err() {
          log::warn!("render: render thread unavailable, dropping frame");
        }
      }
    }
  });
}

// A hint of the wrong type is ignored; a getter that throws throws out of
// the call.
fn set_text_input_active<'js>(ctx: Ctx<'js>, active: bool, hints: OptArg<Object<'js>>) -> rquickjs::Result<()> {
  let text = |h: &Object<'js>, key: &str| -> rquickjs::Result<Option<String>> {
    h.get::<_, Value<'js>>(key)?.as_string().map(|s| s.to_string()).transpose()
  };
  let flag =
    |h: &Object<'js>, key: &str| -> rquickjs::Result<Option<bool>> { Ok(h.get::<_, Value<'js>>(key)?.as_bool()) };
  let mut options = ore::text_input::TextInputOptions::default();
  if let Some(h) = hints.0 {
    if let Some(v) = text(&h, "type")? {
      options.input_type = match v.as_str() {
        "text" => Some(ore::text_input::TextInputType::Text),
        "name" => Some(ore::text_input::TextInputType::Name),
        "email" => Some(ore::text_input::TextInputType::Email),
        "username" => Some(ore::text_input::TextInputType::Username),
        "password" => Some(ore::text_input::TextInputType::PasswordHidden),
        "number" => Some(ore::text_input::TextInputType::Number),
        "pin" => Some(ore::text_input::TextInputType::NumberPasswordHidden),
        _ => None,
      };
    }
    if let Some(v) = text(&h, "capitalize")? {
      options.capitalize = match v.as_str() {
        "none" => Some(ore::text_input::TextCapitalization::None),
        "sentences" => Some(ore::text_input::TextCapitalization::Sentences),
        "words" => Some(ore::text_input::TextCapitalization::Words),
        "letters" => Some(ore::text_input::TextCapitalization::Letters),
        _ => None,
      };
    }
    if let Some(v) = flag(&h, "autocorrect")? {
      options.autocorrect = Some(v);
    }
    if let Some(v) = flag(&h, "multiline")? {
      options.multiline = Some(v);
    }
  }
  state(&ctx).alloy_cmd_tx.send(alloy::AlloyCommand::SetTextInputActive(active, options)).ok();
  Ok(())
}

fn set_pointer_lock(ctx: Ctx<'_>, locked: bool) {
  state(&ctx).alloy_cmd_tx.send(alloy::AlloyCommand::SetPointerLock(locked)).ok();
}

// createCursor(frames, hotX, hotY) -> handle. `frames` is
// [{ images: [{ data, width, height }], duration }] with straight-alpha
// RGBA8 data (see flux-types). The payload is checked here, per the
// throw-in-dev policy; registration is a loop command, and a platform that
// cannot build the cursor logs and shows the default shape for the handle.
fn create_cursor<'js>(ctx: Ctx<'js>, frames: Array<'js>, hot_x: u32, hot_y: u32) -> rquickjs::Result<u64> {
  let throw = |msg: String| rquickjs::Exception::throw_message(&ctx, &msg);
  let mut decoded: Vec<CursorFrame> = Vec::with_capacity(frames.len());
  for frame in frames.iter::<Object>() {
    let frame = frame?;
    let images: Array = frame.get("images")?;
    let duration_ms: u32 = frame.get("duration")?;
    let mut frame_images = Vec::with_capacity(images.len());
    for image in images.iter::<Object>() {
      let image = image?;
      let width: u32 = image.get("width")?;
      let height: u32 = image.get("height")?;
      let data: TypedArray<u8> = image.get("data")?;
      let rgba = bytes_of(&ctx, &data, "createCursor")?.to_vec();
      if rgba.len() != (width as usize) * (height as usize) * 4 {
        return Err(throw(format!("createCursor: image data is {} bytes, expected {width}x{height}x4", rgba.len())));
      }
      frame_images.push(CursorImage { width, height, rgba });
    }
    if frame_images.is_empty() {
      return Err(throw("createCursor: a frame needs at least one image".to_string()));
    }
    decoded.push(CursorFrame { images: frame_images, duration_ms });
  }
  let Some(base) = decoded.first().map(|f| &f.images[0]) else {
    return Err(throw("createCursor: at least one frame is required".to_string()));
  };
  if let Some(other) = decoded.iter().map(|f| &f.images[0]).find(|i| (i.width, i.height) != (base.width, base.height)) {
    return Err(throw(format!(
      "createCursor: every frame must have the first frame's size {}x{}, got {}x{}",
      base.width, base.height, other.width, other.height
    )));
  }
  if hot_x >= base.width || hot_y >= base.height {
    return Err(throw(format!(
      "createCursor: hotspot ({hot_x}, {hot_y}) lies outside the {}x{} image",
      base.width, base.height
    )));
  }
  let s = state(&ctx);
  let id = s.next_cursor_id.get();
  s.next_cursor_id.set(id + 1);
  s.live_cursors.borrow_mut().push(id);
  s.alloy_cmd_tx.send(AlloyCommand::CreateCursor { id, frames: decoded, hot_x, hot_y }).ok();
  Ok(id)
}

fn drop_cursor(ctx: Ctx<'_>, id: u64) {
  let s = state(&ctx);
  s.live_cursors.borrow_mut().retain(|&live| live != id);
  s.alloy_cmd_tx.send(AlloyCommand::DropCursor(id)).ok();
}

fn measure_text<'js>(ctx: Ctx<'js>, text: String, options: OptArg<Object<'js>>) -> rquickjs::Result<TextSize> {
  let mut node = Text::default();
  node.set_plain_text(text);
  if let Some(opts) = options.0 {
    apply_font_options(&ctx, &mut node, &opts)?;
  }
  let s = state(&ctx);
  let size = node.measure(&MeasureContext {
    platform: &s.gui.platform,
    alloy: &*s.gui.alloy,
    known: Size { width: None, height: None },
    available: Size { width: AvailableSpace::MaxContent, height: AvailableSpace::MaxContent },
  });
  Ok(TextSize { width: size.width, height: size.height })
}

// Warm the text atlas for a list of font styles (see TextAtlas): each
// entry's font options through the JSX decoders onto a Text, its run style
// resolved to a face and queued at the next frame, when the display scale
// is known, with the entry's `text` if it names one.
fn warm_text<'js>(ctx: Ctx<'js>, styles: rquickjs::Array<'js>) -> rquickjs::Result<()> {
  let s = state(&ctx);
  let platform = &s.gui.platform;
  let fonts = platform.glyphs();
  let mut atlas = platform.text_atlas();
  for item in styles.iter::<Object<'js>>() {
    let opts = item?;
    let mut node = Text::default();
    apply_font_options(&ctx, &mut node, &opts)?;
    let style = node.run_style();
    let Some(face) = fonts.resolve(&style.font_family, &alloy::rendertree::text::glyphs::FaceQuery::of(&style)) else {
      continue;
    };
    let text: Option<String> = opts.get("text")?;
    atlas.request_warm(alloy::rendertree::text::glyphs::WarmRequest {
      face,
      size: style.font_size,
      weight: alloy::rendertree::text::glyphs::weight_value(style.font_weight),
      stretch: style.font_stretch,
      italic: style.font_style == alloy::rendertree::FontStyle::Italic,
      text,
    });
  }
  Ok(())
}

/// The coverage modes by their JS names, both ways (`setTextRendering`
/// reads a name, `textRendering` writes one).
const COVERAGE_MODES: [(&str, alloy::CoverageMode); 5] = [
  ("naive", alloy::CoverageMode::Naive),
  ("linearLight", alloy::CoverageMode::LinearLight),
  ("polarityRemap", alloy::CoverageMode::PolarityRemap),
  ("polarityLinear", alloy::CoverageMode::PolarityLinear),
  ("directWrite", alloy::CoverageMode::DirectWrite),
];

// Change how every text is rendered (see TextRendering): each option given
// replaces its part of the current policy, the rest stays. `darken: null`
// and `hint: null` restore the display-scale defaults. Invalid values throw
// a TypeError naming the accepted values.
fn set_text_rendering<'js>(ctx: Ctx<'js>, options: Object<'js>) -> rquickjs::Result<()> {
  let throw = |msg: String| rquickjs::Exception::throw_type(&ctx, &msg);
  let s = state(&ctx);
  let platform = &s.gui.platform;
  let mut rendering = platform.text_rendering();
  let coverage: Value<'js> = options.get("coverage")?;
  if let Some(mode) = coverage.as_string().map(|mode| mode.to_string()).transpose()? {
    rendering.coverage.mode = match COVERAGE_MODES.iter().find(|(name, _)| *name == mode) {
      Some((_, mode)) => *mode,
      None => return Err(throw(format!("setTextRendering: unknown coverage mode '{mode}'"))),
    };
  }
  let positive = |name: &str| -> rquickjs::Result<Option<f32>> {
    let value: Value<'js> = options.get(name)?;
    if value.is_undefined() {
      return Ok(None);
    }
    match value.as_number() {
      Some(n) if n.is_finite() && n > 0.0 => Ok(Some(n as f32)),
      _ => Err(throw(format!("setTextRendering: {name} must be a positive number"))),
    }
  };
  if let Some(gamma) = positive("gamma")? {
    rendering.coverage.gamma = gamma;
  }
  if let Some(contrast) = positive("contrast")? {
    rendering.coverage.contrast = contrast;
  }
  let darken: Value<'js> = options.get("darken")?;
  if darken.is_null() {
    rendering.darken = None;
  } else if !darken.is_undefined() {
    match darken.as_number() {
      Some(n) if n.is_finite() && n >= 0.0 => rendering.darken = Some(n as f32),
      _ => return Err(throw("setTextRendering: darken must be a non-negative number or null".to_string())),
    }
  }
  let hint: Value<'js> = options.get("hint")?;
  if hint.is_null() {
    rendering.hint = None;
  } else if !hint.is_undefined() {
    match hint_mode(&hint) {
      Some(mode) => rendering.hint = Some(mode),
      None => return Err(throw(format!("setTextRendering: hint {HINT_VALUES}, or null"))),
    }
  }
  platform.set_text_rendering(rendering);
  Ok(())
}

// The policy as it stands, resolved for this display: the shape
// `setTextRendering` takes, with `darken` and `hint` as the display scale
// resolves them when they are unset, so a settings screen shows what is in
// effect and setting the result back changes nothing on this display.
fn text_rendering(ctx: Ctx<'_>) -> rquickjs::Result<Object<'_>> {
  let s = state(&ctx);
  let platform = &s.gui.platform;
  let rendering = platform.text_rendering();
  let coverage = COVERAGE_MODES
    .iter()
    .find(|(_, mode)| *mode == rendering.coverage.mode)
    .map(|(name, _)| *name)
    .expect("every coverage mode has a name");
  let obj = Object::new(ctx.clone())?;
  define_field(&obj, "coverage", coverage)?;
  define_field(&obj, "gamma", rendering.coverage.gamma)?;
  define_field(&obj, "contrast", rendering.coverage.contrast)?;
  define_field(&obj, "darken", platform.text_darken_em())?;
  match platform.text_hint() {
    Hint::Off => define_field(&obj, "hint", false)?,
    Hint::Light => define_field(&obj, "hint", "light")?,
    Hint::Full => define_field(&obj, "hint", "full")?,
  }
  Ok(obj)
}

/// What a `hint` option accepts, for the errors that name it.
pub(super) const HINT_VALUES: &str = "must be false, true (light), \"light\" or \"full\"";

/// A `hint` option's value as a mode: `false` off, `true` light, or the
/// mode by name. None for anything else.
pub(super) fn hint_mode(value: &Value<'_>) -> Option<Hint> {
  if let Some(on) = value.as_bool() {
    return Some(if on { Hint::Light } else { Hint::Off });
  }
  match value.as_string().and_then(|s| s.to_string().ok())?.as_str() {
    "light" => Some(Hint::Light),
    "full" => Some(Hint::Full),
    _ => None,
  }
}

// What prepareText reads from its options: the base style, the styled runs
// (byte offsets), whether the runs column was asked for (a `runs` array was
// given) and whether carets were.
struct PrepareInput {
  style: RunStyle,
  runs: Vec<PreparedRun>,
  with_runs: bool,
  carets: bool,
}

fn prepare_input<'js>(ctx: &Ctx<'js>, text: &str, options: OptArg<Object<'js>>) -> rquickjs::Result<PrepareInput> {
  let mut node = Text::default();
  let mut carets = false;
  let mut runs = Vec::new();
  let mut with_runs = false;
  if let Some(opts) = options.0 {
    apply_font_options(ctx, &mut node, &opts)?;
    carets = opts.get::<_, Value<'js>>("carets")?.as_bool().unwrap_or(false);
    if let Some(list) = opts.get::<_, Value<'js>>("runs")?.into_array() {
      runs = prepared_runs(ctx, text, &node, list)?;
      with_runs = true;
    }
  }
  Ok(PrepareInput { style: node.run_style(), runs, with_runs, carets })
}

fn prepare_text<'js>(ctx: Ctx<'js>, text: String, options: OptArg<Object<'js>>) -> rquickjs::Result<Object<'js>> {
  let input = prepare_input(&ctx, &text, options)?;
  let s = state(&ctx);
  let units = prepare_units(&s.gui.platform, &text, &input.style, &input.runs, input.carets, Fallback::Registered);
  let columns = PreparedColumns::from_units(&text, &units, input.with_runs, input.carets, false);
  prepared_to_js(&ctx, text, columns)
}

/// A prepared text as its JS shape (`PreparedText`): the text, the unit
/// count and one typed array per unit column, the run column and the caret
/// table when asked for, and with glyph columns the glyph table (the font
/// module's prepareText, whose ids name cells of its own atlas, where a
/// `<text>`'s glyphs may come from any registered face).
pub(crate) fn prepared_to_js<'js>(
  ctx: &Ctx<'js>,
  text: String,
  columns: PreparedColumns,
) -> rquickjs::Result<Object<'js>> {
  let prepared = Object::new(ctx.clone())?;
  define_field(&prepared, "text", text)?;
  define_field(&prepared, "length", columns.len() as u32)?;
  define_field(&prepared, "start", TypedArray::<u32>::new(ctx.clone(), columns.start)?)?;
  define_field(&prepared, "end", TypedArray::<u32>::new(ctx.clone(), columns.end)?)?;
  define_field(&prepared, "advance", TypedArray::<f32>::new(ctx.clone(), columns.advance)?)?;
  define_field(&prepared, "width", TypedArray::<f32>::new(ctx.clone(), columns.width)?)?;
  define_field(&prepared, "ascent", TypedArray::<f32>::new(ctx.clone(), columns.ascent)?)?;
  define_field(&prepared, "descent", TypedArray::<f32>::new(ctx.clone(), columns.descent)?)?;
  define_field(&prepared, "hardBreak", TypedArray::<u8>::new(ctx.clone(), columns.hard_break)?)?;
  define_field(&prepared, "glue", TypedArray::<u8>::new(ctx.clone(), columns.glue)?)?;
  if let Some(run) = columns.run {
    define_field(&prepared, "run", TypedArray::<i32>::new(ctx.clone(), run)?)?;
  }
  if let Some(table) = columns.carets {
    let carets = Object::new(ctx.clone())?;
    define_field(&carets, "first", TypedArray::<u32>::new(ctx.clone(), table.first)?)?;
    define_field(&carets, "offset", TypedArray::<u32>::new(ctx.clone(), table.offset)?)?;
    define_field(&carets, "x", TypedArray::<f32>::new(ctx.clone(), table.x)?)?;
    define_field(&prepared, "carets", carets)?;
  }
  if let Some(table) = columns.glyphs {
    let glyphs = Object::new(ctx.clone())?;
    define_field(&glyphs, "first", TypedArray::<u32>::new(ctx.clone(), table.first)?)?;
    define_field(&glyphs, "id", TypedArray::<u16>::new(ctx.clone(), table.id)?)?;
    define_field(&glyphs, "x", TypedArray::<f32>::new(ctx.clone(), table.x)?)?;
    define_field(&glyphs, "y", TypedArray::<f32>::new(ctx.clone(), table.y)?)?;
    define_field(&glyphs, "advance", TypedArray::<f32>::new(ctx.clone(), table.advance)?)?;
    define_field(&prepared, "glyphs", glyphs)?;
  }
  Ok(prepared)
}

// One column of a prepared text handed back to breakLines: the typed array
// under `key`, of the prepared text's unit count. Throws on a missing or
// mistyped column or a length that disagrees, naming it.
fn prepared_column<'js, T>(
  ctx: &Ctx<'js>,
  prepared: &Object<'js>,
  key: &str,
  kind: &str,
  len: usize,
) -> rquickjs::Result<TypedArray<'js, T>>
where
  TypedArray<'js, T>: rquickjs::FromJs<'js>,
{
  let fail =
    || rquickjs::Exception::throw_message(ctx, &format!("breakLines: prepared.{key} must be a {kind} of {len} units"));
  let column: TypedArray<'js, T> = prepared.get(key).map_err(|_| fail())?;
  if column.len() != len {
    return Err(fail());
  }
  Ok(column)
}

// The lines a prepared text breaks into at one width, on the `<text>`
// breaker (alloy's break_lines): the columns read in place, one run per
// unit handed over, the lines back as columns. Line tops are summed in
// f64 here, so a text of tens of thousands of lines places its last one
// as exactly as its first.
fn break_lines<'js>(
  ctx: Ctx<'js>,
  prepared: Object<'js>,
  width: f64,
  options: OptArg<Object<'js>>,
) -> rquickjs::Result<Object<'js>> {
  if !(width >= 0.0) {
    return Err(rquickjs::Exception::throw_message(
      &ctx,
      &format!("breakLines: width must be a non-negative number or Infinity, got {width}"),
    ));
  }
  let wrap = match options.0.as_ref().map(|o| o.get::<_, Option<String>>("textWrap")).transpose()?.flatten().as_deref()
  {
    None | Some("wrap") => Wrap::Wrap,
    Some("balance") => Wrap::Balance,
    Some("pretty") => Wrap::Pretty,
    Some(v) => {
      return Err(rquickjs::Exception::throw_message(
        &ctx,
        &format!("breakLines: unknown textWrap value \"{v}\"; expected wrap, balance or pretty"),
      ))
    }
  };
  let limit: Value<'js> = match &options.0 {
    Some(o) => o.get("balanceMaxLines")?,
    None => Value::new_undefined(ctx.clone()),
  };
  let balance_max_lines = balance_max_lines_arg(&ctx, &limit, "breakLines")?;
  let len = prepared
    .get::<_, Value<'js>>("length")?
    .as_number()
    .filter(|n| *n >= 0.0 && n.fract() == 0.0)
    .ok_or_else(|| rquickjs::Exception::throw_message(&ctx, "breakLines: prepared.length must be the unit count"))?
    as usize;
  let advance = prepared_column::<f32>(&ctx, &prepared, "advance", "Float32Array", len)?;
  let ink = prepared_column::<f32>(&ctx, &prepared, "width", "Float32Array", len)?;
  let ascent = prepared_column::<f32>(&ctx, &prepared, "ascent", "Float32Array", len)?;
  let descent = prepared_column::<f32>(&ctx, &prepared, "descent", "Float32Array", len)?;
  let hard_break = prepared_column::<u8>(&ctx, &prepared, "hardBreak", "Uint8Array", len)?;
  let glue = prepared_column::<u8>(&ctx, &prepared, "glue", "Uint8Array", len)?;
  let (advance, ink, ascent, descent, hard_break, glue) = (
    elements_of(&ctx, &advance, "breakLines")?,
    elements_of(&ctx, &ink, "breakLines")?,
    elements_of(&ctx, &ascent, "breakLines")?,
    elements_of(&ctx, &descent, "breakLines")?,
    elements_of(&ctx, &hard_break, "breakLines")?,
    elements_of(&ctx, &glue, "breakLines")?,
  );
  let runs: Vec<Run> = (0..len)
    .map(|i| Run {
      metrics: RunMetrics { advance: advance[i], ink_width: ink[i], ascent: ascent[i], descent: descent[i] },
      hard_break: hard_break[i] != 0,
      glue: glue[i] != 0,
      float: None,
      clear: None,
    })
    .collect();
  let lines = alloy::rendertree::text::layout::break_lines(&runs, width as f32, wrap, balance_max_lines);
  let n = lines.len();
  let (mut from, mut to, mut y, mut line_width, mut line_ascent, mut height, mut hard) = (
    Vec::with_capacity(n),
    Vec::with_capacity(n),
    Vec::with_capacity(n),
    Vec::with_capacity(n),
    Vec::with_capacity(n),
    Vec::with_capacity(n),
    Vec::with_capacity(n),
  );
  let mut top = 0.0f64;
  for line in &lines {
    from.push(line.first as u32);
    to.push(line.end as u32);
    y.push(top);
    top += line.height as f64;
    line_width.push(line.width);
    line_ascent.push(line.ascent);
    height.push(line.height);
    hard.push(line.hard_break as u8);
  }
  let out = Object::new(ctx.clone())?;
  define_field(&out, "length", n as u32)?;
  define_field(&out, "from", TypedArray::<u32>::new(ctx.clone(), from)?)?;
  define_field(&out, "to", TypedArray::<u32>::new(ctx.clone(), to)?)?;
  define_field(&out, "y", TypedArray::<f64>::new(ctx.clone(), y)?)?;
  define_field(&out, "width", TypedArray::<f32>::new(ctx.clone(), line_width)?)?;
  define_field(&out, "ascent", TypedArray::<f32>::new(ctx.clone(), line_ascent)?)?;
  define_field(&out, "height", TypedArray::<f32>::new(ctx.clone(), height)?)?;
  define_field(&out, "hardBreak", TypedArray::<u8>::new(ctx.clone(), hard)?)?;
  define_field(&out, "totalHeight", top)?;
  Ok(out)
}

fn get_bounding_box(ctx: Ctx<'_>, id: u64) -> rquickjs::Result<Value<'_>> {
  let found = state(&ctx).tree.borrow().bounding_box(id).map(JsBoundingBox);
  or_null(&ctx, found)
}

fn get_bounding_box_viewport(ctx: Ctx<'_>, id: u64) -> rquickjs::Result<Value<'_>> {
  let found = state(&ctx).tree.borrow().bounding_box_viewport(id).map(JsBoundingBox);
  or_null(&ctx, found)
}

fn get_layout_box(ctx: Ctx<'_>, id: u64) -> rquickjs::Result<Value<'_>> {
  let found = state(&ctx).tree.borrow().layout_box(id).map(JsBoundingBox);
  or_null(&ctx, found)
}

fn get_scroll_offset(ctx: Ctx<'_>, id: u64) -> rquickjs::Result<Value<'_>> {
  let found = state(&ctx).tree.borrow().scroll_offset(id).map(JsScrollOffset);
  or_null(&ctx, found)
}

// Moves a view's scroll offset and its motion (RenderTree::shift_scroll) and
// hands back the new destination.
fn shift_scroll(ctx: Ctx<'_>, id: u64, dx: f64, dy: f64) -> rquickjs::Result<Value<'_>> {
  let delta = Vector::new(dx as f32, dy as f32);
  if !(delta.x.is_finite() && delta.y.is_finite()) {
    let msg = format!("shiftScroll: the delta must be finite numbers, got {dx}, {dy}");
    return Err(rquickjs::Exception::throw_type(&ctx, &msg));
  }
  let s = state(&ctx);
  let destination = s.tree.borrow_mut().shift_scroll(id, delta).map(JsScrollOffset);
  // A shift by nothing asks for the destination, and draws nothing.
  if destination.is_some() && delta != Vector::zero() {
    s.gui.platform.request_frame();
  }
  or_null(&ctx, destination)
}

// Has a node laid out again (RenderTree::request_layout), and the frame that
// does it.
fn request_layout(ctx: Ctx<'_>, id: u64) {
  let s = state(&ctx);
  let known = s.tree.borrow_mut().request_layout(id);
  if known {
    s.gui.platform.request_frame();
  }
}

fn snapshot_texture(ctx: Ctx<'_>, id: u64) -> rquickjs::Result<u64> {
  let s = state(&ctx);
  let result = s.tree.borrow().snapshot_texture(id, &s.gui.alloy);
  result.map_err(|msg| rquickjs::Exception::throw_message(&ctx, &msg))
}

// Color utilities over alloy's color module (one owner for the CSS
// grammar and the perceptual math; okf/backlog/css-colors-in-rust.md).
// parseColor returns the same packed 0xRRGGBBAA number the JS parser
// used to, and throws on an invalid string.
// Returned as f64: a u32 return would marshal through a signed 32-bit
// int, turning any color with red >= 0x80 negative on the JS side.
fn parse_color(ctx: Ctx<'_>, color: String) -> rquickjs::Result<f64> {
  alloy::color::parse_css(&color)
    .map(|c| color_to_packed(c) as f64)
    .map_err(|msg| rquickjs::Exception::throw_message(&ctx, &msg))
}

// Mixes in oklab; `t` is the fraction of `b`. Returns a hex string
// (#rrggbb, with an alpha byte only when the mix is translucent).
fn mix_colors(ctx: Ctx<'_>, a: String, b: String, t: f64) -> rquickjs::Result<String> {
  let err = |msg: String| rquickjs::Exception::throw_message(&ctx, &msg);
  let a = alloy::color::parse_css(&a).map_err(err)?;
  let b = alloy::color::parse_css(&b).map_err(err)?;
  let m = alloy::color::mix(a, b, t as f32);
  let packed = color_to_packed(m);
  let (r, g, bl, al) = (packed >> 24 & 0xFF, packed >> 16 & 0xFF, packed >> 8 & 0xFF, packed & 0xFF);
  Ok(if al == 0xFF { format!("#{r:02x}{g:02x}{bl:02x}") } else { format!("#{r:02x}{g:02x}{bl:02x}{al:02x}") })
}

fn brightness(ctx: Ctx<'_>, color: String) -> rquickjs::Result<f64> {
  alloy::color::parse_css(&color)
    .map(|c| alloy::color::brightness(c) as f64)
    .map_err(|msg| rquickjs::Exception::throw_message(&ctx, &msg))
}

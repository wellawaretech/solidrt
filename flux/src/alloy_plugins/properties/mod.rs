// JSX property adapter.
//
// The binding layer between the JSX/web property protocol and the
// engine-agnostic rendertree. Every frontend convention lives here - camelCase
// names, CSS-style string enums ("row-reverse", "strokeAndFill"), font aliases
// ("mono"/"sans"), packed-u32 colors, the radius-as-array shape - and gets
// decoded into native values that are handed to rendertree setters. rendertree
// knows none of it. One file per element mirrors rendertree's own structure.
//
// apply_jsx returns the Damage the write caused (layout / paint / transform /
// none); that decision is owned by rendertree (each setter reports it) and just
// threaded back out here for RenderTree::try_edit to apply.

mod layout;
mod line;
mod oval;
mod paint;
mod path;
mod read;
mod rectangle;
mod shader;
mod text;
mod texture;
pub mod transition;
mod view;
mod window;

pub use read::{read_jsx, ReadValue};
pub use shader::PaintCheck;

/// Font options as measureText/prepareText take them (fontFamily, fontSize,
/// fontStyle, fontWeight, fontStretch, letterSpacing, lineHeight,
/// maxLines), applied to a Text through the same decoders as the JSX
/// props. Errors are the decoders' messages.
pub fn apply_font_options(node: &mut alloy::rendertree::Text, name: &str, value: &PropValue) -> Result<(), String> {
  match name {
    "fontFamily" | "fontSize" | "fontStyle" | "fontWeight" | "fontStretch" | "letterSpacing" | "lineHeight"
    | "maxLines" => text::apply(node, name, value).map(|_| ()),
    _ => Ok(()),
  }
}

use std::sync::mpsc::Sender;

use alloy::AlloyCommand;
use ore::cursor::{Cursor, CursorShape};
use taffy::style::Position;

use crate::alloy_plugins::value::PropValue;
use alloy::renderer::Color;
use alloy::rendertree::text::layout::{Clear, Side};
use alloy::rendertree::{
  BoundaryMode, Damage, Element, ElementKind, FilterState, PointerEvents, ShadowState, TargetParams, TextOutline,
  TransitionConfig,
};

// Returns Ok(damage) on success; Err(message) for an unknown property or a
// value that does not decode, which the FFI caller surfaces as a throwable JS
// error rather than aborting the process. A single typo'd or unsupported prop
// must not take down the runtime.
//
// The "Unknown property" and "Detached-only" message prefixes are matched by
// core's renderer (setTreeProperty) to warn-and-continue on name-level
// rejections; every other Err - a bad VALUE for a known property - is
// rethrown there, per the throw-in-dev validation policy.
// `gpu_params` routes a texture's params straight to the GPU channel
// (Context::set_target_params / carry_target_params in production; a stub
// in tests), at a `params` write and at a change of `src`: params are
// target state, not element state, so the write produces no tree damage and
// the raster dirty flush paces any number of writes into one render per
// frame. Content damage covers snapshot consumers.
// `paint_shader` checks a `<shader>`'s params and inputs against its paint
// shader's uniforms (Context::validate_paint_params / validate_paint_inputs
// in production; a stub in tests) before the element takes them: the tree
// does not validate, and the uniform table is the context's.
// An enter animation plays once, at the first advance after the node's
// first attach: a `from` that arrives later (a `transition` prop set from
// an effect that runs after the mount frame) never plays, and nothing
// would say so. Warn per property that newly declares one on an entered
// node; a from-to-from swap (a `closing() ? OUT : IN` toggle) is a
// legitimate retarget and stays quiet.
fn warn_late_from(prev: Option<&TransitionConfig>, next: &TransitionConfig) {
  for (prop, entry) in &next.props {
    if entry.from.is_none() {
      continue;
    }
    let had = prev.is_some_and(|p| p.props.iter().any(|(q, e)| q == prop && e.from.is_some()));
    if !had {
      log::warn!(
        "transition.{}: `from` declared after the element entered never plays (an enter animation runs once, at mount); declare it with the mount",
        transition::anim_prop_name(*prop)
      );
    }
  }
}

pub fn apply_jsx(
  el: &mut Element,
  name: &str,
  value: &PropValue,
  cmd_tx: &Sender<AlloyCommand>,
  gpu_params: &dyn Fn(u64, TargetParams<'_>) -> Result<(), String>,
  paint_shader: &dyn Fn(u64, PaintCheck<'_>) -> Result<(), String>,
) -> Result<Damage, String> {
  // Element-level, kind-independent: the native-transition declaration
  // (which properties animate on write, and how; see
  // alloy/src/rendertree/transitions.rs). Config only - no visual change.
  if name == "transition" {
    let next = transition::decode(value)?;
    if el.lifecycle.entered {
      if let Some(next) = next.as_deref() {
        warn_late_from(el.transitions.as_deref(), next);
      }
    }
    el.transitions = next;
    return Ok(Damage::None);
  }

  // Element-level, kind-independent: the node's stable name (see
  // Element::label). Metadata only.
  if name == "label" {
    el.label = match value {
      PropValue::Null => None,
      _ => Some(str_of(value, "label")?.to_string()),
    };
    return Ok(Damage::None);
  }

  // Element-level, kind-independent: `pixelSnap={false}` turns the rounding
  // to the device grid off for the node and its subtree (see
  // Element::pixel_snap_off); true and null are the default, rounding on.
  // The write and its damage are the rendertree's
  // (Element::set_pixel_snap_off).
  if name == "pixelSnap" {
    let off = match value {
      PropValue::Null | PropValue::Bool(true) => false,
      PropValue::Bool(false) => true,
      _ => return Err(format!("pixelSnap must be a boolean, got {}", describe(value))),
    };
    return Ok(el.set_pixel_snap_off(off));
  }

  // `position` is decoded here rather than in the layout style adapter because
  // it has a side effect beyond the taffy Style: it marks the element as a
  // positioning context used to resolve container-relative bounding boxes.
  // Null resets to relative, every kind's initial position.
  if name == "position" {
    let position = match value {
      PropValue::Null => Position::Relative,
      _ => match str_of(value, "position")? {
        "relative" => Position::Relative,
        "absolute" => Position::Absolute,
        v => return Err(format!("Unknown position value \"{v}\"; expected relative or absolute")),
      },
    };
    el.set_position(position);
    return Ok(Damage::Layout);
  }

  // CSS `contain: size` (see LayoutData::contain_size), decoded here because
  // it is a layout flag beside the taffy Style, not a style field. Null
  // clears it. Layout elements only: the "Unknown property" prefix makes the
  // detached rejection warn-and-continue in core, like other name-level
  // rejections.
  if name == "contain" {
    if !el.has_layout() {
      return Err(
        "Unknown property 'contain': a detached element has no box to contain, so this is available on the layout form only"
          .to_string(),
      );
    }
    let contain = match value {
      PropValue::Null => false,
      _ => match str_of(value, "contain")? {
        "size" => true,
        v => return Err(format!("Unknown contain value \"{v}\"; expected size")),
      },
    };
    el.set_contain_size(contain);
    return Ok(Damage::Layout);
  }

  // Marks a retained-paint boundary (see Element::repaint_boundary). The
  // field is element-level, but the JSX contract is view/d-view only
  // (ViewOwnProps): a boundary fences a subtree, and wrapping in a view is
  // the composable way to get one. Handled here rather than in the view
  // adapter because the field lives on Element, not View. Does not affect
  // layout; the write and its damage are the rendertree's
  // (Element::set_repaint_boundary). The "Unknown property" prefix makes the
  // wrong-kind rejection warn-and-continue in core, like other name-level
  // rejections.
  if name == "repaintBoundary" {
    if !matches!(el.kind, ElementKind::View(_)) {
      return Err(
        "Unknown property 'repaintBoundary': repaint boundaries are view-only; wrap this element in a <view> or a <d-view>"
          .to_string(),
      );
    }
    // The removed value names its replacement, so an app written against it
    // learns what to write instead.
    let mode = match value {
      PropValue::Null | PropValue::Bool(false) => BoundaryMode::None,
      PropValue::Bool(true) => BoundaryMode::Recording,
      PropValue::Text(s) if s == "snapshot" => BoundaryMode::Snapshot,
      PropValue::Text(s) if s == "snapshot-no-aa" => {
        return Err(
          "repaintBoundary=\"snapshot-no-aa\" was replaced by repaintBoundary=\"snapshot\" with antialias={false}"
            .to_string(),
        )
      }
      _ => return Err(format!("repaintBoundary must be a boolean or \"snapshot\", got {}", describe(value))),
    };
    return Ok(el.set_repaint_boundary(mode));
  }

  // How a snapshot boundary rasterizes (see Element::antialias); true and
  // null are the default, antialiased. View-only like repaintBoundary, whose
  // snapshot it qualifies, and rejected the same way on other kinds. Off a
  // snapshot boundary it is inert and does not throw: JSX writes props one
  // at a time, in any order. The write and its damage are the rendertree's
  // (Element::set_antialias).
  if name == "antialias" {
    if !matches!(el.kind, ElementKind::View(_)) {
      return Err(
        "Unknown property 'antialias': it says how a snapshot repaint boundary rasterizes, and repaint boundaries are view-only; wrap this element in a <view> or a <d-view>"
          .to_string(),
      );
    }
    let antialias = match value {
      PropValue::Null | PropValue::Bool(true) => true,
      PropValue::Bool(false) => false,
      _ => return Err(format!("antialias must be a boolean, got {}", describe(value))),
    };
    return Ok(el.set_antialias(antialias));
  }

  // Whether a snapshot boundary holds its picture while its subtree changes
  // (see Element::freeze); false and null are the default, live. View-only
  // like repaintBoundary, whose snapshot it holds, and rejected the same way
  // on other kinds. Off a snapshot boundary it is inert and does not throw:
  // JSX writes props one at a time, in any order. The write and its damage
  // are the rendertree's (Element::set_freeze).
  if name == "freeze" {
    if !matches!(el.kind, ElementKind::View(_)) {
      return Err(
        "Unknown property 'freeze': it holds a snapshot repaint boundary's picture, and repaint boundaries are view-only; wrap this element in a <view> or a <d-view>"
          .to_string(),
      );
    }
    let freeze = match value {
      PropValue::Null | PropValue::Bool(false) => false,
      PropValue::Bool(true) => true,
      _ => return Err(format!("freeze must be a boolean, got {}", describe(value))),
    };
    return Ok(el.set_freeze(freeze));
  }

  // Element-level, kind-independent: as an inline atom of a <text>, float out
  // of the flow to one side (see Element::float). Layout: the owning text's
  // runs are re-collected by the post-write resync.
  if name == "float" {
    el.float = match value {
      PropValue::Null => None,
      _ => match str_of(value, "float")? {
        "left" => Some(Side::Left),
        "right" => Some(Side::Right),
        v => return Err(format!("Unknown float value \"{v}\"; expected left or right")),
      },
    };
    return Ok(Damage::Layout);
  }
  if name == "clear" {
    el.clear = match value {
      PropValue::Null => None,
      _ => match str_of(value, "clear")? {
        "left" => Some(Clear::Left),
        "right" => Some(Clear::Right),
        "both" => Some(Clear::Both),
        v => return Err(format!("Unknown clear value \"{v}\"; expected left, right or both")),
      },
    };
    return Ok(Damage::Layout);
  }

  // Element-level, kind-independent: controls hit testing (see hit.rs). Paint/hit
  // only, no layout invalidation. `pointerEvents` is inherited (like CSS): a
  // null clears any local override rather than forcing Auto, so components
  // that forward this prop even when the app never set it do not break
  // inheritance from an ancestor that did.
  if name == "pointerEvents" {
    let pointer_events = match value {
      PropValue::Null => None,
      _ => match str_of(value, "pointerEvents")? {
        "auto" => Some(PointerEvents::Auto),
        "none" => Some(PointerEvents::None),
        "all" => Some(PointerEvents::All),
        v => return Err(format!("Unknown pointerEvents value \"{v}\"; expected auto, none or all")),
      },
    };
    el.set_pointer_events(pointer_events);
    return Ok(Damage::None);
  }

  if name == "cursor" {
    let cursor = match value {
      PropValue::Null => None,
      PropValue::Number(n) => Some(Cursor::Custom(cursor_handle(*n)?)),
      _ => Some(cursor_by_name(str_of(value, "cursor")?)?),
    };
    el.set_cursor(cursor);
    return Ok(Damage::None);
  }

  // Box-geometry vocabulary is detached-only: a layout element's geometry IS
  // its layout box (sized via the width/height layout props), so on a layout
  // element these names are rejected like unknown properties (the renderer
  // warns and continues) instead of silently painting geometry that diverges
  // from the box. View x/y are transforms, not box geometry, and stay.
  if el.has_layout() && detached_only_geometry(&el.kind, name) {
    return Err(format!("Detached-only property '{name}': a layout element's geometry is its layout box (size it with width/height), so this is available on the d-* form only"));
  }

  let handled = match &mut el.kind {
    ElementKind::Window(win) => window::apply(win, name, value, cmd_tx)?,
    ElementKind::View(view) => view::apply(view, name, value)?,
    ElementKind::Rectangle(rect) => rectangle::apply(rect, name, value)?,
    ElementKind::Oval(oval) => oval::apply(oval, name, value)?,
    ElementKind::Line(line) => line::apply(line, name, value)?,
    ElementKind::Path(path) => path::apply(path, name, value)?,
    ElementKind::Text(text) => text::apply(text, name, value)?,
    ElementKind::Span(span) => text::apply_span(span, name, value)?,
    ElementKind::Texture(tex) => texture::apply(tex, name, value, gpu_params)?,
    ElementKind::Shader(sh) => shader::apply(sh, name, value, paint_shader)?,
  };
  if let Some(damage) = handled {
    return Ok(damage);
  }

  if paint::takes(&el.kind, name) {
    if let Some(paint) = el.kind.paint_mut() {
      if let Some(damage) = paint::apply(paint, name, value)? {
        return Ok(damage);
      }
    }
  }

  // A null layout-prop write resets the field to the kind's initial style
  // (computed only on the null path); everything else decodes as usual.
  let initial = if value.is_null() { el.initial_style() } else { None };
  if let Some(style) = el.style_mut() {
    if let Some(initial) = &initial {
      if let Some(damage) = layout::reset(style, initial, name) {
        return Ok(damage);
      }
    } else if let Some(damage) = layout::apply(style, name, value)? {
      return Ok(damage);
    }
  }

  // A view or a window has no paint of its own (ViewOwnProps, WindowProps):
  // the fill is a child draw primitive. The web's background props land
  // here too, being what a backdrop is reached for as. The same "Unknown
  // property" prefix, so core warns and continues; the hint saves the trip
  // to the types.
  let container = match el.kind {
    ElementKind::View(_) => Some("view"),
    ElementKind::Window(_) => Some("window"),
    _ => None,
  };
  if let Some(container) = container {
    if paint::is_paint_prop(name) || is_web_background_prop(name) {
      return Err(format!(
        "Unknown property '{name}': a {container} has no paint; put the fill on a child <rect> (or <d-rect>) covering it"
      ));
    }
  }

  // The paint props a kind with something to draw does not take.
  if paint::is_paint_prop(name) {
    let hint = match el.kind {
      ElementKind::Text(_) => Some("a text has no stroke; `outline` draws a line around its letters"),
      ElementKind::Rectangle(_) | ElementKind::Oval(_) => Some("only a line and a path have stroke joins"),
      ElementKind::Texture(_) => Some("a texture draws its own pixels; `opacity` fades it"),
      _ => None,
    };
    if let Some(hint) = hint {
      return Err(format!("Unknown property '{name}': {hint}"));
    }
  }

  Err(format!("Unknown property '{name}'"))
}

// The CSS names for a backdrop, which have no counterpart here: a fill is
// always a draw primitive's `color`.
fn is_web_background_prop(name: &str) -> bool {
  matches!(name, "background" | "backgroundColor")
}

fn detached_only_geometry(kind: &ElementKind, name: &str) -> bool {
  match kind {
    ElementKind::Rectangle(_) | ElementKind::Oval(_) | ElementKind::Texture(_) | ElementKind::Shader(_) => {
      matches!(name, "x" | "y" | "w" | "h" | "anchorX" | "anchorY")
    }
    ElementKind::Text(_) => matches!(name, "x" | "y" | "w" | "h" | "anchorX"),
    ElementKind::Path(_) => matches!(name, "x" | "y"),
    ElementKind::Line(_) => matches!(name, "x" | "y" | "x1" | "y1" | "x2" | "y2"),
    _ => false,
  }
}

// Renders a PropValue for error messages: scalars verbatim, composites
// summarized, so a bad value names itself instead of just its expected type.
pub(super) fn describe(value: &PropValue) -> String {
  match value {
    PropValue::Null => "null".into(),
    PropValue::Bool(b) => b.to_string(),
    PropValue::Number(n) => n.to_string(),
    PropValue::Text(s) => format!("\"{s}\""),
    PropValue::List(items) => format!("a list of {}", items.len()),
    PropValue::Map(_) => "an object".into(),
  }
}

// Shared value decoders, kept here so every per-element module reads the same.
pub(super) fn f32_of(value: &PropValue, what: &str) -> Result<f32, String> {
  value.as_f64().map(|n| n as f32).ok_or_else(|| format!("{what} must be a number, got {}", describe(value)))
}

// The resettable variant: null (a cleared JS binding) decodes to None, which
// the rendertree setters take as "back to the default". Used by every numeric
// prop; f32_of stays for required interior numbers (gradient fields, designSize
// entries) where null is still an error.
pub(super) fn opt_f32(value: &PropValue, what: &str) -> Result<Option<f32>, String> {
  if value.is_null() {
    return Ok(None);
  }
  f32_of(value, what).map(Some)
}

// `opt_f32` at full precision: for a value whose rule reads it whole (an
// integer, Infinity).
pub(super) fn opt_f64(value: &PropValue, what: &str) -> Result<Option<f64>, String> {
  opt(value, |v| v.as_f64().ok_or_else(|| format!("{what} must be a number, got {}", describe(v))))
}

// A value whose every finite number is valid (a fraction that may lie
// outside 0..1): null resets, NaN and the infinities are refused.
pub(super) fn opt_finite_f32(value: &PropValue, what: &str) -> Result<Option<f32>, String> {
  match opt_f32(value, what)? {
    Some(v) if !v.is_finite() => Err(format!("{what} must be a finite number, got {v}")),
    v => Ok(v),
  }
}

// A declared length or scale: null resets, anything else must be positive.
pub(super) fn opt_positive_f32(value: &PropValue, what: &str) -> Result<Option<f32>, String> {
  match opt_f32(value, what)? {
    Some(v) if v <= 0.0 => Err(format!("{what} must be positive, got {v}")),
    v => Ok(v),
  }
}

// A size where 0 is meaningful (a fontSize of 0 draws nothing, as CSS
// font-size: 0): null resets, anything else must be a finite number >= 0.
pub(super) fn opt_non_negative_f32(value: &PropValue, what: &str) -> Result<Option<f32>, String> {
  match opt_f32(value, what)? {
    Some(v) if !(v >= 0.0 && v.is_finite()) => Err(format!("{what} must be a non-negative number, got {v}")),
    v => Ok(v),
  }
}

pub(super) fn opt_radius(value: &PropValue, what: &str) -> Result<Option<[f32; 4]>, String> {
  if value.is_null() {
    return Ok(None);
  }
  decode_radius(value, what).map(Some)
}

// The same null-means-reset rule for any other decode (the enum props): null
// becomes the None the setter takes as "back to the default", anything else
// goes through `decode` unchanged.
pub(super) fn opt<T>(
  value: &PropValue,
  decode: impl FnOnce(&PropValue) -> Result<T, String>,
) -> Result<Option<T>, String> {
  if value.is_null() {
    return Ok(None);
  }
  decode(value).map(Some)
}

// The branded `pct(n)` value from JS: { __unit: "pct", v: n }. Returns the
// fraction (n / 100), or None for any value that is not a pct. Lets a
// percentage cross the boundary as a first-class value that no consumer has to
// string-parse; a bare number stays pixels.
pub(super) fn as_pct_fraction(value: &PropValue) -> Result<Option<f32>, String> {
  if value.get("__unit").and_then(PropValue::as_str) == Some("pct") {
    let v =
      value.get("v").and_then(PropValue::as_f64).ok_or_else(|| "pct() value must be a number".to_string())? as f32;
    Ok(Some(v / 100.0))
  } else {
    Ok(None)
  }
}

// The CSS `cursor` keywords, each to the platform shape of the same name;
// `none` hides the cursor. Keywords SDL has no shape for (grab, zoom-in, ...)
// are rejected: an app supplies those as image cursors (createCursor).
fn cursor_by_name(name: &str) -> Result<Cursor, String> {
  let shape = match name {
    "none" => return Ok(Cursor::Hidden),
    "default" => CursorShape::Default,
    "text" => CursorShape::Text,
    "wait" => CursorShape::Wait,
    "crosshair" => CursorShape::Crosshair,
    "progress" => CursorShape::Progress,
    "nwse-resize" => CursorShape::NwseResize,
    "nesw-resize" => CursorShape::NeswResize,
    "ew-resize" => CursorShape::EwResize,
    "ns-resize" => CursorShape::NsResize,
    "move" => CursorShape::Move,
    "not-allowed" => CursorShape::NotAllowed,
    "pointer" => CursorShape::Pointer,
    "nw-resize" => CursorShape::NwResize,
    "n-resize" => CursorShape::NResize,
    "ne-resize" => CursorShape::NeResize,
    "e-resize" => CursorShape::EResize,
    "se-resize" => CursorShape::SeResize,
    "s-resize" => CursorShape::SResize,
    "sw-resize" => CursorShape::SwResize,
    "w-resize" => CursorShape::WResize,
    v => {
      return Err(format!(
        "Unknown cursor value \"{v}\"; expected a cursor name (default, pointer, text, ..., none) or a createCursor handle"
      ))
    }
  };
  Ok(Cursor::System(shape))
}

// A createCursor handle: a non-negative integer.
fn cursor_handle(n: f64) -> Result<u64, String> {
  if n < 0.0 || n.fract() != 0.0 {
    return Err(format!("cursor handle must be a non-negative integer, got {n}"));
  }
  Ok(n as u64)
}

pub(super) fn str_of<'a>(value: &'a PropValue, what: &str) -> Result<&'a str, String> {
  value.as_str().ok_or_else(|| format!("{what} must be a string, got {}", describe(value)))
}

// { name: number | number[] } shader uniform values, dispatched by the
// shader's declared GLSL type in alloy (float/int scalar, vec2/3/4, mat4 as
// 16 numbers). The one decoder for the shape: the texture/view/window shader
// props and every flux:gpu params argument (gpu.rs collect_params) come
// through here, so both paths accept and reject identically. Null clears (an
// empty set). A null entry (a JS undefined, so conditional spreads stay
// usable) is skipped; a non-numeric entry is an error. A Float32Array or
// Float64Array marshals as a list and is accepted like one.
pub(super) fn decode_params(value: &PropValue) -> Result<Vec<(String, alloy::ParamValue)>, String> {
  if value.is_null() {
    return Ok(Vec::new());
  }
  let entries =
    value.as_map().ok_or_else(|| format!("Params must be an object of numbers, got {}", describe(value)))?;
  let mut out = Vec::with_capacity(entries.len());
  for (k, v) in entries {
    if v.is_null() {
      continue;
    }
    let param = if let Some(n) = v.as_f64() {
      alloy::ParamValue::Scalar(n as f32)
    } else if let Some(list) = v.as_list() {
      let nums: Option<Vec<f32>> = list.iter().map(|x| x.as_f64().map(|n| n as f32)).collect();
      alloy::ParamValue::Array(nums.ok_or_else(|| format!("Param '{k}' array must contain only numbers"))?)
    } else {
      return Err(format!("Param '{k}' must be a number or an array of numbers, got {}", describe(v)));
    };
    out.push((k.clone(), param));
  }
  Ok(out)
}

// { name: textureId | { id, filter?, wrap? } } sampler bindings, mapping
// sampler uniform names to texture registry ids with an optional per-binding
// sampling override. The one decoder for the shape, like decode_params: the
// shader props and every flux:gpu textures option or argument (gpu.rs
// collect_textures). Null clears; a null entry is skipped; an id must be a
// non-negative integer.
pub(super) fn decode_texture_bindings(value: &PropValue) -> Result<Vec<alloy::TextureBinding>, String> {
  if value.is_null() {
    return Ok(Vec::new());
  }
  let entries =
    value.as_map().ok_or_else(|| format!("Textures must be an object of texture ids, got {}", describe(value)))?;
  let mut out = Vec::with_capacity(entries.len());
  for (k, t) in entries {
    if t.is_null() {
      continue;
    }
    if t.as_map().is_some() {
      let id = t
        .get("id")
        .and_then(texture_id)
        .ok_or_else(|| format!("Texture binding '{k}': 'id' must be a texture id (a non-negative integer)"))?;
      let text = |key: &str| -> Result<Option<String>, String> {
        match t.get(key) {
          None => Ok(None),
          Some(v) if v.is_null() => Ok(None),
          Some(v) => v
            .as_str()
            .map(|s| Some(s.to_string()))
            .ok_or_else(|| format!("Texture binding '{k}': '{key}' must be a string, got {}", describe(v))),
        }
      };
      let (filter, wrap) = (text("filter")?, text("wrap")?);
      let sampler = alloy::SamplerOverride::parse(filter.as_deref(), wrap.as_deref())
        .map_err(|e| format!("Texture binding '{k}': {e}"))?;
      out.push(alloy::TextureBinding { name: k.clone(), id, sampler });
      continue;
    }
    let id = texture_id(t).ok_or_else(|| {
      format!(
        "Texture binding '{k}' must be a texture id (a non-negative integer) or {{ id, filter?, wrap? }}, got {}",
        describe(t)
      )
    })?;
    out.push(alloy::TextureBinding::new(k.clone(), id));
  }
  Ok(out)
}

// A texture registry id: a non-negative integral number. Anything else
// (negative, fractional, non-finite, not a number) is None.
fn texture_id(value: &PropValue) -> Option<u64> {
  match value.as_f64() {
    Some(n) if n >= 0.0 && n.fract() == 0.0 => Some(n as u64),
    _ => None,
  }
}

// JSX sends colors as a packed 0xRRGGBBAA u32 (parsed from a CSS string in JS).
pub(crate) fn packed_to_color(rgba: u32) -> Color {
  Color::new_srgba(
    ((rgba >> 24) & 0xFF) as f32 / 255.0,
    ((rgba >> 16) & 0xFF) as f32 / 255.0,
    ((rgba >> 8) & 0xFF) as f32 / 255.0,
    (rgba & 0xFF) as f32 / 255.0,
  )
}

pub(super) fn decode_color(value: &PropValue) -> Result<Color, String> {
  if let Some(s) = value.as_str() {
    return alloy::color::parse_css(s);
  }
  let rgba = value.as_f64().ok_or_else(|| {
    format!("Color must be a number (packed 0xRRGGBBAA) or a CSS color string, got {}", describe(value))
  })? as u32;
  Ok(packed_to_color(rgba))
}

// { x?, y?, blur?, spread?, color } drop shadow on a shape (CSS box-shadow
// field semantics, single shadow); null clears. `color` is required - the
// tree has no currentColor to inherit. `allow_spread` is false on path,
// whose arbitrary geometry cannot be inflated exactly.
pub(super) fn decode_shadow(value: &PropValue, allow_spread: bool) -> Result<Option<ShadowState>, String> {
  if value.is_null() {
    return Ok(None);
  }
  let entries = value
    .as_map()
    .ok_or_else(|| format!("shadow must be an object {{ x?, y?, blur?, spread?, color }}, got {}", describe(value)))?;
  for (k, _) in entries {
    match k.as_str() {
      "x" | "y" | "blur" | "spread" | "color" => {}
      other => return Err(format!("Unknown shadow key '{other}'; expected x, y, blur, spread or color")),
    }
  }
  let field = |key: &str| -> Result<f32, String> {
    let v = match value.get(key) {
      None => return Ok(0.0),
      Some(v) if v.is_null() => return Ok(0.0),
      Some(v) => f32_of(v, &format!("shadow.{key}"))?,
    };
    if !v.is_finite() {
      return Err(format!("shadow.{key} must be finite, got {v}"));
    }
    Ok(v)
  };
  let (dx, dy, blur, spread) = (field("x")?, field("y")?, field("blur")?, field("spread")?);
  if blur < 0.0 {
    return Err(format!("shadow.blur must be non-negative, got {blur}"));
  }
  if !allow_spread && spread != 0.0 {
    return Err("shadow.spread is not supported on path: an arbitrary path cannot be inflated exactly".to_string());
  }
  let color = match value.get("color") {
    Some(v) if !v.is_null() => decode_color(v)?,
    _ => return Err("shadow.color is required".to_string()),
  };
  Ok(Some(ShadowState { dx, dy, blur, spread, color }))
}

// { color, width } line around a text's letters; null clears. Both are
// required: there is no currentColor to inherit, and a width has no default
// that fits every font size.
pub(super) fn decode_outline(value: &PropValue) -> Result<Option<TextOutline>, String> {
  if value.is_null() {
    return Ok(None);
  }
  let entries =
    value.as_map().ok_or_else(|| format!("outline must be an object {{ color, width }}, got {}", describe(value)))?;
  for (k, _) in entries {
    if !matches!(k.as_str(), "color" | "width") {
      return Err(format!("Unknown outline key '{k}'; expected color or width"));
    }
  }
  let field = |key: &str| match value.get(key) {
    Some(v) if !v.is_null() => Ok(v),
    _ => Err(format!("outline.{key} is required")),
  };
  let width = f32_of(field("width")?, "outline.width")?;
  if !(width.is_finite() && width >= 0.0) {
    return Err(format!("outline.width must be finite and non-negative, got {width}"));
  }
  Ok(Some(TextOutline { color: decode_color(field("color")?)?, width }))
}

// { blur?, grayscale?, sepia?, saturate?, hueRotate?, brightness?,
// contrast?, invert? } backdrop filter on a view: CSS filter-function
// semantics with hueRotate in radians (this API's angle convention). Null,
// or an object with nothing set, clears.
pub(super) fn decode_filter(value: &PropValue) -> Result<Option<FilterState>, String> {
  if value.is_null() {
    return Ok(None);
  }
  let entries =
    value.as_map().ok_or_else(|| format!("filter must be an object of filter amounts, got {}", describe(value)))?;
  let mut f = FilterState::default();
  for (k, v) in entries {
    if v.is_null() {
      continue;
    }
    let n = f32_of(v, &format!("filter.{k}"))?;
    if !n.is_finite() {
      return Err(format!("filter.{k} must be finite, got {n}"));
    }
    // hueRotate is an angle and takes any sign; the amounts do not.
    if k != "hueRotate" && n < 0.0 {
      return Err(format!("filter.{k} must be non-negative, got {n}"));
    }
    let slot = match k.as_str() {
      "blur" => &mut f.blur,
      "grayscale" => &mut f.grayscale,
      "sepia" => &mut f.sepia,
      "saturate" => &mut f.saturate,
      "hueRotate" => &mut f.hue_rotate,
      "brightness" => &mut f.brightness,
      "contrast" => &mut f.contrast,
      "invert" => &mut f.invert,
      other => {
        return Err(format!(
          "Unknown filter key '{other}'; expected blur, grayscale, sepia, saturate, hueRotate, brightness, contrast or invert"
        ))
      }
    };
    *slot = Some(n);
  }
  Ok((!f.is_empty()).then_some(f))
}

// A single number applies to all four corners; an array is
// [top-left, top-right, bottom-right, bottom-left] (CSS border-radius order).
pub(super) fn decode_radius(value: &PropValue, what: &str) -> Result<[f32; 4], String> {
  if let Some(arr) = value.as_list() {
    if arr.len() != 4 {
      return Err(format!(
        "{what} array must have 4 elements [top-left, top-right, bottom-right, bottom-left], got {}",
        arr.len()
      ));
    }
    Ok([
      f32_of(&arr[0], &format!("{what}[0]"))?,
      f32_of(&arr[1], &format!("{what}[1]"))?,
      f32_of(&arr[2], &format!("{what}[2]"))?,
      f32_of(&arr[3], &format!("{what}[3]"))?,
    ])
  } else {
    let v = f32_of(value, what)?;
    Ok([v, v, v, v])
  }
}

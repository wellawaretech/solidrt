// The JSX property decoders, driven through apply_jsx the way the FFI does.
// Pins the fail-soft contract: a bad property VALUE returns Err (which the
// caller throws as a catchable JS error), never a panic, and the message
// names the property, the offending value, and where useful the accepted set.

use std::sync::mpsc::{channel, Receiver};

use crate::alloy_plugins::properties::transition::{anim_prop, decode_node_entry, decode_stagger, LaneRule};
use crate::alloy_plugins::properties::{apply_jsx, PaintCheck};
use crate::alloy_plugins::value::PropValue;
use alloy::rendertree::{
  AnimProp, AnimValue, Curve, Damage, Element, ElementKind, TargetParams, TransitionEntry, TransitionSpec, Window,
  DEFAULT_STROKE_WIDTH,
};
use alloy::AlloyCommand;

fn apply(kind: &str, name: &str, value: PropValue) -> Result<Damage, String> {
  let mut el = Element::from_kind(kind).expect("known kind");
  apply_el(&mut el, name, value)
}

// The variant keeping the element, for multi-write sequences (src then
// params). The gpu_params stub accepts every write, like a valid target.
fn apply_el(el: &mut Element, name: &str, value: PropValue) -> Result<Damage, String> {
  let (tx, _rx) = channel();
  apply_jsx(el, name, &value, &tx, &|_, _| Ok(()), &|_, _| Ok(()))
}

// The variant returning the command receiver, for a property whose effect is
// the command the element sends (the window's size declaration).
fn apply_el_cmds(el: &mut Element, name: &str, value: PropValue) -> (Result<Damage, String>, Receiver<AlloyCommand>) {
  let (tx, rx) = channel();
  let result = apply_jsx(el, name, &value, &tx, &|_, _| Ok(()), &|_, _| Ok(()));
  (result, rx)
}

fn num(n: f64) -> PropValue {
  PropValue::Number(n)
}

fn text(s: &str) -> PropValue {
  PropValue::Text(s.to_string())
}

fn map(entries: &[(&str, PropValue)]) -> PropValue {
  PropValue::Map(entries.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
}

#[test]
fn valid_values_apply() {
  assert_eq!(apply("view", "width", num(100.0)), Ok(Damage::Layout));
  assert_eq!(apply("view", "flexDirection", text("row")), Ok(Damage::Layout));
  // The design size is the children's layout space, not just a paint fit.
  assert_eq!(apply("view", "designSize", PropValue::List(vec![num(100.0), num(40.0)])), Ok(Damage::Layout));
  assert!(apply("view", "rotate", num(0.5)).is_ok());
  assert!(apply("rect", "radius", num(4.0)).is_ok());
  assert!(apply("text", "fontStyle", text("normal")).is_ok());
  assert!(apply("view", "pointerEvents", PropValue::Null).is_ok());
}

#[test]
fn design_size_rejects_a_degenerate_design_space() {
  // A zero, negative or non-finite extent has no fit scale; throw in dev
  // (okf/backlog/dev-prod-validation-policy.md).
  for bad in [[0.0, 40.0], [100.0, -1.0], [f64::NAN, 40.0], [f64::INFINITY, 40.0]] {
    let value = PropValue::List(vec![num(bad[0]), num(bad[1])]);
    assert!(apply("view", "designSize", value).is_err(), "{bad:?} must be rejected");
  }
}

#[test]
fn unknown_name_and_detached_only_keep_their_prefixes() {
  // These two prefixes are matched by core's renderer (setTreeProperty) to
  // warn-and-continue instead of rethrowing; changing them breaks that seam.
  let err = apply("view", "colr", num(0.0)).unwrap_err();
  assert!(err.starts_with("Unknown property"), "{err}");
  let err = apply("rect", "x", num(1.0)).unwrap_err();
  assert!(err.starts_with("Detached-only"), "{err}");
}

#[test]
fn unknown_enum_value_names_value_and_options() {
  let err = apply("view", "flexDirection", text("colum")).unwrap_err();
  assert!(err.contains("\"colum\""), "{err}");
  assert!(err.contains("row-reverse"), "{err}");
  let err = apply("view", "display", text("inline")).unwrap_err();
  assert!(err.contains("\"inline\""), "{err}");
  let err = apply("rect", "drawStyle", text("outline")).unwrap_err();
  assert!(err.contains("stroke-and-fill"), "{err}");
  let err = apply("rect", "blendMode", text("fancy")).unwrap_err();
  assert!(err.contains("\"fancy\""), "{err}");
  let err = apply("text", "fontStyle", text("italik")).unwrap_err();
  assert!(err.contains("italic"), "{err}");
  let err = apply("view", "position", text("fixed")).unwrap_err();
  assert!(err.contains("absolute"), "{err}");
}

#[test]
fn wrong_type_names_the_received_value() {
  let err = apply("view", "rotate", text("fast")).unwrap_err();
  assert_eq!(err, "rotate must be a number, got \"fast\"");
  let err = apply("view", "width", PropValue::Bool(true)).unwrap_err();
  assert!(err.contains("true"), "{err}");
  let err = apply("view", "flexDirection", num(1.0)).unwrap_err();
  assert!(err.contains("must be a string"), "{err}");
  let err = apply("view", "repaintBoundary", num(3.0)).unwrap_err();
  assert!(err.contains("snapshot"), "{err}");
}

#[test]
fn a_scroll_offset_must_be_finite() {
  for axis in ["scrollX", "scrollY"] {
    assert!(apply("view", axis, num(-3.5)).is_ok());
    assert!(apply("view", axis, PropValue::Null).is_ok());
    for bad in [f64::NAN, f64::INFINITY] {
      let err = apply("view", axis, num(bad)).unwrap_err();
      assert!(err.starts_with(&format!("{axis} must be a finite number")), "{err}");
    }
  }
}

#[test]
fn pct_values() {
  let pct = map(&[("__unit", text("pct")), ("v", num(50.0))]);
  assert_eq!(apply("view", "width", pct), Ok(Damage::Layout));
  let bad = map(&[("__unit", text("pct")), ("v", text("half"))]);
  let err = apply("view", "width", bad).unwrap_err();
  assert!(err.contains("pct()"), "{err}");
}

#[test]
fn radius_shapes() {
  let good = PropValue::List(vec![num(1.0), num(2.0), num(3.0), num(4.0)]);
  assert!(apply("rect", "radius", good).is_ok());
  let short = PropValue::List(vec![num(1.0), num(2.0)]);
  let err = apply("rect", "radius", short).unwrap_err();
  assert!(err.contains("4 elements"), "{err}");
  let mixed = PropValue::List(vec![num(1.0), num(2.0), num(3.0), text("x")]);
  let err = apply("rect", "radius", mixed).unwrap_err();
  assert!(err.contains("radius[3]"), "{err}");
}

#[test]
fn params_reject_non_numeric_entries() {
  // Null clears; a wrong-typed entry errors naming the key (previously it was
  // silently skipped). Value errors surface before the src/target routing,
  // so they read the same with or without src - src is set here because a
  // valid params write needs a target to go to.
  let mut el = Element::from_kind("texture").expect("known kind");
  apply_el(&mut el, "src", num(7.0)).expect("src applies");
  assert!(apply_el(&mut el, "params", PropValue::Null).is_ok());
  let ok = map(&[("uTime", num(1.0)), ("uVec", PropValue::List(vec![num(1.0), num(2.0)]))]);
  assert!(apply_el(&mut el, "params", ok).is_ok());
  let bad = map(&[("uTime", text("now"))]);
  let err = apply_el(&mut el, "params", bad).unwrap_err();
  assert!(err.contains("'uTime'"), "{err}");
  let bad_list = map(&[("uVec", PropValue::List(vec![num(1.0), text("x")]))]);
  let err = apply_el(&mut el, "params", bad_list).unwrap_err();
  assert!(err.contains("'uVec'"), "{err}");
}

// The flux:gpu params arguments cross the same boundary as the prop (gpu.rs
// collect_params marshals through to_prop_value and decodes here), so this
// is the one rule for both: `{ uA: 1, uB: undefined }` marshals uB as Null,
// which the decoder skips - conditional spreads write only what is set.
#[test]
fn undefined_param_entries_marshal_as_null_and_are_skipped() {
  use std::cell::RefCell;
  let rt = rquickjs::Runtime::new().expect("js runtime");
  let context = rquickjs::Context::full(&rt).expect("js context");
  context.with(|ctx| {
    let v: rquickjs::Value = ctx.eval("({ uA: 1, uB: undefined, uC: [1, 2], uD: null })").expect("eval");
    let value = crate::alloy_plugins::tree::to_prop_value(&v).expect("marshal");
    let mut el = Element::from_kind("texture").expect("known kind");
    apply_el(&mut el, "src", num(7.0)).expect("src applies");
    let (tx, _rx) = channel();
    let seen: RefCell<Vec<String>> = RefCell::new(Vec::new());
    apply_jsx(
      &mut el,
      "params",
      &value,
      &tx,
      &|_, params| {
        let (TargetParams::Write(params) | TargetParams::Carry(params)) = params;
        *seen.borrow_mut() = params.iter().map(|(k, _)| k.clone()).collect();
        Ok(())
      },
      &|_, _| Ok(()),
    )
    .expect("params applies");
    assert_eq!(*seen.borrow(), vec!["uA".to_string(), "uC".to_string()]);
  });
}

#[test]
fn texture_bindings_require_non_negative_integer_ids() {
  // One rule for the shader props and the flux:gpu textures arguments
  // (gpu.rs collect_textures decodes here too): an id is a registry index,
  // never negative or fractional, in both the bare and the { id } form. A
  // null binding is skipped, like a null param.
  let shader = |textures: PropValue| apply("view", "shader", map(&[("program", num(1.0)), ("textures", textures)]));
  assert!(shader(map(&[("uTex", num(3.0))])).is_ok());
  assert!(shader(map(&[("uTex", map(&[("id", num(3.0)), ("filter", text("nearest"))]))])).is_ok());
  assert!(shader(map(&[("uTex", PropValue::Null), ("uLut", num(3.0))])).is_ok());
  for bad in [num(-1.0), num(1.5), num(f64::NAN), text("3")] {
    let err = shader(map(&[("uTex", bad.clone())])).unwrap_err();
    assert!(err.contains("'uTex'"), "{err}");
    let err = shader(map(&[("uTex", map(&[("id", bad)]))])).unwrap_err();
    assert!(err.contains("'uTex'"), "{err}");
  }
}

#[test]
fn colors_and_gradients() {
  // Colors arrive as raw CSS strings (parsed runtime-side) or as the packed
  // 0xRRGGBBAA number the parseColor binding returns; both decode.
  assert!(apply("rect", "color", text("red")).is_ok());
  assert!(apply("rect", "color", num(0xFF0000FF as u32 as f64)).is_ok());

  let no_stops =
    map(&[("__gradient", text("linear")), ("x0", num(0.0)), ("y0", num(0.0)), ("x1", num(1.0)), ("y1", num(1.0))]);
  let err = apply("rect", "color", no_stops).unwrap_err();
  assert!(err.contains("stops"), "{err}");

  let bad_kind = map(&[("__gradient", text("conic"))]);
  let err = apply("rect", "color", bad_kind).unwrap_err();
  assert!(err.contains("\"conic\""), "{err}");
}

#[test]
fn layout_string_forms() {
  assert!(apply("view", "width", text("50%")).is_ok());
  assert!(apply("view", "width", text("auto")).is_ok());
  let err = apply("view", "width", text("50px")).unwrap_err();
  assert!(err.contains("\"50px\""), "{err}");
  assert!(apply("view", "flex", text("1 0 auto")).is_ok());
  let err = apply("view", "flex", text("a b")).unwrap_err();
  assert!(err.contains("\"a\""), "{err}");
  assert!(apply("view", "gridTemplateColumns", text("1fr 2fr auto")).is_ok());
  let err = apply("view", "gridTemplateColumns", text("1fr wat")).unwrap_err();
  assert!(err.contains("\"wat\""), "{err}");
  assert!(apply("view", "aspectRatio", text("16 / 9")).is_ok());
  let err = apply("view", "aspectRatio", text("16 : 9")).unwrap_err();
  assert!(err.contains("aspectRatio"), "{err}");
}

#[test]
fn shader_object_fields_are_strict() {
  let missing_program = map(&[("params", map(&[]))]);
  let err = apply("view", "shader", missing_program).unwrap_err();
  assert!(err.contains("shader.program"), "{err}");

  let bad_outset = map(&[("program", num(1.0)), ("outset", num(-2.0))]);
  let err = apply("view", "shader", bad_outset).unwrap_err();
  assert!(err.contains("shader.outset"), "{err}");

  let bad_previous = map(&[("program", num(1.0)), ("previous", num(1.0))]);
  let err = apply("view", "shader", bad_previous).unwrap_err();
  assert!(err.contains("shader.previous"), "{err}");

  assert!(apply("view", "shader", PropValue::Null).is_ok());
  assert!(apply("view", "shader", map(&[("program", num(1.0))])).is_ok());
}

#[test]
fn overflow_reads_back_including_with_viewbox() {
  // The layout blind spot from an external report: overflow was set but the
  // props read-back omitted it, making "my bug" and "a clip bug"
  // indistinguishable. Lock the round trip, on the exact prop combination
  // the report used.
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let mut el = Element::from_kind("view").expect("known kind");
  apply_el(&mut el, "overflow", text("hidden")).expect("overflow applies");
  apply_el(&mut el, "designSize", PropValue::List(vec![num(100.0), num(40.0)])).expect("designSize applies");
  let props = read_jsx(&el);
  assert!(
    props.iter().any(|(n, v)| *n == "overflow" && matches!(v, ReadValue::Str(s) if s == "hidden")),
    "props must include overflow"
  );
}

#[test]
fn diverging_overflow_axes_read_back_per_axis() {
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let mut el = Element::from_kind("view").expect("known kind");
  apply_el(&mut el, "overflowY", text("scroll")).expect("overflowY applies");
  let props = read_jsx(&el);
  assert!(props.iter().any(|(n, v)| *n == "overflowY" && matches!(v, ReadValue::Str(s) if s == "scroll")));
  assert!(!props.iter().any(|(n, _)| *n == "overflow" || *n == "overflowX"));
}

#[test]
fn repaint_boundary_is_view_only() {
  // The prop's JSX contract matches ViewOwnProps: view and d-view take it,
  // every other kind rejects it name-level (warn-and-continue in core via
  // the "Unknown property" prefix) instead of silently accepting.
  assert!(apply("view", "repaintBoundary", PropValue::Bool(true)).is_ok());
  assert!(apply("d-view", "repaintBoundary", text("snapshot")).is_ok());
  let err = apply("rect", "repaintBoundary", PropValue::Bool(true)).unwrap_err();
  assert!(err.starts_with("Unknown property"), "{err}");
  assert!(err.contains("view-only"), "{err}");
}

#[test]
fn repaint_boundary_write_reports_the_rendertree_damage() {
  // The arm forwards to Element::set_repaint_boundary: another mode is
  // Compose (the node's own snapshot survives a switch off and back), and
  // the mode in force is no damage.
  use alloy::rendertree::BoundaryMode;
  let mut el = Element::from_kind("view").expect("known kind");
  assert_eq!(apply_el(&mut el, "repaintBoundary", text("snapshot")), Ok(Damage::Compose));
  assert_eq!(apply_el(&mut el, "repaintBoundary", text("snapshot")), Ok(Damage::None));
  assert_eq!(apply_el(&mut el, "repaintBoundary", PropValue::Bool(false)), Ok(Damage::Compose));
  assert_eq!(apply_el(&mut el, "repaintBoundary", PropValue::Null), Ok(Damage::None), "null is off too");
  assert_eq!(apply_el(&mut el, "repaintBoundary", PropValue::Bool(true)), Ok(Damage::Compose));
  assert_eq!(apply_el(&mut el, "repaintBoundary", text("snapshot")), Ok(Damage::Compose));
  // A bad value throws and leaves the mode as it was.
  assert!(apply_el(&mut el, "repaintBoundary", text("pixels")).is_err());
  assert!(el.repaint_boundary == BoundaryMode::Snapshot);
}

#[test]
fn repaint_boundary_snapshot_no_aa_names_its_replacement() {
  // The removed value is not an alias: it throws, and the message says what
  // to write instead. The mode is left as it was.
  use alloy::rendertree::BoundaryMode;
  let mut el = Element::from_kind("view").expect("known kind");
  let err = apply_el(&mut el, "repaintBoundary", text("snapshot-no-aa")).expect_err("the removed value throws");
  assert_eq!(
    err,
    "repaintBoundary=\"snapshot-no-aa\" was replaced by repaintBoundary=\"snapshot\" with antialias={false}"
  );
  assert!(el.repaint_boundary == BoundaryMode::None);
  // Any other bad value names the valid ones.
  let err = apply_el(&mut el, "repaintBoundary", text("pixels")).expect_err("a bad value throws");
  assert_eq!(err, "repaintBoundary must be a boolean or \"snapshot\", got \"pixels\"");
}

#[test]
fn antialias_takes_a_boolean_on_a_view() {
  // The arm forwards to Element::set_antialias: Paint on a snapshot
  // boundary (the same storage, another raster), inert and quiet anywhere
  // else, never a throw off a snapshot (JSX writes props in any order).
  // Null resets to the default, antialiased.
  let mut el = Element::from_kind("view").expect("known kind");
  assert_eq!(apply_el(&mut el, "antialias", PropValue::Bool(false)), Ok(Damage::None), "inert off a snapshot");
  assert!(!el.antialias);
  assert_eq!(apply_el(&mut el, "antialias", PropValue::Null), Ok(Damage::None), "null resets, inert");
  assert!(el.antialias, "null is the default");
  apply_el(&mut el, "repaintBoundary", text("snapshot")).expect("snapshot applies");
  assert_eq!(apply_el(&mut el, "antialias", PropValue::Bool(true)), Ok(Damage::None), "the value in force");
  assert_eq!(apply_el(&mut el, "antialias", PropValue::Bool(false)), Ok(Damage::Paint), "on a snapshot");
  assert_eq!(apply_el(&mut el, "antialias", PropValue::Null), Ok(Damage::Paint), "null resets on a snapshot");
  assert!(el.antialias);
  assert!(apply("d-view", "antialias", PropValue::Bool(false)).is_ok());
  // A value of another type throws and leaves the field as it was.
  let err = apply_el(&mut el, "antialias", text("off")).expect_err("a string throws");
  assert_eq!(err, "antialias must be a boolean, got \"off\"");
  assert!(el.antialias);
  // View-only, like repaintBoundary: name-level on other kinds.
  let err = apply("rect", "antialias", PropValue::Bool(false)).expect_err("a rect rejects it");
  assert!(err.starts_with("Unknown property"), "{err}");
  assert!(err.contains("view-only"), "{err}");
}

#[test]
fn freeze_takes_a_boolean_on_a_view() {
  // The arm forwards to Element::set_freeze: a changing write is Compose
  // (the node is painted, which takes the picture or lets the snapshot rules
  // decide again; off a snapshot it is inert and warns at that paint), the
  // value in force is no damage, and a write off a snapshot never throws (JSX
  // writes props in any order). Null resets to the default, live. An
  // unfreeze over a stale snapshot is Paint, which needs a raster (the GL
  // test's, alloy/tests/boundary_freeze.rs).
  let mut el = Element::from_kind("view").expect("known kind");
  assert!(!el.freeze, "live by default");
  assert_eq!(apply_el(&mut el, "freeze", PropValue::Bool(true)), Ok(Damage::Compose), "off a snapshot");
  assert!(el.freeze && !el.frozen(), "set, and inert off a snapshot");
  assert_eq!(apply_el(&mut el, "freeze", PropValue::Bool(true)), Ok(Damage::None), "the value in force");
  apply_el(&mut el, "repaintBoundary", text("snapshot")).expect("snapshot applies");
  assert!(el.frozen(), "a snapshot boundary with freeze set");
  assert_eq!(apply_el(&mut el, "freeze", PropValue::Null), Ok(Damage::Compose), "null unfreezes");
  assert!(!el.freeze, "null is the default");
  assert_eq!(apply_el(&mut el, "freeze", PropValue::Bool(false)), Ok(Damage::None), "the value in force");
  assert_eq!(apply_el(&mut el, "freeze", PropValue::Bool(true)), Ok(Damage::Compose), "on a snapshot");
  // pixelSnap forwards to Element::set_pixel_snap_off: on a frozen view it
  // decides how the held quad rounds in its parent's slot, Compose.
  assert_eq!(apply_el(&mut el, "pixelSnap", PropValue::Bool(false)), Ok(Damage::Compose), "pixelSnap, frozen");
  assert!(el.pixel_snap_off);
  assert!(apply("d-view", "freeze", PropValue::Bool(true)).is_ok());
  // A value of another type throws and leaves the field as it was.
  let err = apply_el(&mut el, "freeze", text("yes")).expect_err("a string throws");
  assert_eq!(err, "freeze must be a boolean, got \"yes\"");
  assert!(el.freeze);
  // View-only, like repaintBoundary: name-level on other kinds.
  let err = apply("rect", "freeze", PropValue::Bool(true)).expect_err("a rect rejects it");
  assert!(err.starts_with("Unknown property"), "{err}");
  assert!(err.contains("view-only"), "{err}");
}

#[test]
fn freeze_reads_back_while_set() {
  // The tree record shows `freeze: true` wherever it is set, also off a
  // snapshot boundary where it is inert, and nothing at the default. The
  // stale mark (`snapshotStale`) needs a held raster: a node with none
  // shows no mark; the inline mark (`snapshotInline`) a paint.
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let has =
    |el: &Element, name: &str| read_jsx(el).iter().any(|(n, v)| *n == name && matches!(v, ReadValue::Bool(true)));
  let mut el = Element::from_kind("view").expect("known kind");
  assert!(!read_jsx(&el).iter().any(|(n, _)| *n == "freeze"), "the default emits nothing");
  apply_el(&mut el, "freeze", PropValue::Bool(true)).expect("freeze applies");
  assert!(has(&el, "freeze"), "set off a snapshot");
  apply_el(&mut el, "repaintBoundary", text("snapshot")).expect("snapshot applies");
  assert!(has(&el, "freeze"), "set on a snapshot");
  assert!(!has(&el, "snapshotStale"), "no raster held, no stale mark");
  // Nor a node the snapshot arm never painted: it drew nothing inline
  // (alloy's boundary_limit and the app test snapshot-limit read the mark).
  assert!(!has(&el, "snapshotInline"), "never painted, not drawn inline");
  apply_el(&mut el, "freeze", PropValue::Bool(false)).expect("freeze applies");
  assert!(!read_jsx(&el).iter().any(|(n, _)| *n == "freeze"), "the default again emits nothing");
}

#[test]
fn repaint_boundary_reads_back_on_a_d_view() {
  // The observability blind spot from an external report: repaintBoundary
  // lives on Element, not a kind, and read_jsx only walked the kind - so
  // get_render_tree props could neither confirm nor deny that the prop
  // landed on a d-view. Lock the round trip for every accepted form, on a
  // detached element like the report's.
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let mut el = Element::from_kind("d-view").expect("known kind");
  assert!(!read_jsx(&el).iter().any(|(n, _)| *n == "repaintBoundary"), "off-default emits nothing");
  apply_el(&mut el, "repaintBoundary", PropValue::Bool(true)).expect("recording applies");
  assert!(read_jsx(&el).iter().any(|(n, v)| *n == "repaintBoundary" && matches!(v, ReadValue::Bool(true))));
  apply_el(&mut el, "repaintBoundary", text("snapshot")).expect("snapshot applies");
  assert!(read_jsx(&el)
    .iter()
    .any(|(n, v)| *n == "repaintBoundary" && matches!(v, ReadValue::Str(s) if s == "snapshot")));
  apply_el(&mut el, "repaintBoundary", PropValue::Bool(false)).expect("reset applies");
  assert!(!read_jsx(&el).iter().any(|(n, _)| *n == "repaintBoundary"), "reset emits nothing again");
}

#[test]
fn antialias_reads_back_only_when_off() {
  // The tree record shows `antialias: false` wherever it is set, also off a
  // snapshot boundary where it is inert, and nothing at the default.
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let mut el = Element::from_kind("view").expect("known kind");
  assert!(!read_jsx(&el).iter().any(|(n, _)| *n == "antialias"), "the default emits nothing");
  apply_el(&mut el, "antialias", PropValue::Bool(false)).expect("antialias applies");
  assert!(read_jsx(&el).iter().any(|(n, v)| *n == "antialias" && matches!(v, ReadValue::Bool(false))), "off");
  apply_el(&mut el, "repaintBoundary", text("snapshot")).expect("snapshot applies");
  let read = read_jsx(&el);
  assert!(read.iter().any(|(n, v)| *n == "antialias" && matches!(v, ReadValue::Bool(false))), "on a snapshot");
  assert!(read.iter().any(|(n, v)| *n == "repaintBoundary" && matches!(v, ReadValue::Str(s) if s == "snapshot")));
  apply_el(&mut el, "antialias", PropValue::Bool(true)).expect("antialias applies");
  assert!(!read_jsx(&el).iter().any(|(n, _)| *n == "antialias"), "the default again emits nothing");
}

#[test]
fn pixel_snap_is_a_one_way_off_on_every_kind() {
  // Element-level: every kind takes it, laid out or detached. Only false
  // changes anything (Paint: the walk has to reach the node again); true
  // and null are the default, and a write of the value in force is no
  // damage at all. The tree record shows the off-default value only.
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  for kind in ["view", "d-view", "text", "d-text", "rect", "d-rect"] {
    let mut el = Element::from_kind(kind).expect("known kind");
    assert!(!read_jsx(&el).iter().any(|(n, _)| *n == "pixelSnap"), "{kind}: the default emits nothing");
    assert_eq!(apply_el(&mut el, "pixelSnap", PropValue::Bool(true)), Ok(Damage::None), "{kind}");
    assert_eq!(apply_el(&mut el, "pixelSnap", PropValue::Bool(false)), Ok(Damage::Paint), "{kind}");
    assert!(el.pixel_snap_off, "{kind}");
    assert!(read_jsx(&el).iter().any(|(n, v)| *n == "pixelSnap" && matches!(v, ReadValue::Bool(false))), "{kind}");
    assert_eq!(apply_el(&mut el, "pixelSnap", PropValue::Bool(false)), Ok(Damage::None), "{kind}: no change");
    assert_eq!(apply_el(&mut el, "pixelSnap", PropValue::Null), Ok(Damage::Paint), "{kind}: null resets");
    assert!(!el.pixel_snap_off, "{kind}");
  }
  let err = apply("view", "pixelSnap", text("off")).unwrap_err();
  assert_eq!(err, "pixelSnap must be a boolean, got \"off\"");
}

#[test]
fn a_declared_time_scale_reads_back() {
  // `timeScale` is tree state (the rate cascades to the subtree), written
  // through RenderTree::set_time_scale, not apply_jsx; a declared one
  // reads back whatever its value, an undeclared one emits nothing.
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let mut tree = alloy::rendertree::RenderTree::new();
  tree.create_node(1, Element::from_kind("view").expect("known kind"));
  let scale = |tree: &alloy::rendertree::RenderTree| {
    read_jsx(tree.try_node(1).expect("node")).into_iter().find(|(n, _)| *n == "timeScale").map(|(_, v)| v)
  };
  assert!(scale(&tree).is_none(), "undeclared emits nothing");
  tree.set_time_scale(1, Some(1.0)).expect("scale");
  assert!(matches!(scale(&tree), Some(ReadValue::Num(v)) if v == 1.0), "a declared 1 reads back");
  tree.set_time_scale(1, Some(0.0)).expect("scale");
  assert!(matches!(scale(&tree), Some(ReadValue::Num(v)) if v == 0.0));
  tree.set_time_scale(1, None).expect("scale");
  assert!(scale(&tree).is_none(), "null clears it");
}

#[test]
fn texture_params_route_to_the_gpu_channel() {
  // Params are target state: the write goes straight to the GPU channel
  // (production: Context::set_target_params) and produces NO tree damage,
  // so prop-driven shader animation keeps the present-only reuse path.
  use std::cell::RefCell;
  let mut el = Element::from_kind("texture").expect("known kind");
  apply_el(&mut el, "src", num(7.0)).expect("src applies");
  let (tx, _rx) = channel();
  let seen: RefCell<Option<(u64, usize, String)>> = RefCell::new(None);
  let damage = apply_jsx(
    &mut el,
    "params",
    &map(&[("uTime", num(1.5))]),
    &tx,
    &|id, params| {
      let TargetParams::Write(params) = params else { panic!("a params write is no carry") };
      *seen.borrow_mut() = Some((id, params.len(), params[0].0.clone()));
      Ok(())
    },
    &|_, _| Ok(()),
  )
  .expect("params applies");
  assert_eq!(damage, Damage::None);
  assert_eq!(*seen.borrow(), Some((7, 1, "uTime".to_string())));
}

// The writes a `<texture>` sends the GPU channel for the given props, in
// order: the target, whether it is a carry, and the param names. `refused`
// is the one target that takes nothing.
fn texture_writes(el: &mut Element, props: &[(&str, PropValue)], refused: u64) -> Vec<(u64, bool, Vec<String>)> {
  let seen = std::cell::RefCell::new(Vec::new());
  let (tx, _rx) = channel();
  for (name, value) in props {
    let route = |id: u64, params: TargetParams<'_>| {
      if id == refused {
        return Err(format!("target {id} not found"));
      }
      let (carry, list) = match params {
        TargetParams::Write(list) => (false, list),
        TargetParams::Carry(list) => (true, list),
      };
      seen.borrow_mut().push((id, carry, list.iter().map(|(name, _)| name.clone()).collect()));
      Ok(())
    };
    let _ = apply_jsx(el, name, value, &tx, &route, &|_, _| Ok(()));
  }
  seen.into_inner()
}

const NO_TARGET: u64 = 99;

#[test]
fn texture_params_before_src_are_written_with_the_src() {
  let mut el = Element::from_kind("texture").expect("known kind");
  let params = map(&[("uTime", num(1.0))]);
  assert_eq!(texture_writes(&mut el, &[("params", params)], NO_TARGET), vec![], "nothing to write to yet");
  let written = texture_writes(&mut el, &[("src", num(7.0))], NO_TARGET);
  assert_eq!(written, vec![(7, false, vec!["uTime".to_string()])], "a write, so an unknown name is an error");
}

#[test]
fn texture_src_refuses_params_its_target_does_not_take() {
  let mut el = Element::from_kind("texture").expect("known kind");
  apply_el(&mut el, "params", map(&[("uTime", num(1.0))])).expect("params are held");
  let (tx, _rx) = channel();
  let refuse = |id: u64, _: TargetParams<'_>| Err(format!("target {id} not found"));
  let err = apply_jsx(&mut el, "src", &num(NO_TARGET as f64), &tx, &refuse, &|_, _| Ok(())).unwrap_err();
  assert_eq!(err, "params do not fit src 99: target 99 not found");
  let ElementKind::Texture(tex) = &el.kind else { panic!("a texture element") };
  assert_eq!(tex.texture_id, None, "a refused src leaves the element as it was");
  // The params have met no target yet: the next one has to take them all.
  let written = texture_writes(&mut el, &[("src", num(7.0))], NO_TARGET);
  assert_eq!(written, vec![(7, false, vec!["uTime".to_string()])]);
}

#[test]
fn texture_params_carry_over_to_the_next_target() {
  let mut el = Element::from_kind("texture").expect("known kind");
  let written = texture_writes(
    &mut el,
    &[
      ("src", num(7.0)),
      ("params", map(&[("uTime", num(1.0))])),
      ("src", num(7.0)),
      ("src", num(8.0)),
      ("src", PropValue::Null),
      ("src", num(9.0)),
    ],
    NO_TARGET,
  );
  let names = || vec!["uTime".to_string()];
  assert_eq!(written, vec![(7, false, names()), (8, true, names()), (9, true, names())]);
}

#[test]
fn texture_params_read_back() {
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let mut el = Element::from_kind("texture").expect("known kind");
  apply_el(&mut el, "params", map(&[("uTime", num(1.5)), ("uSize", PropValue::List(vec![num(2.0), num(3.0)]))]))
    .expect("params applies");
  let read = read_jsx(&el);
  let Some((_, ReadValue::Map(params))) = read.iter().find(|(name, _)| *name == "params") else {
    panic!("params read back")
  };
  let value = |name: &str| params.iter().find(|(n, _)| n == name).map(|(_, v)| v);
  assert!(matches!(value("uTime"), Some(ReadValue::Num(v)) if *v == 1.5));
  assert!(matches!(value("uSize"), Some(ReadValue::Nums(v)) if *v == [2.0, 3.0]));
}

#[test]
fn texture_params_cleared_write_nothing() {
  let mut el = Element::from_kind("texture").expect("known kind");
  assert_eq!(apply_el(&mut el, "params", PropValue::Null), Ok(Damage::None), "clearing needs no src");
  let written = texture_writes(
    &mut el,
    &[
      ("params", map(&[("uTime", num(1.0))])),
      ("params", PropValue::Null),
      ("src", num(7.0)),
      ("params", map(&[])),
      ("src", num(8.0)),
    ],
    NO_TARGET,
  );
  assert_eq!(written, vec![]);
}

#[test]
fn texture_params_gpu_error_propagates() {
  // An unknown target/uniform errors at the write (the imperative call's
  // contract), surfacing as a catchable JS throw like every value error.
  let mut el = Element::from_kind("texture").expect("known kind");
  apply_el(&mut el, "src", num(7.0)).expect("src applies");
  let (tx, _rx) = channel();
  let err = apply_jsx(
    &mut el,
    "params",
    &map(&[("uX", num(1.0))]),
    &tx,
    &|_, _| Err("target 7 not found".to_string()),
    &|_, _| Ok(()),
  )
  .unwrap_err();
  assert!(err.contains("not found"), "{err}");
}

// The `<shader>` element: its own props decode here; the params and
// inputs checks against a real program need a GL context, so the stub
// stands in for the alloy context and the tests stop at the routing.
#[test]
fn shader_accepts_src_radius_and_detached_geometry() {
  assert_eq!(apply("shader", "src", num(3.0)), Ok(Damage::Paint));
  assert_eq!(apply("shader", "src", PropValue::Null), Ok(Damage::Paint));
  assert_eq!(apply("shader", "radius", num(8.0)), Ok(Damage::Paint));
  assert!(apply("shader", "width", num(120.0)).is_ok());
  for name in ["x", "y", "w", "h"] {
    assert_eq!(apply("d-shader", name, num(10.0)), Ok(Damage::Paint), "{name}");
    let err = apply("shader", name, num(10.0)).unwrap_err();
    assert!(err.starts_with("Detached-only property"), "{name}: {err}");
  }
}

#[test]
fn shader_rejects_a_non_numeric_src() {
  let err = apply("shader", "src", text("plasma")).unwrap_err();
  assert!(err.contains("paint shader id"), "{err}");
}

#[test]
fn shader_params_and_textures_before_src_are_checked_with_the_src() {
  use std::cell::RefCell;
  let mut el = Element::from_kind("shader").expect("known kind");
  let (tx, _rx) = channel();
  let seen: RefCell<Vec<String>> = RefCell::new(Vec::new());
  let mut write = |name: &str, value: PropValue, refuse: &str| {
    let check = |id: u64, check: PaintCheck<'_>| {
      let what = match check {
        PaintCheck::Params(params) => format!("{id} params {} {:?}", params[0].0, params[0].1.components()),
        PaintCheck::Inputs(textures) => format!("{id} inputs {} {}", textures[0].name, textures[0].id),
      };
      if !refuse.is_empty() && what.contains(refuse) {
        return Err(format!("unknown uniform in {what}"));
      }
      seen.borrow_mut().push(what);
      Ok(())
    };
    let result = apply_jsx(&mut el, name, &value, &tx, &|_, _| Ok(()), &check);
    let ElementKind::Shader(sh) = &el.kind else { panic!("a shader element") };
    (result, sh.shader_id, std::mem::take(&mut *seen.borrow_mut()))
  };
  let held = (Ok(Damage::Paint), None, vec![]);
  assert_eq!(write("params", map(&[("uTime", num(1.5))]), ""), held);
  assert_eq!(write("textures", map(&[("uNoise", num(4.0))]), ""), held);
  assert_eq!(write("src", PropValue::Null, ""), held);
  // A refused src names the uniform and leaves the element as it was.
  for (refuse, prop) in [("uTime", "params"), ("uNoise", "textures")] {
    let (result, src, _) = write("src", num(5.0), refuse);
    let err = result.unwrap_err();
    assert!(err.starts_with(&format!("{prop} do not fit src 5: ")) && err.contains(refuse), "{err}");
    assert_eq!(src, None);
  }
  let checks = vec!["5 params uTime [1.5]".to_string(), "5 inputs uNoise 4".to_string()];
  assert_eq!(write("src", num(5.0), ""), (Ok(Damage::Paint), Some(5), checks));
  // Checked once: a later shader skips a held name it lacks, unreported.
  assert_eq!(write("src", num(6.0), ""), (Ok(Damage::Paint), Some(6), vec![]));
}

#[test]
fn shader_params_and_textures_cleared_need_no_check() {
  let mut el = Element::from_kind("shader").expect("known kind");
  let (tx, _rx) = channel();
  for name in ["params", "textures"] {
    assert_eq!(apply_el(&mut el, name, map(&[("uAny", num(4.0))])), Ok(Damage::Paint));
    assert_eq!(apply_el(&mut el, name, PropValue::Null), Ok(Damage::Paint));
  }
  let refuse_all = |_: u64, _: PaintCheck<'_>| Err("checked".to_string());
  assert_eq!(apply_jsx(&mut el, "src", &num(5.0), &tx, &|_, _| Ok(()), &refuse_all), Ok(Damage::Paint));
}

#[test]
fn shader_params_and_textures_are_checked_against_src() {
  use std::cell::RefCell;
  let mut el = Element::from_kind("shader").expect("known kind");
  apply_el(&mut el, "src", num(5.0)).expect("src applies");
  let (tx, _rx) = channel();
  let seen: RefCell<Vec<(u64, String)>> = RefCell::new(Vec::new());
  let check = |id: u64, check: PaintCheck<'_>| {
    let what = match check {
      PaintCheck::Params(params) => format!("params {}", params.len()),
      PaintCheck::Inputs(textures) => format!("inputs {}", textures.len()),
    };
    seen.borrow_mut().push((id, what));
    Ok(())
  };
  let damage =
    apply_jsx(&mut el, "params", &map(&[("uTime", num(1.5))]), &tx, &|_, _| Ok(()), &check).expect("params applies");
  assert_eq!(damage, Damage::Paint);
  apply_jsx(&mut el, "textures", &map(&[("uNoise", num(4.0))]), &tx, &|_, _| Ok(()), &check).expect("textures applies");
  assert_eq!(*seen.borrow(), vec![(5, "params 1".to_string()), (5, "inputs 1".to_string())]);
  // A refused write throws and leaves the element as it was.
  let err = apply_jsx(&mut el, "params", &map(&[("uX", num(1.0))]), &tx, &|_, _| Ok(()), &|_, _| {
    Err("unknown uniform 'uX'".to_string())
  })
  .unwrap_err();
  assert!(err.contains("uX"), "{err}");
  let ElementKind::Shader(sh) = &el.kind else { panic!("a shader element") };
  assert_eq!(sh.params.len(), 1);
  assert_eq!(sh.params[0].name, "uTime");
}

// The `transition` declaration: kind inference (a curve makes a tween,
// otherwise it is a spring; bare duration = critically damped spring) and
// the decode errors.

fn entry_of(el: &Element) -> TransitionEntry {
  el.transitions.as_ref().expect("config set").props[0].1
}

fn spec_of(el: &Element) -> TransitionSpec {
  entry_of(el).spec
}

#[test]
fn transition_bare_duration_is_a_spring() {
  let mut el = Element::from_kind("d-rect").expect("known kind");
  let cfg = map(&[("x", map(&[("duration", num(300.0))]))]);
  assert_eq!(apply_el(&mut el, "transition", cfg), Ok(Damage::None));
  assert!(matches!(spec_of(&el), TransitionSpec::Spring { .. }));
}

#[test]
fn transition_bounce_is_a_spring() {
  let mut el = Element::from_kind("d-rect").expect("known kind");
  let cfg = map(&[("x", map(&[("duration", num(300.0)), ("bounce", num(0.3))]))]);
  assert_eq!(apply_el(&mut el, "transition", cfg), Ok(Damage::None));
  assert!(matches!(spec_of(&el), TransitionSpec::Spring { .. }));
}

#[test]
fn transition_curve_is_a_tween() {
  let mut el = Element::from_kind("d-rect").expect("known kind");
  let cfg = map(&[("x", map(&[("duration", num(300.0)), ("curve", text("ease-out"))]))]);
  assert_eq!(apply_el(&mut el, "transition", cfg), Ok(Damage::None));
  assert!(matches!(spec_of(&el), TransitionSpec::Tween { .. }));
}

#[test]
fn transition_curve_and_bounce_conflict() {
  let mut el = Element::from_kind("d-rect").expect("known kind");
  let cfg = map(&[("x", map(&[("duration", num(300.0)), ("curve", text("ease")), ("bounce", num(0.2))]))]);
  let err = apply_el(&mut el, "transition", cfg).unwrap_err();
  assert!(err.contains("mutually exclusive"), "{err}");
}

#[test]
fn transition_errors_name_the_problem() {
  let mut el = Element::from_kind("d-rect").expect("known kind");
  let missing = apply_el(&mut el, "transition", map(&[("x", map(&[]))])).unwrap_err();
  assert!(missing.contains("duration (ms) is required"), "{missing}");
  let unknown_key =
    apply_el(&mut el, "transition", map(&[("x", map(&[("duration", num(1.0)), ("speed", num(5.0))]))])).unwrap_err();
  assert!(unknown_key.contains("unknown key 'speed'"), "{unknown_key}");
  let bad_prop = apply_el(&mut el, "transition", map(&[("blendMode", map(&[("duration", num(1.0))]))])).unwrap_err();
  assert!(bad_prop.contains("not an animatable property"), "{bad_prop}");
  let bad_curve =
    apply_el(&mut el, "transition", map(&[("x", map(&[("duration", num(1.0)), ("curve", text("zoom"))]))]))
      .unwrap_err();
  assert!(bad_curve.contains("unknown curve"), "{bad_curve}");
  let bad_bounce =
    apply_el(&mut el, "transition", map(&[("x", map(&[("duration", num(1.0)), ("bounce", num(2.0))]))])).unwrap_err();
  assert!(bad_bounce.contains("bounce must be in (-1, 1]"), "{bad_bounce}");
}

#[test]
fn transition_shorthand_strings() {
  // A bare string is the `all` catch-all; a per-property string is that
  // entry. No curve = spring (bounce 0); a curve makes a tween; a second
  // time value is the delay.
  let mut el = Element::from_kind("d-rect").expect("known kind");
  apply_el(&mut el, "transition", text("300ms")).expect("bare duration string");
  let all = el.transitions.as_ref().expect("config set").all.expect("all set");
  assert!(matches!(all.spec, TransitionSpec::Spring { .. }));
  assert_eq!(all.delay_ms, 0.0);

  apply_el(&mut el, "transition", text("300ms ease-out 100ms")).expect("curve and delay");
  let all = el.transitions.as_ref().expect("config set").all.expect("all set");
  assert!(matches!(all.spec, TransitionSpec::Tween { .. }));
  assert_eq!(all.delay_ms, 100.0);

  apply_el(&mut el, "transition", map(&[("x", text("200ms ease-in-out"))])).expect("per-property string");
  assert!(matches!(spec_of(&el), TransitionSpec::Tween { .. }));

  let bad = apply_el(&mut el, "transition", text("fast")).unwrap_err();
  assert!(bad.contains("cannot read \"fast\""), "{bad}");
  let no_duration = apply_el(&mut el, "transition", text("ease-out")).unwrap_err();
  assert!(no_duration.contains("a duration like \"300ms\" is required"), "{no_duration}");
  let three_times = apply_el(&mut el, "transition", text("1ms 2ms 3ms")).unwrap_err();
  assert!(three_times.contains("too many time values"), "{three_times}");
}

#[test]
fn transition_delay_decodes_and_validates() {
  let mut el = Element::from_kind("d-rect").expect("known kind");
  let cfg = map(&[("x", map(&[("duration", num(300.0)), ("delay", num(150.0))]))]);
  apply_el(&mut el, "transition", cfg).expect("delay applies");
  assert_eq!(entry_of(&el).delay_ms, 150.0);
  let bad =
    apply_el(&mut el, "transition", map(&[("x", map(&[("duration", num(1.0)), ("delay", num(-5.0))]))])).unwrap_err();
  assert!(bad.contains("delay must be a non-negative number"), "{bad}");
}

#[test]
fn transition_from_decodes_per_property_only() {
  let mut el = Element::from_kind("d-rect").expect("known kind");
  let cfg = map(&[("x", map(&[("duration", num(300.0)), ("from", num(-40.0))]))]);
  apply_el(&mut el, "transition", cfg).expect("scalar from applies");
  assert!(matches!(entry_of(&el).from, Some(ep) if matches!(ep.value, AnimValue::Scalar(v) if v == -40.0)));

  // The color property takes a CSS string (or a packed number).
  let cfg = map(&[("color", map(&[("duration", num(300.0)), ("from", text("tomato"))]))]);
  apply_el(&mut el, "transition", cfg).expect("color from applies");
  assert!(matches!(entry_of(&el).from, Some(ep) if matches!(ep.value, AnimValue::Color(_))));

  let under_all =
    apply_el(&mut el, "transition", map(&[("all", map(&[("duration", num(1.0)), ("from", num(0.0))]))])).unwrap_err();
  assert!(under_all.contains("from is per-property"), "{under_all}");
  let bad =
    apply_el(&mut el, "transition", map(&[("x", map(&[("duration", num(1.0)), ("from", text("left"))]))])).unwrap_err();
  assert!(bad.contains("from must be a number"), "{bad}");
}

#[test]
fn transition_exit_decodes_per_property_only() {
  let mut el = Element::from_kind("d-rect").expect("known kind");
  let cfg = map(&[("y", map(&[("duration", num(500.0)), ("exit", num(640.0))]))]);
  apply_el(&mut el, "transition", cfg).expect("scalar exit applies");
  assert!(matches!(entry_of(&el).exit, Some(ep) if matches!(ep.value, AnimValue::Scalar(v) if v == 640.0)));

  let cfg = map(&[("color", map(&[("duration", num(300.0)), ("exit", text("transparent"))]))]);
  apply_el(&mut el, "transition", cfg).expect("color exit applies");
  assert!(matches!(entry_of(&el).exit, Some(ep) if matches!(ep.value, AnimValue::Color(_))));

  let under_all =
    apply_el(&mut el, "transition", map(&[("all", map(&[("duration", num(1.0)), ("exit", num(0.0))]))])).unwrap_err();
  assert!(under_all.contains("exit is per-property"), "{under_all}");
}

fn layout_of(el: &Element) -> Option<TransitionEntry> {
  el.transitions.as_ref().expect("config").layout
}

#[test]
fn transition_layout_forms() {
  let mut el = Element::from_kind("view").expect("known kind");
  // An entry of its own: object or shorthand, delay included.
  let own = map(&[("layout", map(&[("duration", num(250.0)), ("curve", text("ease-out")), ("delay", num(20.0))]))]);
  apply_el(&mut el, "transition", own).expect("layout object");
  let entry = layout_of(&el).expect("layout entry");
  assert!(matches!(entry.spec, TransitionSpec::Tween { duration_ms, .. } if duration_ms == 250.0));
  assert_eq!(entry.delay_ms, 20.0);
  apply_el(&mut el, "transition", map(&[("layout", text("100ms linear"))])).expect("layout shorthand");
  assert!(
    matches!(layout_of(&el).expect("layout entry").spec, TransitionSpec::Tween { duration_ms, .. } if duration_ms == 100.0)
  );

  // `true` borrows the all entry's motion, in either key order, and needs one.
  let all = map(&[("duration", num(300.0))]);
  apply_el(&mut el, "transition", map(&[("layout", PropValue::Bool(true)), ("all", all.clone())]))
    .expect("layout true");
  assert!(matches!(layout_of(&el).expect("borrowed").spec, TransitionSpec::Spring { .. }));
  let missing = apply_el(&mut el, "transition", map(&[("layout", PropValue::Bool(true))])).unwrap_err();
  assert!(missing.contains("no all"), "{missing}");

  // false and null declare none; a bare all never covers layout.
  apply_el(&mut el, "transition", map(&[("all", all.clone()), ("layout", PropValue::Bool(false))]))
    .expect("layout false");
  assert!(layout_of(&el).is_none());
  apply_el(&mut el, "transition", map(&[("all", all)])).expect("all alone");
  assert!(layout_of(&el).is_none());
  apply_el(&mut el, "transition", text("300ms")).expect("shorthand alone");
  assert!(layout_of(&el).is_none());

  // Lifecycle endpoints do not apply: a slide's endpoints are the boxes.
  for key in ["from", "exit"] {
    let bad = map(&[("layout", map(&[("duration", num(1.0)), (key, num(0.0))]))]);
    let err = apply_el(&mut el, "transition", bad).unwrap_err();
    assert!(err.contains("layout") && err.contains(key), "{err}");
  }

  // Never a property write target: the slide lane is the tree's alone.
  assert!(anim_prop("layout").is_none());
}

fn curve(name: &str) -> Curve {
  Curve::named(name).expect("a CSS curve name")
}

#[test]
fn transition_endpoint_object_owns_its_direction() {
  // A bare endpoint value rides on the entry's motion; the object form
  // overrides per field, the rest inherited (delay included).
  let mut el = Element::from_kind("d-rect").expect("known kind");
  let cfg = map(&[(
    "opacity",
    map(&[
      ("duration", num(350.0)),
      ("curve", text("ease-out")),
      ("delay", num(20.0)),
      ("from", num(0.0)),
      ("exit", map(&[("value", num(0.0)), ("curve", text("ease-in")), ("duration", num(200.0))])),
    ]),
  )]);
  apply_el(&mut el, "transition", cfg).expect("endpoint object applies");
  let entry = entry_of(&el);
  let from = entry.from.expect("from set");
  assert!(matches!(from.value, AnimValue::Scalar(v) if v == 0.0));
  assert!(
    matches!(from.spec, TransitionSpec::Tween { duration_ms, curve: c } if duration_ms == 350.0 && c == curve("ease-out"))
  );
  assert_eq!(from.delay_ms, 20.0);
  let exit = entry.exit.expect("exit set");
  assert!(
    matches!(exit.spec, TransitionSpec::Tween { duration_ms, curve: c } if duration_ms == 200.0 && c == curve("ease-in"))
  );
  assert_eq!(exit.delay_ms, 20.0, "delay inherited from the entry");

  // Naming a curve on a spring entry (or a bounce on a tween entry) decides
  // the kind, with the entry's duration; an own delay replaces the entry's.
  let cfg = map(&[(
    "x",
    map(&[
      ("duration", num(500.0)),
      ("bounce", num(0.2)),
      ("delay", num(20.0)),
      ("exit", map(&[("value", num(80.0)), ("curve", text("ease-in")), ("delay", num(5.0))])),
    ]),
  )]);
  apply_el(&mut el, "transition", cfg).expect("tween exit on a spring entry");
  let exit = entry_of(&el).exit.expect("exit set");
  assert!(
    matches!(exit.spec, TransitionSpec::Tween { duration_ms, curve: c } if duration_ms == 500.0 && c == curve("ease-in"))
  );
  assert_eq!(exit.delay_ms, 5.0);
  let cfg = map(&[(
    "x",
    map(&[
      ("duration", num(300.0)),
      ("curve", text("ease")),
      ("from", map(&[("value", num(-40.0)), ("bounce", num(0.3))])),
    ]),
  )]);
  apply_el(&mut el, "transition", cfg).expect("spring enter on a tween entry");
  assert!(matches!(entry_of(&el).from.expect("from set").spec, TransitionSpec::Spring { .. }));

  let no_value = apply_el(
    &mut el,
    "transition",
    map(&[("x", map(&[("duration", num(1.0)), ("exit", map(&[("curve", text("ease-in"))]))]))]),
  )
  .unwrap_err();
  assert!(no_value.contains("transition.x.exit: value is required"), "{no_value}");
  let unknown = apply_el(
    &mut el,
    "transition",
    map(&[("x", map(&[("duration", num(1.0)), ("exit", map(&[("value", num(0.0)), ("speed", num(1.0))]))]))]),
  )
  .unwrap_err();
  assert!(unknown.contains("transition.x.exit: unknown key 'speed'"), "{unknown}");
  let clash = apply_el(
    &mut el,
    "transition",
    map(&[(
      "x",
      map(&[
        ("duration", num(1.0)),
        ("exit", map(&[("value", num(0.0)), ("curve", text("ease")), ("bounce", num(0.1))])),
      ]),
    )]),
  )
  .unwrap_err();
  assert!(clash.contains("mutually exclusive"), "{clash}");
}

#[test]
fn transition_stagger_decodes_and_validates() {
  let mut el = Element::from_kind("view").expect("known kind");
  // A pure group declaration: stagger with no property entries.
  apply_el(&mut el, "transition", map(&[("stagger", num(60.0))])).expect("stagger applies");
  assert_eq!(el.transitions.as_ref().expect("config set").stagger_ms, Some(60.0));
  // And alongside entries.
  let cfg = map(&[("stagger", num(80.0)), ("opacity", map(&[("duration", num(200.0))]))]);
  apply_el(&mut el, "transition", cfg).expect("stagger + entries");
  let config = el.transitions.as_ref().expect("config set");
  assert_eq!(config.stagger_ms, Some(80.0));
  assert_eq!(config.props.len(), 1);

  let bad = apply_el(&mut el, "transition", map(&[("stagger", num(0.0))])).unwrap_err();
  assert!(bad.contains("stagger: must be a positive number"), "{bad}");
  let not_num = apply_el(&mut el, "transition", map(&[("stagger", text("fast"))])).unwrap_err();
  assert!(not_num.contains("stagger: must be a number"), "{not_num}");
}

#[test]
fn transition_null_clears() {
  let mut el = Element::from_kind("d-rect").expect("known kind");
  let cfg = map(&[("x", map(&[("duration", num(300.0))]))]);
  apply_el(&mut el, "transition", cfg).expect("config applies");
  assert_eq!(apply_el(&mut el, "transition", PropValue::Null), Ok(Damage::None));
  assert!(el.transitions.is_none());
}

#[test]
fn color_accepts_css_strings_and_packed_numbers() {
  assert_eq!(apply("rect", "color", text("tomato")), Ok(Damage::Paint));
  assert_eq!(apply("rect", "color", num(0xff0000ff_u32 as f64)), Ok(Damage::Paint));
  let err = apply("rect", "color", text("no-such-color")).unwrap_err();
  assert!(err.contains("Invalid color"), "{err}");
}

#[test]
fn null_resets_props_to_defaults() {
  // The reactive clearing pattern (scale={style()?.scale} flipping back to
  // undefined): null is a defined value meaning "back to the default", on
  // numeric, transform, paint and layout props alike - not a validation
  // error. See okf/done/null-resets-numeric-props.md.
  use alloy::rendertree::ElementKind;
  use taffy::prelude::*;

  // Transform props reset to unset, restoring the translation-only path.
  let mut el = Element::from_kind("view").expect("known kind");
  apply_el(&mut el, "scale", num(2.0)).expect("scale applies");
  apply_el(&mut el, "rotate", num(1.0)).expect("rotate applies");
  assert_eq!(apply_el(&mut el, "scale", PropValue::Null), Ok(Damage::Compose));
  apply_el(&mut el, "rotate", PropValue::Null).expect("null resets rotate");
  let ElementKind::View(v) = &el.kind else { panic!("view kind") };
  assert_eq!((v.scale, v.scale_x, v.scale_y, v.rotate), (None, None, None, None));

  // Detached geometry resets to unset - w back to "fill the inherited box",
  // which no concrete number could express.
  let mut el = Element::from_kind("d-rect").expect("known kind");
  apply_el(&mut el, "w", num(40.0)).expect("w applies");
  apply_el(&mut el, "w", PropValue::Null).expect("null resets w");
  apply_el(&mut el, "radius", num(4.0)).expect("radius applies");
  apply_el(&mut el, "radius", PropValue::Null).expect("null resets radius");
  let ElementKind::Rectangle(r) = &el.kind else { panic!("rect kind") };
  assert_eq!((r.geometry.w, r.radius), (None, None));

  // Paint metrics reset to the PaintState defaults (the stroke width to
  // SVG's 1, not to 0, which would draw no stroke).
  let mut el = Element::from_kind("rect").expect("known kind");
  apply_el(&mut el, "strokeWidth", num(8.0)).expect("strokeWidth applies");
  apply_el(&mut el, "strokeWidth", PropValue::Null).expect("null resets strokeWidth");
  let ElementKind::Rectangle(r) = &el.kind else { panic!("rect kind") };
  assert_eq!(r.paint.stroke_width, DEFAULT_STROKE_WIDTH);

  // A span's numeric override clears back to inheriting the paragraph value.
  let mut el = Element::from_kind("span").expect("known kind");
  apply_el(&mut el, "fontSize", num(12.0)).expect("fontSize applies");
  apply_el(&mut el, "fontSize", PropValue::Null).expect("null resets fontSize");
  let ElementKind::Span(s) = &el.kind else { panic!("span kind") };
  assert_eq!(s.overrides.font_size, None);

  // Layout props reset to the KIND's initial style, not taffy's: a view's
  // flexDirection goes back to column.
  let mut el = Element::from_kind("view").expect("known kind");
  apply_el(&mut el, "width", num(100.0)).expect("width applies");
  apply_el(&mut el, "flexDirection", text("row")).expect("flexDirection applies");
  assert_eq!(apply_el(&mut el, "width", PropValue::Null), Ok(Damage::Layout));
  apply_el(&mut el, "flexDirection", PropValue::Null).expect("null resets flexDirection");
  let style = el.style().expect("layout element");
  assert_eq!(style.size.width, Dimension::auto());
  assert_eq!(style.flex_direction, FlexDirection::Column);

  // Enum props reset to their kind defaults.
  let mut el = Element::from_kind("rect").expect("known kind");
  apply_el(&mut el, "drawStyle", text("stroke")).expect("drawStyle applies");
  apply_el(&mut el, "drawStyle", PropValue::Null).expect("null resets drawStyle");
  apply_el(&mut el, "color", text("red")).expect("color applies");
  apply_el(&mut el, "color", PropValue::Null).expect("null resets color");
  let ElementKind::Rectangle(r) = &el.kind else { panic!("rect kind") };
  assert_eq!(r.paint.draw_style, alloy::renderer::DrawStyle::Fill);
  assert_eq!(r.paint.color.red, 0.5);

  // A span's color null drops the paint OVERRIDE (inherit the paragraph's
  // color), rather than pinning the default paint.
  let mut el = Element::from_kind("span").expect("known kind");
  apply_el(&mut el, "color", text("red")).expect("color applies");
  apply_el(&mut el, "color", PropValue::Null).expect("null clears override");
  let ElementKind::Span(s) = &el.kind else { panic!("span kind") };
  assert!(s.overrides.paint.is_none());

  // A bad non-null value still errors; an unknown prop stays unknown on null.
  let err = apply("view", "scale", text("big")).unwrap_err();
  assert!(err.contains("scale"), "{err}");
  let err = apply("rect", "drawStyle", text("outline")).unwrap_err();
  assert!(err.contains("stroke-and-fill"), "{err}");
  let err = apply("view", "colr", PropValue::Null).unwrap_err();
  assert!(err.starts_with("Unknown property"), "{err}");
}

#[test]
fn line_points_decode_and_reject() {
  let pts = |v: &[f64]| PropValue::List(v.iter().map(|n| num(*n)).collect());
  // Content, not box geometry: allowed on the layout form too, and sizes it.
  assert_eq!(apply("d-line", "points", pts(&[0.0, 0.0, 10.0, 5.0])), Ok(Damage::Layout));
  assert_eq!(apply("line", "points", pts(&[0.0, 0.0, 10.0, 5.0])), Ok(Damage::Layout));
  assert_eq!(apply("d-line", "points", PropValue::Null), Ok(Damage::Layout));
  assert_eq!(apply("d-line", "closed", PropValue::Bool(true)), Ok(Damage::Paint));
  assert_eq!(apply("d-line", "closed", PropValue::Null), Ok(Damage::Paint));

  let odd = apply("d-line", "points", pts(&[0.0, 0.0, 10.0])).expect_err("odd count");
  assert!(odd.contains("points") && odd.contains("even"), "{odd}");
  let bad = apply("d-line", "points", PropValue::List(vec![num(0.0), text("x")])).expect_err("non-number");
  assert!(bad.contains("points[1]"), "{bad}");
  let not_list = apply("d-line", "points", num(3.0)).expect_err("not a list");
  assert!(not_list.contains("points must be an array"), "{not_list}");
  let bad_closed = apply("d-line", "closed", num(1.0)).expect_err("closed");
  assert!(bad_closed.contains("closed must be a boolean"), "{bad_closed}");
}

// A Float32Array/Float64Array is an object, not an array, to the marshaller;
// the typed-array branch turns it into the same list a number[] gives, so the
// `points` decoder sees one shape.
#[test]
fn float_typed_arrays_marshal_as_number_lists() {
  let rt = rquickjs::Runtime::new().expect("js runtime");
  let context = rquickjs::Context::full(&rt).expect("js context");
  context.with(|ctx| {
    let marshal = |src: &str| -> PropValue {
      let v: rquickjs::Value = ctx.eval(src).expect("eval");
      crate::alloy_plugins::tree::to_prop_value(&v).expect("marshal")
    };
    let nums = |v: &PropValue| -> Option<Vec<f64>> { v.as_list()?.iter().map(|x| x.as_f64()).collect() };
    assert_eq!(nums(&marshal("new Float32Array([1.5, -2, 3, 4])")), Some(vec![1.5, -2.0, 3.0, 4.0]));
    assert_eq!(nums(&marshal("new Float64Array([1.5, -2, 3, 4])")), Some(vec![1.5, -2.0, 3.0, 4.0]));
    assert_eq!(nums(&marshal("new Float32Array([1, 2, 3, 4]).subarray(1, 3)")), Some(vec![2.0, 3.0]));
    assert_eq!(nums(&marshal("new Float32Array(0)")), Some(vec![]));
    assert_eq!(apply("d-line", "points", marshal("new Float32Array([0, 0, 10, 5])")), Ok(Damage::Layout));
  });
}

// PaintState's null reset is fill; a line's is stroke, and the adapter keeps
// it that way (a component forwarding an unset drawStyle must not turn a
// line into a polygon).
#[test]
fn line_draw_style_null_resets_to_stroke() {
  use alloy::renderer::DrawStyle;
  let style = |el: &Element| el.kind.paint().expect("line has paint").draw_style;
  let mut el = Element::from_kind("d-line").expect("known kind");
  assert_eq!(style(&el), DrawStyle::Stroke);
  assert_eq!(apply_el(&mut el, "drawStyle", text("fill")), Ok(Damage::Paint));
  assert_eq!(style(&el), DrawStyle::Fill);
  assert_eq!(apply_el(&mut el, "drawStyle", PropValue::Null), Ok(Damage::Paint));
  assert_eq!(style(&el), DrawStyle::Stroke);
  let mut rect = Element::from_kind("d-rect").expect("known kind");
  assert_eq!(apply_el(&mut rect, "drawStyle", PropValue::Null), Ok(Damage::Paint));
  assert_eq!(style(&rect), DrawStyle::Fill);
}

#[test]
fn path_dash_props_apply_and_transition() {
  let mut el = Element::from_kind("d-path").expect("known kind");
  let dash = |el: &Element| match &el.kind {
    ElementKind::Path(p) => (p.on_length, p.off_length, p.dash_offset),
    _ => unreachable!(),
  };
  assert_eq!(apply_el(&mut el, "onLength", num(12.0)), Ok(Damage::Paint));
  assert_eq!(apply_el(&mut el, "offLength", num(8.0)), Ok(Damage::Paint));
  assert_eq!(apply_el(&mut el, "dashOffset", num(3.5)), Ok(Damage::Paint));
  assert_eq!(dash(&el), (Some(12.0), Some(8.0), Some(3.5)));
  assert_eq!(apply_el(&mut el, "offLength", PropValue::Null), Ok(Damage::Paint));
  assert_eq!(dash(&el), (Some(12.0), None, Some(3.5)));
  let err = apply_el(&mut el, "onLength", text("far")).unwrap_err();
  assert!(err.contains("onLength"), "{err}");
  let cfg = map(&[("dashOffset", map(&[("duration", num(1.0))]))]);
  assert_eq!(apply_el(&mut el, "transition", cfg), Ok(Damage::None));
  assert_eq!(el.transitions.as_ref().expect("config set").props[0].0, AnimProp::DashOffset);
}

#[test]
fn box_dash_props_apply_and_transition() {
  for kind in ["d-rect", "d-oval"] {
    let mut el = Element::from_kind(kind).expect("known kind");
    let dash = |el: &Element| match &el.kind {
      ElementKind::Rectangle(r) => (r.on_length, r.off_length, r.dash_offset),
      ElementKind::Oval(o) => (o.on_length, o.off_length, o.dash_offset),
      _ => unreachable!(),
    };
    assert_eq!(apply_el(&mut el, "onLength", num(12.0)), Ok(Damage::Paint));
    assert_eq!(apply_el(&mut el, "offLength", num(8.0)), Ok(Damage::Paint));
    assert_eq!(apply_el(&mut el, "dashOffset", num(3.5)), Ok(Damage::Paint));
    assert_eq!(dash(&el), (Some(12.0), Some(8.0), Some(3.5)), "{kind}");
    assert_eq!(apply_el(&mut el, "offLength", PropValue::Null), Ok(Damage::Paint));
    assert_eq!(dash(&el), (Some(12.0), None, Some(3.5)), "{kind}");
    let cfg = map(&[("dashOffset", map(&[("duration", num(1.0))]))]);
    assert_eq!(apply_el(&mut el, "transition", cfg), Ok(Damage::None));
    assert_eq!(el.transitions.as_ref().expect("config set").props[0].0, AnimProp::DashOffset);
  }
}

#[test]
fn path_length_applies_on_every_stroked_kind_and_must_be_positive() {
  for kind in ["d-path", "d-line", "d-rect", "d-oval"] {
    let mut el = Element::from_kind(kind).expect("known kind");
    let declared = |el: &Element| match &el.kind {
      ElementKind::Path(p) => p.path_length,
      ElementKind::Line(l) => l.path_length,
      ElementKind::Rectangle(r) => r.path_length,
      ElementKind::Oval(o) => o.path_length,
      _ => unreachable!(),
    };
    assert_eq!(apply_el(&mut el, "pathLength", num(1.0)), Ok(Damage::Paint));
    assert_eq!(declared(&el), Some(1.0));
    let err = apply_el(&mut el, "pathLength", num(0.0)).unwrap_err();
    assert!(err.contains("pathLength") && err.contains("positive"), "{err}");
    assert_eq!(declared(&el), Some(1.0), "{kind}: a rejected write changes nothing");
    assert_eq!(apply_el(&mut el, "pathLength", PropValue::Null), Ok(Damage::Paint));
    assert_eq!(declared(&el), None);
  }
}

#[test]
fn line_dash_offset_applies_and_transitions() {
  let mut el = Element::from_kind("d-line").expect("known kind");
  let offset = |el: &Element| match &el.kind {
    ElementKind::Line(l) => l.dash_offset,
    _ => unreachable!(),
  };
  assert_eq!(apply_el(&mut el, "dashOffset", num(12.5)), Ok(Damage::Paint));
  assert_eq!(offset(&el), Some(12.5));
  assert_eq!(apply_el(&mut el, "dashOffset", PropValue::Null), Ok(Damage::Paint));
  assert_eq!(offset(&el), None);
  let err = apply_el(&mut el, "dashOffset", text("far")).unwrap_err();
  assert!(err.contains("dashOffset"), "{err}");
  let cfg = map(&[("dashOffset", map(&[("duration", num(1.0))]))]);
  assert_eq!(apply_el(&mut el, "transition", cfg), Ok(Damage::None));
  assert_eq!(el.transitions.as_ref().expect("config set").props[0].0, AnimProp::DashOffset);
}

#[test]
fn shadow_decodes_and_validates() {
  let good =
    map(&[("x", num(2.0)), ("y", num(4.0)), ("blur", num(12.0)), ("spread", num(2.0)), ("color", text("#00000066"))]);
  assert_eq!(apply("rect", "shadow", good.clone()), Ok(Damage::Paint));
  assert_eq!(apply("oval", "shadow", good.clone()), Ok(Damage::Paint));
  // Null clears.
  assert_eq!(apply("rect", "shadow", PropValue::Null), Ok(Damage::Paint));
  // color is required: the tree has no currentColor to inherit.
  let err = apply("rect", "shadow", map(&[("blur", num(4.0))])).unwrap_err();
  assert!(err.contains("color"), "{err}");
  // spread cannot inflate an arbitrary path exactly, so path rejects it...
  let err = apply("path", "shadow", good).unwrap_err();
  assert!(err.contains("spread"), "{err}");
  // ...but takes every other field.
  let no_spread = map(&[("color", text("black")), ("blur", num(4.0))]);
  assert_eq!(apply("path", "shadow", no_spread), Ok(Damage::Paint));
  let err = apply("rect", "shadow", map(&[("color", text("black")), ("radius", num(4.0))])).unwrap_err();
  assert!(err.contains("'radius'"), "{err}");
  let negative = map(&[("color", text("black")), ("blur", num(-1.0))]);
  assert!(apply("rect", "shadow", negative).is_err());
  let err = apply("rect", "shadow", num(4.0)).unwrap_err();
  assert!(err.contains("object"), "{err}");
}

#[test]
fn backdrop_filter_decodes_and_validates() {
  let good = map(&[("blur", num(8.0)), ("saturate", num(1.4)), ("hueRotate", num(-0.5))]);
  assert_eq!(apply("view", "backdropFilter", good), Ok(Damage::Compose));
  assert_eq!(apply("view", "backdropFilter", PropValue::Null), Ok(Damage::Compose));
  // Amounts cannot be negative; hueRotate is an angle and can.
  let err = apply("view", "backdropFilter", map(&[("saturate", num(-1.0))])).unwrap_err();
  assert!(err.contains("saturate"), "{err}");
  let err = apply("view", "backdropFilter", map(&[("sharpen", num(1.0))])).unwrap_err();
  assert!(err.contains("'sharpen'"), "{err}");
  let err = apply("rect", "backdropFilter", map(&[("blur", num(4.0))])).unwrap_err();
  assert!(err.starts_with("Unknown property"), "{err}");
  // There is no subtree filter: a view's `filter` is not a property.
  let err = apply("view", "filter", map(&[("blur", num(4.0))])).unwrap_err();
  assert!(err.starts_with("Unknown property"), "{err}");
}

// The node transition entry (flux:spatial setTransition): the element
// vocabulary minus stagger, with the endpoints as lane arrays or endpoint
// objects merged by the same rule as the element decoder's.

fn lanes(v: &[f64]) -> PropValue {
  PropValue::List(v.iter().map(|&x| num(x)).collect())
}

#[test]
fn node_entry_takes_delay_and_bare_endpoints_on_the_entry_motion() {
  let entry = map(&[
    ("duration", num(300.0)),
    ("delay", num(50.0)),
    ("from", lanes(&[0.0, 0.0, 0.0])),
    ("exit", lanes(&[1.0, 2.0, 3.0])),
  ]);
  let d = decode_node_entry("transition.position", &entry, LaneRule::Exactly(3)).expect("decodes");
  assert!(matches!(d.motion.spec, TransitionSpec::Spring { .. }));
  assert_eq!(d.motion.delay_ms, 50.0);
  let (from, from_motion) = d.from.expect("from");
  assert_eq!(from, vec![0.0, 0.0, 0.0]);
  assert_eq!(from_motion.delay_ms, 50.0, "a bare endpoint carries the entry's delay");
  let (exit, _) = d.exit.expect("exit");
  assert_eq!(exit, vec![1.0, 2.0, 3.0]);
}

#[test]
fn node_endpoint_object_owns_its_direction() {
  let entry = map(&[
    ("duration", num(300.0)),
    ("curve", text("ease-out")),
    (
      "exit",
      map(&[
        ("value", lanes(&[0.0, 0.0, 0.0])),
        ("curve", text("ease-in")),
        ("duration", num(150.0)),
        ("delay", num(100.0)),
      ]),
    ),
  ]);
  let d = decode_node_entry("transition.scale", &entry, LaneRule::Exactly(3)).expect("decodes");
  assert!(
    matches!(d.motion.spec, TransitionSpec::Tween { duration_ms, curve } if duration_ms == 300.0 && curve.name() == Some("ease-out"))
  );
  let (_, exit) = d.exit.expect("exit");
  assert!(
    matches!(exit.spec, TransitionSpec::Tween { duration_ms, curve } if duration_ms == 150.0 && curve.name() == Some("ease-in"))
  );
  assert_eq!(exit.delay_ms, 100.0);
  // Naming a curve on a spring entry decides the kind outright.
  let entry = map(&[
    ("duration", num(300.0)),
    ("bounce", num(0.3)),
    ("exit", map(&[("value", lanes(&[0.0, 0.0, 0.0])), ("curve", text("ease-in"))])),
  ]);
  let d = decode_node_entry("transition.scale", &entry, LaneRule::Exactly(3)).expect("decodes");
  let (_, exit) = d.exit.expect("exit");
  assert!(
    matches!(exit.spec, TransitionSpec::Tween { duration_ms, .. } if duration_ms == 300.0),
    "a tween of the entry's duration"
  );
}

#[test]
fn node_entry_rejects_wrong_lanes_and_endpoints_on_all() {
  let short = map(&[("duration", num(300.0)), ("from", lanes(&[0.0, 0.0]))]);
  let err = decode_node_entry("transition.position", &short, LaneRule::Exactly(3)).unwrap_err();
  assert!(err.contains("array of 3 numbers"), "{err}");
  let quat = map(&[("duration", num(300.0)), ("exit", map(&[("value", lanes(&[0.0, 0.0, 0.0]))]))]);
  let err = decode_node_entry("transition.rotation", &quat, LaneRule::Exactly(4)).unwrap_err();
  assert!(err.contains("array of 4 numbers"), "{err}");
  let on_all = map(&[("duration", num(300.0)), ("exit", lanes(&[0.0, 0.0, 0.0]))]);
  let err = decode_node_entry("transition.all", &on_all, LaneRule::Forbidden).unwrap_err();
  assert!(err.contains("name the component"), "{err}");
  // The weights entry takes any positive lane count (one per target).
  let two = map(&[("duration", num(300.0)), ("from", lanes(&[0.0, 0.0])), ("exit", lanes(&[1.0, 0.5, 0.25]))]);
  let d = decode_node_entry("transition.weights", &two, LaneRule::Any).expect("decodes");
  assert_eq!(d.from.expect("from").0, vec![0.0, 0.0]);
  assert_eq!(d.exit.expect("exit").0, vec![1.0, 0.5, 0.25]);
  let empty = map(&[("duration", num(300.0)), ("from", lanes(&[]))]);
  let err = decode_node_entry("transition.weights", &empty, LaneRule::Any).unwrap_err();
  assert!(err.contains("non-empty array"), "{err}");
  let shorthand = text("300ms ease-out 100ms");
  let d = decode_node_entry("transition.all", &shorthand, LaneRule::Forbidden).expect("shorthand with delay");
  assert_eq!(d.motion.delay_ms, 100.0);
}

#[test]
fn stagger_is_a_positive_number_of_ms_on_either_tree() {
  assert_eq!(decode_stagger(&num(40.0)), Ok(40.0));
  assert!(decode_stagger(&num(0.0)).unwrap_err().contains("positive"));
  assert!(decode_stagger(&text("40ms")).unwrap_err().contains("number of ms"));
}

// A texture's `radius` decodes like a rect's (a number rounds all four
// corners, null clears) and reads back, so a rounded image draw is one
// property away from a plain texture draw.
#[test]
fn texture_radius_applies_and_reads_back() {
  let mut el = Element::from_kind("texture").expect("known kind");
  apply_el(&mut el, "radius", num(12.0)).expect("radius applies");
  let alloy::rendertree::ElementKind::Texture(tex) = &el.kind else {
    panic!("texture kind");
  };
  assert_eq!(tex.radius, Some([12.0; 4]));
  apply_el(&mut el, "radius", PropValue::Null).expect("null clears");
  let alloy::rendertree::ElementKind::Texture(tex) = &el.kind else {
    panic!("texture kind");
  };
  assert_eq!(tex.radius, None);
}

fn size(width: PropValue, height: PropValue) -> PropValue {
  map(&[("width", width), ("height", height)])
}

// The root window element; from_kind does not build one (the tree creates
// it as the root), so build it the way the tree does.
fn window() -> Element {
  Window::default().with_layout()
}

fn apply_window(name: &str, value: PropValue) -> Result<Damage, String> {
  apply_el(&mut window(), name, value)
}

#[test]
fn window_size_declares_and_reads_back() {
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let mut el = window();
  let (result, rx) = apply_el_cmds(&mut el, "size", size(num(900.0), num(600.0)));
  assert_eq!(result, Ok(Damage::None));
  assert!(matches!(rx.try_recv(), Ok(AlloyCommand::DeclareSize(Some((900, 600))))));
  assert!(read_jsx(&el)
    .iter()
    .any(|(n, v)| *n == "size" && matches!(v, ReadValue::Nums(pair) if pair == &vec![900.0, 600.0])));
}

#[test]
fn window_size_null_clears_the_declaration() {
  use crate::alloy_plugins::properties::read_jsx;
  let mut el = window();
  apply_el(&mut el, "size", size(num(900.0), num(600.0))).expect("size applies");
  let (result, rx) = apply_el_cmds(&mut el, "size", PropValue::Null);
  assert_eq!(result, Ok(Damage::None));
  assert!(matches!(rx.try_recv(), Ok(AlloyCommand::DeclareSize(None))));
  assert!(!read_jsx(&el).iter().any(|(n, _)| *n == "size"), "a cleared size emits nothing");
}

#[test]
fn window_size_rejects_a_bad_field_naming_it() {
  let bad = [num(900.5), num(0.0), num(-1.0), num(f64::INFINITY), num(f64::NAN), text("wide")];
  for value in bad {
    let err = apply_window("size", size(value.clone(), num(600.0))).unwrap_err();
    assert!(err.starts_with("size.width must be a positive whole number"), "{err}");
    let err = apply_window("size", size(num(900.0), value.clone())).unwrap_err();
    assert!(err.starts_with("size.height must be a positive whole number"), "{err}");
  }
  let err = apply_window("size", size(num(900.0), text("tall"))).unwrap_err();
  assert!(err.ends_with("got \"tall\""), "{err}");
}

#[test]
fn window_size_rejects_a_missing_field_and_a_non_map() {
  let err = apply_window("size", map(&[("width", num(900.0))])).unwrap_err();
  assert!(err.starts_with("size.height must be"), "{err}");
  let err = apply_window("size", map(&[("height", num(600.0))])).unwrap_err();
  assert!(err.starts_with("size.width must be"), "{err}");
  let err = apply_window("size", PropValue::List(vec![num(900.0), num(600.0)])).unwrap_err();
  assert_eq!(err, "size must be { width, height } or null, got a list of 2");
}

#[test]
fn font_size_must_be_non_negative() {
  // 0 draws nothing (as CSS font-size: 0); a negative or non-finite size
  // throws, on the paragraph and on a span (measureText/prepareText decode
  // through the same).
  for kind in ["text", "span"] {
    for bad in [-4.0, f64::NAN, f64::INFINITY] {
      let err = apply(kind, "fontSize", num(bad)).expect_err("a bad size throws");
      assert_eq!(err, format!("fontSize must be a non-negative number, got {bad}"), "{kind}");
    }
    assert!(apply(kind, "fontSize", num(0.0)).is_ok(), "{kind}");
    assert!(apply(kind, "fontSize", num(12.0)).is_ok(), "{kind}");
    assert!(apply(kind, "fontSize", PropValue::Null).is_ok(), "{kind}");
  }
}

#[test]
fn scale_is_its_own_field() {
  // `scale` multiplies the axes at compose time; it no longer writes them.
  let mut el = Element::from_kind("view").expect("known kind");
  apply_el(&mut el, "scale", num(2.0)).expect("scale applies");
  apply_el(&mut el, "scaleX", num(-1.0)).expect("scaleX applies");
  let ElementKind::View(v) = &el.kind else { panic!("view kind") };
  assert_eq!((v.scale, v.scale_x, v.scale_y), (Some(2.0), Some(-1.0), None));
}

#[test]
fn transform_takes_six_finite_numbers() {
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let six = |v: [f64; 6]| PropValue::List(v.iter().map(|n| num(*n)).collect());
  let mut el = Element::from_kind("view").expect("known kind");
  assert_eq!(apply_el(&mut el, "transform", six([1.0, 2.0, 3.0, 4.0, 5.0, 6.0])), Ok(Damage::Compose));
  let ElementKind::View(v) = &el.kind else { panic!("view kind") };
  assert_eq!(v.transform, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
  // Reads back as set.
  assert!(read_jsx(&el)
    .iter()
    .any(|(n, v)| *n == "transform" && matches!(v, ReadValue::Nums(m) if *m == vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0])));
  // A d-view takes the same path.
  assert_eq!(apply("d-view", "transform", six([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])), Ok(Damage::Compose));
  // Rejections name the problem.
  let five = PropValue::List((0..5).map(|i| num(f64::from(i))).collect());
  let err = apply("view", "transform", five).expect_err("five entries");
  assert!(err.contains("exactly") && err.contains("5 entries"), "{err}");
  let err = apply("view", "transform", text("matrix(1,0,0,1,0,0)")).expect_err("a string");
  assert!(err.contains("list"), "{err}");
  let err = apply("view", "transform", six([1.0, 0.0, 0.0, 1.0, f64::NAN, 0.0])).expect_err("NaN");
  assert!(err.contains("finite"), "{err}");
  let err = apply("view", "transform", six([1.0, 0.0, 0.0, 1.0, f64::INFINITY, 0.0])).expect_err("inf");
  assert!(err.contains("finite"), "{err}");
  // Null clears to identity (unset).
  assert_eq!(apply_el(&mut el, "transform", PropValue::Null), Ok(Damage::Compose));
  let ElementKind::View(v) = &el.kind else { panic!("view kind") };
  assert_eq!(v.transform, None);
}

// `balanceMaxLines` on a text: a positive integer is the limit, Infinity
// none, null the default; anything else is refused with the rule's words
// (the binding throws it as a TypeError before this path).
#[test]
fn balance_max_lines_decodes_the_limit() {
  use alloy::rendertree::text::layout::BALANCE_MAX_LINES;
  let limit = |value: PropValue| {
    let mut el = Element::from_kind("text").expect("known kind");
    apply_el(&mut el, "balanceMaxLines", value).map(|_| match &el.kind {
      ElementKind::Text(t) => t.balance_max_lines,
      _ => unreachable!("a text"),
    })
  };
  assert_eq!(limit(num(9.0)), Ok(Some(9)));
  assert_eq!(limit(num(f64::INFINITY)), Ok(None));
  assert_eq!(limit(PropValue::Null), Ok(Some(BALANCE_MAX_LINES)));
  for refused in [0.0, -2.0, 2.5, f64::NAN, f64::NEG_INFINITY] {
    let err = limit(num(refused)).expect_err("refused");
    assert!(err.contains("positive integer, Infinity, or null"), "{err}");
  }
  assert!(limit(text("6")).is_err());
}

// `balanceMaxLines` is a text prop: on any other kind it is an unknown
// property, as every other text-only prop is there (core's renderer warns
// and goes on), whatever its value.
#[test]
fn balance_max_lines_on_a_view_is_unknown_like_other_text_props() {
  let err = apply("view", "balanceMaxLines", num(-1.0)).unwrap_err();
  assert!(err.starts_with("Unknown property"), "{err}");
  let other = apply("view", "textWrap", text("balance")).unwrap_err();
  assert!(other.starts_with("Unknown property"), "{other}");
}

// The anchor of the four detached box kinds: a finite number places the
// box, null resets, a non-finite number or a non-number throws, the layout
// forms refuse it as detached-only, and the tree record carries it.
#[test]
fn detached_box_kinds_take_the_anchor() {
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  for kind in ["d-rect", "d-oval", "d-texture", "d-shader"] {
    let mut el = Element::from_kind(kind).expect("known kind");
    for name in ["anchorX", "anchorY"] {
      assert_eq!(apply_el(&mut el, name, num(0.5)), Ok(Damage::Paint), "{kind} {name}");
      // A point outside the box is valid.
      assert_eq!(apply_el(&mut el, name, num(-1.5)), Ok(Damage::Paint), "{kind} {name}");
      let read = read_jsx(&el);
      assert!(
        read.iter().any(|(n, v)| *n == name && matches!(v, ReadValue::Num(x) if *x == -1.5)),
        "{kind} {name} reads back"
      );
      assert_eq!(apply_el(&mut el, name, PropValue::Null), Ok(Damage::Paint), "{kind} {name} resets");
      assert!(!read_jsx(&el).iter().any(|(n, _)| *n == name), "{kind} {name}: unset emits nothing");
      for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let err = apply_el(&mut el, name, num(bad)).unwrap_err();
        assert!(err.contains(name) && err.contains("finite"), "{kind} {name} {bad}: {err}");
      }
      let err = apply_el(&mut el, name, text("middle")).unwrap_err();
      assert!(err.contains("must be a number"), "{kind} {name}: {err}");
    }
  }
  for kind in ["rect", "oval", "texture", "shader"] {
    let err = apply(kind, "anchorX", num(0.5)).unwrap_err();
    assert!(err.starts_with("Detached-only"), "{kind}: {err}");
  }
}

// Text's placement keyword is `anchorX`; the old `anchor` is unknown.
#[test]
fn d_text_places_x_with_anchor_x() {
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let mut el = Element::from_kind("d-text").expect("known kind");
  assert!(apply_el(&mut el, "anchorX", text("middle")).is_ok());
  assert!(read_jsx(&el).iter().any(|(n, v)| *n == "anchorX" && matches!(v, ReadValue::Str(s) if s == "middle")));
  let err = apply_el(&mut el, "anchorX", text("center")).unwrap_err();
  assert!(err.contains("\"center\"") && err.contains("start, middle or end"), "{err}");
  let err = apply_el(&mut el, "anchor", text("middle")).unwrap_err();
  assert!(err.starts_with("Unknown property"), "{err}");
  let err = apply("text", "anchorX", text("middle")).unwrap_err();
  assert!(err.starts_with("Detached-only"), "{err}");
}

// Every blend mode a text takes, and the seven that clear a text's box.
const TEXT_BLEND_MODES: usize = 22;
const CLEARING_BLEND_MODES: [&str; 7] =
  ["clear", "source", "source-in", "source-out", "destination-in", "destination-atop", "modulate"];

// The paint props go to the kinds that draw them, and to no other: a name
// with no effect is an unknown one, which core warns of, and says what to
// write instead.
#[test]
fn a_paint_prop_a_kind_does_not_draw_is_unknown() {
  let written = |name: &str| match name {
    "color" => num(f64::from(0xff00_00ff_u32)),
    "blendMode" => text("plus"),
    "drawStyle" => text("stroke"),
    "strokeCap" | "strokeJoin" => text("round"),
    _ => num(2.0),
  };
  let (stroke, joins) = (["drawStyle", "strokeWidth", "strokeCap"], ["strokeJoin", "strokeMiter"]);
  for form in ["", "d-"] {
    let kind = |name: &str| format!("{form}{name}");
    for shape in ["rect", "oval", "line", "path"] {
      for name in ["color", "blendMode"].iter().chain(&stroke) {
        assert_eq!(apply(&kind(shape), name, written(name)), Ok(Damage::Paint), "{form}{shape} {name}");
      }
    }
    for name in joins {
      for shape in ["line", "path"] {
        assert_eq!(apply(&kind(shape), name, written(name)), Ok(Damage::Paint), "{form}{shape} {name}");
      }
      for shape in ["rect", "oval"] {
        let err = apply(&kind(shape), name, written(name)).unwrap_err();
        assert!(err.starts_with(&format!("Unknown property '{name}'")) && err.contains("stroke joins"), "{err}");
      }
    }
    for name in stroke.iter().chain(&joins) {
      let err = apply(&kind("text"), name, written(name)).unwrap_err();
      assert!(err.starts_with(&format!("Unknown property '{name}'")) && err.contains("`outline`"), "{err}");
    }
    for name in ["color"].iter().chain(&stroke).chain(&joins) {
      let err = apply(&kind("texture"), name, written(name)).unwrap_err();
      assert!(err.starts_with(&format!("Unknown property '{name}'")) && err.contains("`opacity`"), "{err}");
    }
  }
}

#[test]
fn a_text_takes_an_outline() {
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let mut el = Element::from_kind("text").expect("known kind");
  let outline = |el: &Element| match &el.kind {
    ElementKind::Text(text) => text.outline.map(|o| (o.color.red, o.color.alpha, o.width)),
    _ => panic!("a text element"),
  };
  let (red, line) = (num(f64::from(0xff00_00ff_u32)), "outline");
  let value = map(&[("color", red.clone()), ("width", num(1.5))]);
  assert_eq!(apply_el(&mut el, line, value), Ok(Damage::Paint));
  assert_eq!(outline(&el), Some((1.0, 1.0, 1.5)));
  assert!(read_jsx(&el).iter().any(|(name, v)| *name == line && *v == ReadValue::Str("1.5 #ff0000ff".into())));
  // A width of 0 is a value like another: it draws none.
  assert_eq!(apply_el(&mut el, line, map(&[("color", text("red")), ("width", num(0.0))])), Ok(Damage::Paint));
  assert_eq!(outline(&el), Some((1.0, 1.0, 0.0)));
  assert_eq!(apply_el(&mut el, line, PropValue::Null), Ok(Damage::Paint));
  assert_eq!(outline(&el), None);

  let refused = [
    (map(&[("width", num(1.0))]), "outline.color is required"),
    (map(&[("color", red.clone())]), "outline.width is required"),
    (map(&[("color", red.clone()), ("width", num(-1.0))]), "outline.width must be finite and non-negative, got -1"),
    (map(&[("color", red.clone()), ("width", num(f64::NAN))]), "outline.width must be finite and non-negative"),
    (map(&[("color", red.clone()), ("width", num(f64::INFINITY))]), "outline.width must be finite and non-negative"),
    (map(&[("color", red.clone()), ("width", text("2px"))]), "outline.width must be a number"),
    (map(&[("color", red), ("width", num(1.0)), ("blur", num(1.0))]), "Unknown outline key 'blur'"),
    (num(2.0), "outline must be an object"),
  ];
  for (value, want) in refused {
    let err = apply_el(&mut el, line, value).unwrap_err();
    assert!(err.starts_with(want), "{err}");
  }
  assert_eq!(outline(&el), None, "a refused outline changes nothing");
  assert!(apply("span", line, PropValue::Null).unwrap_err().starts_with("Unknown property 'outline'"));
}

#[test]
fn a_text_blends_by_the_modes_that_keep_what_is_beneath_its_box() {
  let modes = [
    "destination",
    "source-over",
    "destination-over",
    "destination-out",
    "source-atop",
    "xor",
    "plus",
    "screen",
    "overlay",
    "darken",
    "lighten",
    "color-dodge",
    "color-burn",
    "hard-light",
    "soft-light",
    "difference",
    "exclusion",
    "multiply",
    "hue",
    "saturation",
    "color",
    "luminosity",
  ];
  assert_eq!(modes.len(), TEXT_BLEND_MODES);
  for mode in modes {
    assert_eq!(apply("text", "blendMode", text(mode)), Ok(Damage::Paint), "{mode}");
  }
  assert_eq!(apply("text", "blendMode", PropValue::Null), Ok(Damage::Paint));
  for mode in CLEARING_BLEND_MODES {
    let err = apply("text", "blendMode", text(mode)).unwrap_err();
    // Not an unknown property: a bad value, which core rethrows.
    assert!(err.starts_with(&format!("blendMode \"{mode}\"")) && err.contains("destination-out"), "{err}");
    assert_eq!(apply("rect", "blendMode", text(mode)), Ok(Damage::Paint), "a shape's box is its shape");
  }
}

#[test]
fn a_texture_takes_an_opacity_and_a_blend_mode() {
  use crate::alloy_plugins::properties::{read_jsx, ReadValue};
  let mut el = Element::from_kind("texture").expect("known kind");
  assert_eq!(apply_el(&mut el, "opacity", num(0.25)), Ok(Damage::Paint));
  assert_eq!(apply_el(&mut el, "blendMode", text("plus")), Ok(Damage::Paint));
  let read = read_jsx(&el);
  assert!(read.contains(&("opacity", ReadValue::Num(0.25))), "{read:?}");
  assert!(read.contains(&("blendMode", ReadValue::Str("plus".into()))), "{read:?}");
  let animated = |el: &Element| match el.anim_value(AnimProp::Opacity) {
    Some(AnimValue::Scalar(v)) => v,
    _ => panic!("an opacity animates"),
  };
  assert_eq!(animated(&el), 0.25);
  assert_eq!(el.set_anim_value(AnimProp::Opacity, AnimValue::Scalar(0.5)), Damage::Paint);
  assert_eq!(animated(&el), 0.5);
  for name in ["opacity", "blendMode"] {
    assert_eq!(apply_el(&mut el, name, PropValue::Null), Ok(Damage::Paint));
  }
  assert!(read_jsx(&el).iter().all(|(name, _)| !matches!(*name, "opacity" | "blendMode")));
}

#[test]
fn a_stroke_width_animates_on_a_shape_only() {
  for (kind, animates) in [("rect", true), ("oval", true), ("line", true), ("path", true), ("text", false)] {
    let mut el = Element::from_kind(kind).expect("known kind");
    assert_eq!(el.anim_value(AnimProp::StrokeWidth).is_some(), animates, "{kind}");
    let written = el.set_anim_value(AnimProp::StrokeWidth, AnimValue::Scalar(3.0));
    assert_eq!(written == Damage::Paint, animates, "{kind}");
  }
}

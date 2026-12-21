// plugins/js_source.rs: a per-engine source is compiled by build.rs with the
// runtime's engine, loaded under its file name, its factory gets the deps,
// and every failure is an error, never a panic.

use rquickjs::{CatchResultExt, Context, Ctx, Function, Object, Runtime};

use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};

fn with_ctx(f: impl FnOnce(&Ctx<'_>)) {
  let rt = Runtime::new().expect("js runtime");
  let context = Context::full(&rt).expect("js context");
  context.with(|ctx| f(&ctx));
}

/// src/tests/js/probe.js, compiled by build.rs.
const PROBE: JsSource = include_source!("probe");

/// The probe's source, for the lines its frames cite.
const PROBE_TEXT: &str = include_str!("js/probe.js");

/// `source` compiled to a module `flux:<name>` as build.rs compiles one, for
/// the shapes a build would refuse to embed. The bytes live as long as the
/// test process: a `JsSource` holds static bytecode.
fn compiled(name: &'static str, source: &str) -> JsSource {
  let rt = Runtime::new().expect("js runtime");
  let context = Context::full(&rt).expect("js context");
  let bytes = context.with(|ctx| {
    crate::bytecode::compile(&ctx, &format!("flux:{name}"), source).catch(&ctx).expect("compile the source")
  });
  // SAFETY: the bytes are a module in flux's bytecode format, written by
  // this crate's engine.
  unsafe { JsSource::new(name, Box::leak(bytes.into_boxed_slice())) }
}

/// The 1-based line of the first line of `text` that holds `needle`.
fn line_of(text: &str, needle: &str) -> usize {
  text.lines().position(|line| line.contains(needle)).expect("the needle is in the text") + 1
}

#[test]
fn the_build_compiles_with_the_runtime_engine() {
  let built = include_str!(concat!(env!("OUT_DIR"), "/js_source/engine_fingerprint"));
  let runtime = crate::engine_fingerprint().expect("the runtime's fingerprint");
  assert_eq!(built, runtime, "build.rs's rquickjs writes the runtime's bytecode format");
}

#[test]
fn a_frame_inside_a_source_cites_its_file_and_line() {
  with_ctx(|ctx| {
    crate::standards_plugins::webidl::init_webidl(ctx);
    let webidl = crate::standards_plugins::webidl::exports(ctx).catch(ctx).expect("the webidl exports");
    let required: Function = webidl.get("required").expect("the required check");
    let thrown = required.call::<_, ()>((0, 1, "probe")).catch(ctx).expect_err("too few arguments");
    let stack = match thrown {
      rquickjs::CaughtError::Exception(exception) => exception.stack().expect("the exception's stack"),
      other => panic!("a TypeError, not {other}"),
    };
    let source = include_str!("../standards_plugins/webidl.js");
    let line = line_of(source, "required, but only");
    assert!(stack.contains(&format!("(flux:webidl:{line}:")), "a frame cites flux:webidl:{line}: {stack}");
  });
}

#[test]
fn a_class_keeps_its_source_text() {
  with_ctx(|ctx| {
    let deps = Object::new(ctx.clone()).expect("deps");
    deps.set("base", 1).expect("deps base");
    let exports = js_source::build(ctx, &PROBE, (deps,)).catch(ctx).expect("build the probe");
    js_source::install_globals(ctx, &exports, &["Plus"]).catch(ctx).expect("install Plus");
    let text: String = ctx.eval("Function.prototype.toString.call(Plus)").catch(ctx).expect("the class's text");
    assert!(text.starts_with("class Plus {"), "{text}");
  });
}

#[test]
fn the_factory_gets_its_deps_and_frames_cite_the_file_name() {
  with_ctx(|ctx| {
    let deps = Object::new(ctx.clone()).expect("deps");
    deps.set("base", 41).expect("deps base");
    let exports = js_source::build(ctx, &PROBE, (deps,)).catch(ctx).expect("build the probe");
    js_source::install_globals(ctx, &exports, &["Plus"]).catch(ctx).expect("install Plus");
    let value: i32 = ctx.eval("new Plus().value()").expect("call Plus");
    assert_eq!(value, 42);
    let stack: String = exports.get::<_, Function>("stack").expect("stack export").call(()).expect("stack");
    let line = line_of(PROBE_TEXT, "new Error");
    assert!(stack.contains(&format!("(flux:probe:{line}:")), "a frame cites flux:probe:{line}: {stack}");
    let internals = js_source::internals(ctx, &exports).catch(ctx).expect("internals");
    let seen: i32 = internals.get::<_, Function>("seen").expect("seen").call(()).expect("call seen");
    assert_eq!(seen, 41);
  });
}

#[test]
fn a_global_is_defined_as_an_interface_object() {
  with_ctx(|ctx| {
    let deps = Object::new(ctx.clone()).expect("deps");
    deps.set("base", 1).expect("deps base");
    let exports = js_source::build(ctx, &PROBE, (deps,)).catch(ctx).expect("build the probe");
    js_source::install_globals(ctx, &exports, &["Plus"]).catch(ctx).expect("install Plus");
    let shape: String = ctx
      .eval(
        "let d = Object.getOwnPropertyDescriptor(globalThis, 'Plus'); \
         `${d.enumerable} ${d.writable} ${d.configurable} ${Object.keys(globalThis).includes('Plus')}`",
      )
      .catch(ctx)
      .expect("read the descriptor");
    assert_eq!(shape, "false true true false", "enumerable, writable, configurable, listed");
    let replaced: i32 = ctx.eval("Plus = 7; Plus").catch(ctx).expect("replace the global");
    assert_eq!(replaced, 7, "an app can replace it");
    let deleted: bool = ctx.eval("delete globalThis.Plus").catch(ctx).expect("delete the global");
    assert!(deleted, "an app can delete it");
  });
}

#[test]
fn every_failure_is_an_error() {
  with_ctx(|ctx| {
    let not_a_factory = compiled("broken", "export default 42");
    assert!(js_source::build(ctx, &not_a_factory, ()).catch(ctx).is_err(), "a source that is no function");
    let throws = compiled("broken", "export default () => { throw new Error('no') }");
    assert!(js_source::build(ctx, &throws, ()).catch(ctx).is_err(), "a factory that throws");
    let no_object = compiled("broken", "export default () => 1");
    assert!(js_source::build(ctx, &no_object, ()).catch(ctx).is_err(), "a result that is no object");
    let no_default = compiled("broken", "export let factory = () => ({})");
    assert!(js_source::build(ctx, &no_default, ()).catch(ctx).is_err(), "a module without a default export");

    let empty = compiled("empty", "export default () => ({})");
    let exports = js_source::build(ctx, &empty, ()).catch(ctx).expect("build the empty source");
    let missing = js_source::install_globals(ctx, &exports, &["Missing"]).catch(ctx);
    assert!(missing.is_err(), "a name the exports do not hold");
    assert!(js_source::internals(ctx, &exports).catch(ctx).is_err(), "no internals");
    let defined: bool = ctx.eval("'Missing' in globalThis").expect("read the global");
    assert!(!defined, "no undefined global is installed");
  });
}

/// The tag the probe's exports are stored under.
struct ProbeSource;

impl SourceTag for ProbeSource {
  const SOURCE: JsSource = PROBE;
}

#[test]
fn a_syntax_error_fails_the_compile() {
  with_ctx(|ctx| {
    let compiled = crate::bytecode::compile(ctx, "flux:broken", "export default () => ({").catch(ctx);
    assert!(compiled.is_err(), "build.rs stops the build on it");
  });
}

#[test]
fn stored_internals_are_called_by_their_tag() {
  with_ctx(|ctx| {
    let unbuilt = js_source::call::<ProbeSource, i32>(ctx, "seen", ()).catch(ctx);
    let message = unbuilt.expect_err("a context without the source").to_string();
    assert!(message.contains("flux:probe: not initialized"), "{message}");
    let deps = Object::new(ctx.clone()).expect("deps");
    deps.set("base", 9).expect("deps base");
    let exports = js_source::build(ctx, &PROBE, (deps,)).catch(ctx).expect("build the probe");
    js_source::store_internals::<ProbeSource>(ctx, &exports).catch(ctx).expect("store the internals");
    let seen: i32 = js_source::call::<ProbeSource, i32>(ctx, "seen", ()).catch(ctx).expect("call seen");
    assert_eq!(seen, 9);
    let stored = js_source::exports::<ProbeSource>(ctx).catch(ctx).expect("the stored exports");
    assert!(stored.get::<_, Function>("stack").is_ok(), "the exports themselves are kept");

    let empty = compiled("empty", "export default () => ({})");
    let exports = js_source::build(ctx, &empty, ()).catch(ctx).expect("build the empty source");
    assert!(js_source::store_internals::<ProbeSource>(ctx, &exports).catch(ctx).is_err(), "no internals");
  });
}

#[test]
fn an_operation_is_enumerable_and_an_interface_object_is_not() {
  with_ctx(|ctx| {
    let deps = Object::new(ctx.clone()).expect("deps");
    deps.set("base", 1).expect("deps base");
    let exports = js_source::build(ctx, &PROBE, (deps,)).catch(ctx).expect("build the probe");
    js_source::install_operations(ctx, &exports, &["stack"]).catch(ctx).expect("install stack");
    js_source::install_globals(ctx, &exports, &["Plus"]).catch(ctx).expect("install Plus");
    let keys: Vec<String> = ctx.eval("Object.keys(globalThis)").catch(ctx).expect("the global's keys");
    assert!(keys.iter().any(|key| key == "stack"), "an operation is enumerable: {keys:?}");
    assert!(!keys.iter().any(|key| key == "Plus"), "an interface object is not: {keys:?}");
  });
}

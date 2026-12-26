use rquickjs::function::Constructor;
use rquickjs::object::Property;
use rquickjs::{Array, Ctx, Exception, Function, IntoJs, JsLifetime, Object, Persistent, Value};

/// An error of a native operation that knows how JS sees it.
pub trait ThrowJs {
  /// Throws it: the error to return to the engine.
  fn throw(self, ctx: &Ctx<'_>) -> rquickjs::Error;
}

/// A message is a plain `Error`, without an "IO Error:" prefix.
impl ThrowJs for String {
  fn throw(self, ctx: &Ctx<'_>) -> rquickjs::Error {
    Exception::throw_message(ctx, &self)
  }
}

/// Wraps a fallible async result so its error becomes the JS error that `E`
/// makes of it (`ThrowJs`), a clean `Error` for a message. The conversion
/// happens in `into_js`, which runs on the JS thread with `ctx` in hand; that
/// lets `Promised` futures report errors without capturing `Ctx` (the future's
/// lifetime forbids holding one across an await).
pub struct JsResult<T, E = String>(pub Result<T, E>);

impl<'js, T: IntoJs<'js>, E: ThrowJs> IntoJs<'js> for JsResult<T, E> {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    match self.0 {
      Ok(value) => value.into_js(ctx),
      Err(error) => Err(error.throw(ctx)),
    }
  }
}

/// `JsResult` whose error is a `TypeError`: for a standard whose contract
/// names that class for its failures (the compression streams' corrupt,
/// cut-short and trailing-data errors).
pub struct JsTypeResult<T>(pub Result<T, String>);

impl<'js, T: IntoJs<'js>> IntoJs<'js> for JsTypeResult<T> {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    match self.0 {
      Ok(value) => value.into_js(ctx),
      Err(message) => Err(Exception::throw_type(ctx, &message)),
    }
  }
}

/// The engine's `DOMException` constructor, captured at context setup before
/// any app code runs, so a replaced global does not change what the runtime
/// throws.
#[derive(Clone, JsLifetime)]
struct DomExceptionCtor(#[qjs(skip_trace)] Persistent<Constructor<'static>>);

/// Capture the engine's `DOMException` (context setup, before app code).
pub(crate) fn store_dom_exception(ctx: &Ctx<'_>) {
  let ctor: Constructor = ctx.globals().get("DOMException").expect("the engine has DOMException");
  ctx.store_userdata(DomExceptionCtor(Persistent::save(ctx, ctor))).expect("store the DOMException constructor");
}

/// The members of a stack frame (the `CallSite` objects the engine hands to
/// `Error.prepareStackTrace`) that would give app code a function of the
/// frame; they answer `undefined`, V8's answer for strict code. The engine's
/// frames have no `getThis` (nor any other member that yields a function or
/// a receiver), so there is no receiver to hide.
const CALL_SITE_HIDDEN: [&str; 1] = ["getFunction"];

/// `Error.prepareStackTrace` that answers the frames themselves.
fn frames_of<'js>(_error: Value<'js>, sites: Value<'js>) -> Value<'js> {
  sites
}

/// Make every stack frame of the context answer `undefined` for
/// `getFunction()` (context setup, before app code). The engine's own
/// `getFunction` hands a frame's function to `Error.prepareStackTrace`, so a
/// frame inside a per-engine source would give app code the source's
/// private functions (a brand check's caller, an internal accessor). The
/// member is redefined on the frames' shared prototype, read-only and not
/// configurable; the file, line, column and function name stay as the
/// engine gives them.
pub(crate) fn seal_call_sites(ctx: &Ctx<'_>) {
  let error: Object = ctx.globals().get("Error").expect("the engine has Error");
  let capture = Function::new(ctx.clone(), frames_of).expect("a frame capture");
  error.set("prepareStackTrace", capture).expect("set the frame capture");
  // A frame of script: a stack the engine builds in script has one.
  let sites: Array = ctx.eval("new Error().stack").expect("the stack frames of a script");
  error.set("prepareStackTrace", Value::new_undefined(ctx.clone())).expect("reset Error.prepareStackTrace");
  let site: Object = sites.get(0).expect("a stack frame");
  let prototype = site.get_prototype().expect("a stack frame has a prototype");
  for name in CALL_SITE_HIDDEN {
    let hidden =
      Function::new(ctx.clone(), || rquickjs::Undefined).and_then(|f| f.with_name(name)).expect("a frame member");
    // Removed first: a new property's attributes are all off (read-only,
    // not configurable, not enumerable, as the engine's members are not),
    // where a redefinition would keep the old ones.
    prototype.remove(name).expect("remove a frame member");
    prototype.prop(name, Property::from(hidden)).expect("define a frame member");
  }
}

/// The ECMAScript error constructors, by name: the native errors and their
/// base (ECMA-262 20.5), and `AggregateError`.
const ERROR_CONSTRUCTORS: [&str; 8] =
  ["Error", "TypeError", "RangeError", "SyntaxError", "ReferenceError", "EvalError", "URIError", "AggregateError"];

/// The engine's ECMAScript error constructors (`ERROR_CONSTRUCTORS`),
/// captured at context setup like `DomExceptionCtor`.
#[derive(JsLifetime)]
struct ErrorConstructors(#[qjs(skip_trace)] Vec<(&'static str, Persistent<Constructor<'static>>)>);

/// Capture the engine's ECMAScript error constructors (context setup,
/// before app code).
pub(crate) fn store_error_constructors(ctx: &Ctx<'_>) {
  let globals = ctx.globals();
  let constructors = ERROR_CONSTRUCTORS
    .iter()
    .map(|name| {
      let ctor: Constructor = globals.get(*name).expect("the engine has the ECMAScript errors");
      (*name, Persistent::save(ctx, ctor))
    })
    .collect();
  ctx.store_userdata(ErrorConstructors(constructors)).expect("store the error constructors");
}

/// The engine's ECMAScript error constructor named `name`, as captured at
/// setup; `None` for any other name (and in a context set up without
/// them), so a name that comes from outside never reaches a global.
pub(crate) fn error_constructor<'js>(ctx: &Ctx<'js>, name: &str) -> Option<Constructor<'js>> {
  let ctor = ctx.userdata::<ErrorConstructors>()?.0.iter().find(|(known, _)| *known == name)?.1.clone();
  ctor.restore(ctx).ok()
}

/// A `DOMException` named `name` (Web IDL's error names: "AbortError",
/// "NotSupportedError", "InvalidStateError", ...), for a failure a standard
/// names one for: `e.name` and `e instanceof DOMException` both hold, and
/// it is an `Error`.
pub(crate) fn dom_exception<'js>(ctx: &Ctx<'js>, name: &str, message: &str) -> rquickjs::Result<Value<'js>> {
  dom_exception_constructor(ctx)?.construct((message, name))
}

/// Throw a `DOMException` named `name` (`dom_exception`): the error to
/// return. A context set up without the class throws that failure instead.
pub(crate) fn throw_dom_exception(ctx: &Ctx<'_>, name: &str, message: &str) -> rquickjs::Error {
  match dom_exception(ctx, name, message) {
    Ok(exception) => ctx.throw(exception),
    Err(error) => error,
  }
}

/// The engine's `DOMException` constructor as captured at context setup, for
/// a JS source that throws one (its deps).
pub(crate) fn dom_exception_constructor<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Constructor<'js>> {
  let Some(ctor) = ctx.userdata::<DomExceptionCtor>().map(|stored| stored.0.clone()) else {
    return Err(Exception::throw_message(ctx, "DOMException: the context was set up without it"));
  };
  ctor.restore(ctx)
}

/// Whether `value` is a `DOMException` (the engine's class, as captured at
/// setup): an error by its prototype, not by its engine class, so
/// `as_exception` does not see it. A check that throws (a Proxy whose
/// `getPrototypeOf` throws) answers false and leaves no exception pending.
pub(crate) fn is_dom_exception<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> bool {
  match (value.as_object(), dom_exception_constructor(ctx)) {
    (Some(object), Ok(ctor)) => {
      // rquickjs reads the engine's -1 (an exception) as true.
      let instance = object.is_instance_of(&ctor);
      if ctx.has_exception() {
        let _ = ctx.catch();
        return false;
      }
      instance
    }
    (_, Err(_)) => {
      let _ = ctx.catch();
      false
    }
    _ => false,
  }
}

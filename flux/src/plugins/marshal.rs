//! Shared marshalling helpers.
//!
//! Cross-cutting glue the plugins' async methods repeat. Per-API decoding (this
//! plugin's specific argument/result surface) stays in each plugin; only the
//! uniform value/async plumbing lives here: `with_in_flight` bridges a fallible
//! native future to a JS promise, and `iter_result` + `attach_async_iterator`
//! build the Rust-backed async-iterables (the byte-stream source behind a
//! `ReadableStream`, the net `Listener`, the p2p accept iterator). More (an `object_builder` HRTB coercion, an actor request/reply
//! bridge) land here as the plugins shrink.

use std::cell::Cell;
use std::future::Future;
use std::ptr::NonNull;
use std::rc::Rc;

use rquickjs::atom::PredefinedAtom;
use rquickjs::function::{FromParam, OnceFn, ParamRequirement, ParamsAccessor, This};
use rquickjs::object::Property;
use rquickjs::promise::Promised;
use rquickjs::{
  qjs, Array, ArrayBuffer, Coerced, Ctx, Exception, FromJs, Function, IntoJs, Object, Promise, TypedArray, Value,
};

use crate::pending::{Hold, PendingOps};
use crate::plugins::js_error::JsResult;

/// An optional argument: `opts: OptArg<Object>`, `code: OptArg<u16>`, ...
///
/// rquickjs `Opt<T>` only tolerates an ABSENT argument; an explicit
/// `undefined` is still converted into `T` and fails ("Error converting from
/// js 'undefined' into type ..."). Passing `undefined` for "not given" is
/// ordinary JS - wrappers forward their own optional parameter verbatim, and
/// the web platform reads `undefined` as "use the default" everywhere - so
/// binding params take `OptArg<T>` instead, which treats absent, `undefined`,
/// and `null` alike as `None`. Any other value must convert into `T`.
pub struct OptArg<T>(pub Option<T>);

impl<'js, T: FromJs<'js>> FromParam<'js> for OptArg<T> {
  fn param_requirement() -> ParamRequirement {
    ParamRequirement::optional()
  }

  fn from_param<'a>(params: &mut ParamsAccessor<'a, 'js>) -> rquickjs::Result<Self> {
    if params.is_empty() {
      return Ok(OptArg(None));
    }
    let ctx = params.ctx().clone();
    let value = params.arg();
    if value.is_undefined() || value.is_null() {
      return Ok(OptArg(None));
    }
    Ok(OptArg(Some(T::from_js(&ctx, value)?)))
  }
}

/// The first parameter of the constructor of the class `C` that Web IDL
/// makes callable with `new` only: called as a plain function (`Headers()`,
/// `Headers.call(Object)`) it is the standard's `TypeError`. A constructor
/// call passes `new.target` as the receiver: `C` itself or a subclass,
/// whose `prototype` has `C`'s prototype on its chain. Anything else (no
/// receiver, another constructor) is a plain call.
///
/// A known deviation: `Reflect.construct(Headers, [], Object)`, a
/// construction whose `new.target` is outside `C`'s line, throws as a plain
/// call does, where the standard constructs. rquickjs hands a native
/// constructor `new.target` as its `this`, so that construction reaches it
/// exactly as `Headers.call(Object)` does, and the two cannot be told
/// apart. The `.d.ts` files of the classes (fetch.d.ts, text.d.ts,
/// clipboard.d.ts) say so.
pub struct Constructing<C>(std::marker::PhantomData<C>);

impl<'js, C: rquickjs::class::JsClass<'js>> FromParam<'js> for Constructing<C> {
  fn param_requirement() -> ParamRequirement {
    ParamRequirement::any()
  }

  fn from_param<'a>(params: &mut ParamsAccessor<'a, 'js>) -> rquickjs::Result<Self> {
    let ctx = params.ctx().clone();
    // `new.target`'s `prototype`, read as the standard's construction reads
    // it: a getter that throws throws out of the call.
    let target_prototype = match params.this().as_function().filter(|f| f.is_constructor()) {
      Some(target) => target.get::<_, Value<'js>>(PredefinedAtom::Prototype)?.into_object(),
      None => None,
    };
    let class_prototype = rquickjs::Class::<C>::prototype(&ctx)?;
    let constructing = match (target_prototype, class_prototype) {
      (Some(target), Some(class)) => inherits_from(&target, &class),
      _ => false,
    };
    match constructing {
      true => Ok(Constructing(std::marker::PhantomData)),
      false => Err(Exception::throw_type(&ctx, &format!("{} must be called with new", C::NAME))),
    }
  }
}

/// `this` of a method or accessor of the native class `C`, after Web IDL's
/// brand check: an instance of `C` (a subclass's included), which a
/// prototype cannot fake. Any other `this` is the `TypeError`
/// "<C>.<member>: Illegal invocation", where rquickjs's own `&self`
/// conversion throws its conversion error. In place of `&self`: the method
/// borrows the instance (`borrow`) as `&self` would. The check is the class
/// check `&self` makes.
pub struct Branded<'js, C: rquickjs::class::JsClass<'js>>(pub rquickjs::Class<'js, C>);

impl<'js, C: rquickjs::class::JsClass<'js>> Branded<'js, C> {
  /// The instance, borrowed as `&self` would be. Invariant: a class used
  /// with `Branded` keeps its state in cells and is never borrowed mutably.
  pub fn borrow(&self) -> rquickjs::class::Borrow<'_, 'js, C> {
    self.0.try_borrow().expect("a branded class is never borrowed mutably: its state lives in cells")
  }
}

impl<'js, C: rquickjs::class::JsClass<'js>> FromParam<'js> for Branded<'js, C> {
  fn param_requirement() -> ParamRequirement {
    ParamRequirement::any()
  }

  fn from_param<'a>(params: &mut ParamsAccessor<'a, 'js>) -> rquickjs::Result<Self> {
    match branded::<C>(params) {
      Ok(class) => Ok(Branded(class)),
      Err(message) => Err(Exception::throw_type(params.ctx(), &message)),
    }
  }
}

/// `Branded` for an operation that returns a promise (a body reader,
/// `getType`): Web IDL rejects where it would throw, so a failed brand
/// check is the message (`Err`) the operation rejects with, not a throw.
pub struct BrandedOrReject<'js, C: rquickjs::class::JsClass<'js>>(pub Result<rquickjs::Class<'js, C>, String>);

impl<'js, C: rquickjs::class::JsClass<'js>> FromParam<'js> for BrandedOrReject<'js, C> {
  fn param_requirement() -> ParamRequirement {
    ParamRequirement::any()
  }

  fn from_param<'a>(params: &mut ParamsAccessor<'a, 'js>) -> rquickjs::Result<Self> {
    Ok(BrandedOrReject(branded::<C>(params)))
  }
}

/// The `this` of a call as a `C`, or the message of the failed brand
/// check: "<C>.<member>: Illegal invocation", the member read from the
/// function's name (`get status` gives `status`; webidl.js `nameMembers`
/// names a native class's members).
fn branded<'a, 'js, C: rquickjs::class::JsClass<'js>>(
  params: &ParamsAccessor<'a, 'js>,
) -> Result<rquickjs::Class<'js, C>, String> {
  if let Some(class) = params.this().as_object().and_then(rquickjs::Class::<C>::from_object) {
    return Ok(class);
  }
  let ctx = params.ctx();
  let name = params.function().as_object().and_then(|function| quiet(ctx, function.get::<_, String>("name")));
  let name = name.unwrap_or_default();
  let member = name.strip_prefix("get ").or_else(|| name.strip_prefix("set ")).unwrap_or(&name);
  Err(format!("{}.{member}: Illegal invocation", C::NAME))
}

/// A function that throws the `TypeError` "<C>: Illegal invocation" unless
/// its argument is an instance of the native class `C`: the brand check a
/// JS helper runs for a native class (the custom inspect method).
pub(crate) fn brand_check<'js, C: rquickjs::class::JsClass<'js>>(ctx: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
  Function::new(ctx.clone(), |ctx: Ctx<'js>, value: Value<'js>| -> rquickjs::Result<()> {
    match value.as_object().and_then(rquickjs::Class::<C>::from_object) {
      Some(_) => Ok(()),
      None => Err(Exception::throw_type(&ctx, &format!("{}: Illegal invocation", C::NAME))),
    }
  })
}

/// The most prototype links a walk follows (`inherits_from`, and the value
/// printer, inspect.js, which takes it in its deps): a real chain is a few
/// links, a Proxy can make an endless one.
pub(crate) const MAX_PROTOTYPE_CHAIN: usize = 1000;

/// Whether `object` is `prototype` or has it on its prototype chain.
fn inherits_from<'js>(object: &Object<'js>, prototype: &Object<'js>) -> bool {
  let mut current = Some(object.clone());
  for _ in 0..MAX_PROTOTYPE_CHAIN {
    let Some(object) = current else { return false };
    if &object == prototype {
      return true;
    }
    current = object.get_prototype();
  }
  false
}

/// Give the native class `C` Web IDL's `Symbol.toStringTag` on its
/// prototype (configurable, not writable, not enumerable), so
/// `Object.prototype.toString` names it (`[object Headers]`). Init-time.
pub(crate) fn to_string_tag<'js, C: rquickjs::class::JsClass<'js>>(ctx: &Ctx<'js>, tag: &str) {
  let prototype = rquickjs::Class::<C>::prototype(ctx).ok().flatten().expect("a defined class has a prototype");
  prototype
    .prop(PredefinedAtom::SymbolToStringTag, rquickjs::object::Property::from(tag).configurable())
    .expect("set the class's toStringTag");
}

/// The length of a script's array, read as a number. `Array::len` (and so
/// `Array::iter`, which calls it) asserts an int32 and aborts the process
/// for a longer array (`new Array(2 ** 31)`); an array's length is always an
/// integer below 2^32, so the number converts exactly. Walk the elements
/// with `arr.get(i)` up to it.
pub fn array_length(arr: &Array<'_>) -> rquickjs::Result<usize> {
  let length: f64 = arr.as_object().get(PredefinedAtom::Length)?;
  Ok(length as usize)
}

/// An optional string of an options object: `None` when absent,
/// `undefined` or `null`, a throw naming `api` and the key when it is
/// anything but a string.
pub fn string_opt<'js>(ctx: &Ctx<'js>, opts: &Object<'js>, key: &str, api: &str) -> rquickjs::Result<Option<String>> {
  let v: Value = opts.get(key)?;
  if v.is_undefined() || v.is_null() {
    return Ok(None);
  }
  match v.as_string() {
    Some(s) => Ok(Some(s.to_string()?)),
    None => Err(Exception::throw_message(ctx, &format!("{api}: {key} must be a string"))),
  }
}

/// An optional boolean of an options object: `None` when absent,
/// `undefined` or `null`, a throw naming `api` and the key when it is
/// anything but a boolean.
pub fn bool_opt<'js>(ctx: &Ctx<'js>, opts: &Object<'js>, key: &str, api: &str) -> rquickjs::Result<Option<bool>> {
  let v: Value = opts.get(key)?;
  if v.is_undefined() || v.is_null() {
    return Ok(None);
  }
  match v.as_bool() {
    Some(b) => Ok(Some(b)),
    None => Err(Exception::throw_type(ctx, &format!("{api}: {key} must be a boolean"))),
  }
}

/// Bridge a fallible native async op to a JS promise. The engine is held by
/// `hold` until the op ends, and an error of the op rejects as `E` says
/// (`ThrowJs`).
pub fn with_hold<T, E, F>(hold: Hold, fut: F) -> Promised<impl Future<Output = JsResult<T, E>>>
where
  F: Future<Output = Result<T, E>>,
{
  Promised(async move {
    let r = fut.await;
    drop(hold);
    JsResult(r)
  })
}

/// `with_hold` for an op that completes by itself. The engine is held as work
/// in flight (of `kind`, see `PendingOps`) from this call until the op ends,
/// and an `Err(String)` rejects as a clean JS `Error`, with no `IO Error:`
/// prefix: `Ok(with_in_flight(&ctx, "file", async move { work().await }))`.
pub fn with_in_flight<'js, T, F>(
  ctx: &Ctx<'js>,
  kind: &'static str,
  fut: F,
) -> Promised<impl Future<Output = JsResult<T>>>
where
  F: Future<Output = Result<T, String>>,
{
  with_hold(PendingOps::of(ctx).in_flight(kind), fut)
}

/// `with_in_flight` for an op that waits on the outside world with no bound
/// (a read on an open socket, a child's exit): the engine is held as
/// standing, so nothing that waits for work in flight waits for it.
pub fn with_standing<'js, T, F>(
  ctx: &Ctx<'js>,
  kind: &'static str,
  fut: F,
) -> Promised<impl Future<Output = JsResult<T>>>
where
  F: Future<Output = Result<T, String>>,
{
  with_hold(PendingOps::of(ctx).standing(kind), fut)
}

/// One step of a Rust-backed async iterator, returned owned from `next()`:
/// `Some(item)` is a value (`done: false`), `None` is the end (`done: true`).
/// Owned rather than a `Ctx`-bound object so the `next()` future stays
/// `'static`; the `IntoJs` builds the `{ value, done }` object on the JS thread.
pub struct Step<T>(pub Option<T>);

impl<'js, T: IntoJs<'js>> IntoJs<'js> for Step<T> {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let value = match self.0 {
      Some(v) => Some(v.into_js(ctx)?),
      None => None,
    };
    Ok(iter_result(ctx, value)?.into_value())
  }
}

/// Build an async-iterator result object `{ value, done }`. `Some(v)` is a chunk
/// (`done: false`); `None` is end-of-stream (`value: undefined, done: true`).
/// `Step` is the owned form for `next()` return types; call this directly only
/// when the value is already a JS handle.
///
/// The fields are own data properties, as `define_field` makes them: the
/// object is filled while it has no prototype (so no setter an app put on
/// `Object.prototype` is in reach), then gets `Object.prototype`. Faster
/// than two `define_field` calls on a path every native iterator step takes.
pub fn iter_result<'js>(ctx: &Ctx<'js>, value: Option<Value<'js>>) -> rquickjs::Result<Object<'js>> {
  let obj = Object::new(ctx.clone())?;
  let prototype = obj.get_prototype();
  obj.set_prototype(None)?;
  match value {
    Some(v) => {
      obj.set("value", v)?;
      obj.set("done", false)?;
    }
    None => {
      obj.set("value", Value::new_undefined(ctx.clone()))?;
      obj.set("done", true)?;
    }
  }
  obj.set_prototype(prototype.as_ref())?;
  Ok(obj)
}

/// Make `obj` its own async-iterator: `obj[Symbol.asyncIterator]()` returns
/// `obj`, so `for await (const x of obj)` drives its `next()`. A `Class`
/// instance (`NetListener`) derefs to its `Object`.
pub fn attach_async_iterator<'js>(ctx: &Ctx<'js>, obj: &Object<'js>) -> rquickjs::Result<()> {
  define_field(obj, PredefinedAtom::SymbolAsyncIterator, Function::new(ctx.clone(), |this: This<Value<'js>>| this.0)?)
}

/// Mark a returned promise as handled at the JS-engine level before its result is
/// read natively through `MaybePromise`/`into_future`. `PromiseFuture::poll`
/// takes a fast path: when the promise has already settled (e.g. a handler
/// synchronously returns `Promise.reject(e)`), it reads the result via
/// `JS_PromiseResult` directly and never calls `.then()`/`.catch()`. QuickJS's
/// unhandled-rejection tracker only clears when a reaction is attached, so
/// without this a rejection we genuinely route to `error()` is still reported at
/// the checkpoint (`plugins/rejections.rs`) as if nobody looked at it.
///
/// The reaction must be a real no-op rejection handler, not `Undefined`:
/// `.then(_, undefined)` marks this promise handled but yields a derived promise
/// that re-rejects with the same reason and is itself unhandled, so the rejection
/// simply reappears. A no-op `onRejected` lets the derived promise resolve.
pub fn mark_observed<'js>(val: &Value<'js>) {
  let Some(promise) = val.as_promise() else { return };
  let ctx = promise.ctx();
  let Some(noop) = quiet(ctx, Function::new(ctx.clone(), || {})) else { return };
  let Some(catch) = quiet(ctx, promise.catch()) else { return };
  quiet(ctx, catch.call::<_, Value<'_>>((This(promise.clone()), noop)));
}

/// Run `done` once `promise` settles: `Ok` with the value it fulfilled
/// with, `Err` with the reason it rejected with. Both reactions are real
/// functions, so the promise `then` derives settles too and a rejection is
/// not reported a second time as unhandled (see `mark_observed`). The
/// reactions hold `done` until one runs: when the promise may still be
/// pending at teardown, `done` captures Rust state only, never a JS value
/// (flux/CLAUDE.md, "Persistent handles and classes"). `done` never runs
/// for a promise that never settles; it drops with the reactions, when the
/// promise is collected or the engine ends.
pub fn on_settled<'js, D>(ctx: &Ctx<'js>, promise: Promise<'js>, done: D) -> rquickjs::Result<()>
where
  D: FnOnce(Ctx<'js>, Result<Value<'js>, Value<'js>>) + 'js,
{
  let done = Rc::new(Cell::new(Some(done)));
  let on_fulfilled = done.clone();
  let fulfilled = Function::new(
    ctx.clone(),
    OnceFn::from(move |ctx: Ctx<'js>, value: Value<'js>| {
      if let Some(done) = on_fulfilled.take() {
        done(ctx, Ok(value));
      }
    }),
  )?;
  let rejected = Function::new(
    ctx.clone(),
    OnceFn::from(move |ctx: Ctx<'js>, reason: Value<'js>| {
      if let Some(done) = done.take() {
        done(ctx, Err(reason));
      }
    }),
  )?;
  let then = promise.then()?;
  then.call::<_, ()>((This(promise), fulfilled, rejected))
}

/// Take the exception an rquickjs buffer accessor left on the context when
/// it answered `None`. rquickjs asks QuickJS for the buffer, and QuickJS
/// throws for any object that is no `ArrayBuffer` ("ArrayBuffer object
/// expected") and for a detached buffer; rquickjs maps the null pointer to
/// `None` and leaves the exception pending
/// (okf/upstream/rquickjs-buffer-accessors-leave-exception.md). A native
/// that then returns normally hands that stale exception to the next reader:
/// the loader of a dynamic `import()` rejects with it. QuickJS's own
/// contract is that a failed call's caller returns the exception or takes
/// it; this takes it. The accessors (`ArrayBuffer::from_value`, `as_raw`,
/// `TypedArray::as_raw`) are called in this file only, each followed by
/// this.
fn take_left_exception(ctx: &Ctx<'_>) {
  if ctx.has_exception() {
    drop(ctx.catch());
  }
}

/// A fallible engine call's value, `None` when it failed, with the
/// exception the failure left taken off the context. For a call whose
/// failure the caller reads as "absent" or does not observe (an option
/// whose getter throws, a settle nobody waits on): a dropped `Err` would
/// leave the exception pending for the next, unrelated reader (a dynamic
/// `import()`, a `ctx.catch()`), as `take_left_exception` says. Only an
/// `Error::Exception` left one; any other error (a conversion rquickjs
/// refused) left none, and a pending exception beside it is another
/// call's, which is left for the test host to report.
pub fn quiet<T>(ctx: &Ctx<'_>, result: rquickjs::Result<T>) -> Option<T> {
  match result {
    Ok(value) => Some(value),
    Err(error) => {
      if error.is_exception() {
        take_left_exception(ctx);
      }
      None
    }
  }
}

/// `value` as an `ArrayBuffer` (a `SharedArrayBuffer` too, as rquickjs
/// answers), `None` for any other value and for a detached buffer. The one
/// "is this an ArrayBuffer" question a plugin asks: it leaves no exception
/// pending (`take_left_exception`).
pub fn array_buffer_of<'js>(value: &Value<'js>) -> Option<ArrayBuffer<'js>> {
  let buffer = ArrayBuffer::from_value(value.clone());
  if buffer.is_none() {
    take_left_exception(value.ctx());
  }
  buffer
}

/// A JS buffer whose bytes native code can read in place: an ArrayBuffer, or
/// a typed array (its own viewed range, not the whole buffer behind it).
///
/// The borrow is the engine's memory. It stays valid only while no JS runs:
/// a script can write into, detach or (resizable buffers) move the backing
/// store. Every accessor below hands out a slice for synchronous native use
/// during the binding call, which is the one pattern the plugins have. The
/// read helpers are safe on that contract; the write helpers (`bytes_mut`,
/// `elements_mut`, `elements_mut_of`) are `unsafe fn`, because two of them
/// over the same buffer, or a read beside one, would alias a `&mut`: each
/// caller states that nothing else borrows the bytes. A `None` (a detached
/// buffer) leaves no exception pending on the context.
pub trait JsBytes {
  /// The viewed bytes, `None` when the buffer is detached.
  fn raw_bytes(&self) -> Option<NonNull<[u8]>>;
}

impl JsBytes for ArrayBuffer<'_> {
  fn raw_bytes(&self) -> Option<NonNull<[u8]>> {
    let raw = self.as_raw();
    if raw.is_none() {
      take_left_exception(self.as_value().ctx());
    }
    raw
  }
}

impl<T> JsBytes for TypedArray<'_, T> {
  fn raw_bytes(&self) -> Option<NonNull<[u8]>> {
    let raw = self.as_raw();
    if raw.is_none() {
      take_left_exception(self.as_value().ctx());
    }
    raw
  }
}

/// The element types a typed array can be viewed as; each is plain data
/// that any byte pattern is valid for, which is what `elements` relies on.
pub trait Element: Copy {}

macro_rules! elements {
  ($($t:ty),*) => { $(impl Element for $t {})* };
}

elements!(u8, i8, u16, i16, u32, i32, f32, f64, u64, i64);

/// The buffer's bytes, `None` when it is detached.
pub fn bytes<'a>(buf: &'a impl JsBytes) -> Option<&'a [u8]> {
  // SAFETY: see `JsBytes`; a typed array's view is exactly `len` bytes.
  buf.raw_bytes().map(|raw| unsafe { raw.as_ref() })
}

/// The buffer's bytes for writing (an `out` parameter), `None` when it is
/// detached.
///
/// # Safety
/// While the slice lives, nothing else borrows these bytes (no other
/// `bytes_mut`, `elements_mut` or read helper over the same buffer or a
/// view of it) and no JS runs.
#[allow(clippy::mut_from_ref, reason = "the engine's buffer behind a shared handle; the caller upholds # Safety")]
pub unsafe fn bytes_mut(buf: &impl JsBytes) -> Option<&mut [u8]> {
  // SAFETY: the view is exactly `len` bytes of engine memory (`JsBytes`),
  // and the caller guarantees the borrow is the only one.
  buf.raw_bytes().map(|raw| unsafe { std::slice::from_raw_parts_mut(raw.as_ptr().cast::<u8>(), raw.len()) })
}

/// The typed array's elements, `None` when its buffer is detached.
pub fn elements<'a, T: Element>(ta: &'a TypedArray<'_, T>) -> Option<&'a [T]> {
  // SAFETY: see `JsBytes`; a typed array's view starts element-aligned and
  // spans a whole number of elements, and `Element` types accept any bytes.
  bytes(ta).map(|b| unsafe { std::slice::from_raw_parts(b.as_ptr().cast::<T>(), b.len() / std::mem::size_of::<T>()) })
}

/// The typed array's elements for writing (an `out` parameter), `None` when
/// its buffer is detached.
///
/// # Safety
/// As for `bytes_mut`: while the slice lives, nothing else borrows these
/// bytes and no JS runs.
#[allow(clippy::mut_from_ref, reason = "the engine's buffer behind a shared handle; the caller upholds # Safety")]
pub unsafe fn elements_mut<'a, T: Element>(ta: &'a TypedArray<'_, T>) -> Option<&'a mut [T]> {
  // SAFETY: as for `elements` (element-aligned, whole elements, any bytes
  // valid), and the caller guarantees the borrow is the only one.
  ta.raw_bytes().map(|raw| unsafe {
    std::slice::from_raw_parts_mut(raw.as_ptr().cast::<T>(), raw.len() / std::mem::size_of::<T>())
  })
}

/// `bytes`, throwing `"<api>: detached buffer"` for a detached buffer.
pub fn bytes_of<'a>(ctx: &Ctx<'_>, buf: &'a impl JsBytes, api: &str) -> rquickjs::Result<&'a [u8]> {
  bytes(buf).ok_or_else(|| Exception::throw_message(ctx, &format!("{api}: detached buffer")))
}

/// `elements`, throwing `"<api>: detached buffer"` for a detached buffer.
pub fn elements_of<'a, T: Element>(ctx: &Ctx<'_>, ta: &'a TypedArray<'_, T>, api: &str) -> rquickjs::Result<&'a [T]> {
  elements(ta).ok_or_else(|| Exception::throw_message(ctx, &format!("{api}: detached buffer")))
}

/// `elements_mut`, throwing `"<api>: detached buffer"` for a detached buffer.
///
/// # Safety
/// As for `elements_mut`.
#[allow(clippy::mut_from_ref, reason = "the engine's buffer behind a shared handle; the caller upholds # Safety")]
pub unsafe fn elements_mut_of<'a, T: Element>(
  ctx: &Ctx<'_>,
  ta: &'a TypedArray<'_, T>,
  api: &str,
) -> rquickjs::Result<&'a mut [T]> {
  // SAFETY: the caller upholds `elements_mut`'s contract.
  unsafe { elements_mut(ta) }.ok_or_else(|| Exception::throw_message(ctx, &format!("{api}: detached buffer")))
}

/// Copy a buffer's bytes out of the engine; empty when the buffer is
/// detached. For bytes that outlive the binding call (a request body, a
/// file write, a subprocess payload).
pub trait CopyBytes {
  fn copy_bytes(&self) -> Vec<u8>;
}

impl<B: JsBytes> CopyBytes for B {
  fn copy_bytes(&self) -> Vec<u8> {
    bytes(self).map(<[u8]>::to_vec).unwrap_or_default()
  }
}

/// The buffer types a native conversion is to, each as Web IDL defines it.
/// The discriminants are webidl.js's `bufferBytes` type numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BufferType {
  /// `BufferSource`: an `ArrayBuffer` of fixed length or a view of one. A
  /// view of a `SharedArrayBuffer` and a resizable buffer or a view of one
  /// are a `TypeError`; a `SharedArrayBuffer` itself is no buffer to it (a
  /// union converts it by another member).
  BufferSource = 0,
  /// `AllowSharedBufferSource`: a `BufferSource`, a `SharedArrayBuffer` or
  /// a view of one. A resizable or growable buffer, or a view of one, is a
  /// `TypeError` (the typedef carries no `[AllowResizable]`).
  AllowSharedBufferSource = 1,
  /// No Web IDL type: the bytes of a flux module's argument or of a stream
  /// chunk, an `ArrayBuffer` (resizable too) or a view of any buffer.
  AnyBuffer = 2,
}

/// What webidl.js's `bufferBytes` answers for a buffer the type refuses
/// (the same numbers).
const REFUSED_SHARED_VIEW: i32 = 1;
const REFUSED_RESIZABLE: i32 = 2;

/// `value` converted to buffer type `ty` (webidl.js `bufferBytes`, the one
/// rule): `None` for no buffer of that type, a `TypeError` naming `api` for
/// one the type refuses, else an `ArrayBuffer` or `Uint8Array` over the
/// bytes.
fn convert_buffer<'js>(
  ctx: &Ctx<'js>,
  value: &Value<'js>,
  ty: BufferType,
  api: &str,
) -> rquickjs::Result<Option<Value<'js>>> {
  if !value.is_object() {
    return Ok(None);
  }
  let answer: Value<'js> = crate::standards_plugins::webidl::buffer_bytes_fn(ctx)?.call((value.clone(), ty as i32))?;
  match answer.as_int() {
    Some(REFUSED_SHARED_VIEW) => {
      Err(Exception::throw_type(ctx, &format!("{api}: a view of a SharedArrayBuffer is no BufferSource")))
    }
    Some(REFUSED_RESIZABLE) => {
      Err(Exception::throw_type(ctx, &format!("{api}: a resizable buffer, or a view of one, is not accepted")))
    }
    _ if answer.is_undefined() => Ok(None),
    _ => Ok(Some(answer)),
  }
}

/// The bytes of `value` converted to the buffer type `ty` (the viewed
/// range of a view), copied out; `None` for a value that is no buffer to
/// that type, and a `TypeError` naming `api` for one the type refuses. A
/// detached buffer has no bytes, as the standards' "get a copy of the
/// bytes held by the buffer source" says.
pub fn buffer_source_bytes<'js>(
  ctx: &Ctx<'js>,
  value: &Value<'js>,
  ty: BufferType,
  api: &str,
) -> rquickjs::Result<Option<Vec<u8>>> {
  let Some(source) = convert_buffer(ctx, value, ty, api)? else {
    return Ok(None);
  };
  if let Ok(view) = TypedArray::<u8>::from_value(source.clone()) {
    return Ok(Some(view.copy_bytes()));
  }
  match array_buffer_of(&source) {
    Some(buffer) => Ok(Some(buffer.copy_bytes())),
    None => Err(Exception::throw_internal(ctx, &format!("{api}: webidl.js answered no bytes"))),
  }
}

/// `Err` (a `TypeError` naming `api`) when `value`, a buffer, is one buffer
/// type `ty` refuses; the check without the copy, for a destination.
pub(crate) fn check_buffer<'js>(ctx: &Ctx<'js>, value: &Value<'js>, ty: BufferType, api: &str) -> rquickjs::Result<()> {
  convert_buffer(ctx, value, ty, api).map(|_| ())
}

/// The largest integer a JS number holds exactly (`Number.MAX_SAFE_INTEGER`):
/// the top of every integer an app passes as a JS number.
pub(crate) const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// `value` as an i64 when it is an integer a double holds exactly (within
/// `MAX_SAFE_INTEGER`): a whole number of milliseconds an app passes.
pub(crate) fn whole_number(value: f64) -> Option<i64> {
  (value.is_finite() && value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER).then_some(value as i64)
}

/// The property `key` of an options object, `None` when it is undefined or
/// null.
pub(crate) fn present_field<'js>(object: &Object<'js>, key: &str) -> rquickjs::Result<Option<Value<'js>>> {
  let value: Value = object.get(key)?;
  Ok((!value.is_undefined() && !value.is_null()).then_some(value))
}

/// A limit an app passes (`maxBytes` of a body read, `setHostLimit`'s
/// `limit`, a socket's `backpressureLimit`): a positive integer up to `max`,
/// `Some`, or `Infinity` for none, `None`. Anything else is `Err` with the
/// message of the `TypeError` it is, naming `api` and the limit (`name`).
pub(crate) fn limit(value: &Value<'_>, max: u64, api: &str, name: &str) -> Result<Option<u64>, String> {
  let top = (max as f64).min(MAX_SAFE_INTEGER);
  match value.as_number() {
    Some(n) if n == f64::INFINITY => Ok(None),
    Some(n) if n >= 1.0 && n.fract() == 0.0 && n <= top => Ok(Some(n as u64)),
    _ if top < MAX_SAFE_INTEGER => Err(format!("{api}: {name} must be a positive integer up to {max}, or Infinity")),
    _ => Err(format!("{api}: {name} must be a positive integer or Infinity")),
  }
}

/// An optional limit (`limit`): `None` when `value` is `undefined` (the
/// option is absent), else the limit.
pub(crate) fn limit_option(value: &Value<'_>, max: u64, api: &str, name: &str) -> Result<Option<Option<u64>>, String> {
  if value.is_undefined() {
    return Ok(None);
  }
  limit(value, max, api, name).map(Some)
}

/// A time bound in milliseconds an app passes (flux:http's
/// `headersTimeoutMs`, `keepAliveTimeoutMs` and `close`'s `timeoutMs`): a
/// positive number, `Some`, or `Infinity` for none, `None`; 0 too when `zero`
/// allows it. A bound past `forge::http::BOUND_MAX` (about 136 years) is no
/// bound, as `Infinity`. Anything else, `null` included, is `Err` with the
/// message of the `TypeError` it is, naming `api` and the option (`name`).
#[cfg(feature = "http")]
pub(crate) fn timeout_ms(
  value: &Value<'_>,
  zero: bool,
  api: &str,
  name: &str,
) -> Result<Option<std::time::Duration>, String> {
  let accepted = match zero {
    true => "0, a positive number of milliseconds, or Infinity",
    false => "a positive number of milliseconds, or Infinity",
  };
  let invalid = || format!("{api}: {name} must be {accepted}");
  let longest_ms = forge::http::BOUND_MAX.as_secs_f64() * 1000.0;
  match value.as_number() {
    Some(ms) if ms > longest_ms => Ok(None),
    Some(ms) if ms > 0.0 || (zero && ms == 0.0) => {
      std::time::Duration::try_from_secs_f64(ms / 1000.0).map(Some).map_err(|_| invalid())
    }
    _ => Err(invalid()),
  }
}

/// The bound `name` of the options object `opts`, or `default` when it is
/// absent (undefined, as for every flux option; `null` is no bound value and
/// throws, as `timeout_ms` says).
#[cfg(feature = "http")]
pub(crate) fn timeout_option<'js>(
  ctx: &Ctx<'js>,
  opts: Option<&Object<'js>>,
  zero: bool,
  api: &str,
  name: &str,
  default: std::time::Duration,
) -> rquickjs::Result<Option<std::time::Duration>> {
  let value: Option<Value<'js>> = opts.map(|opts| opts.get(name)).transpose()?;
  match value.filter(|value| !value.is_undefined()) {
    Some(value) => timeout_ms(&value, zero, api, name).map_err(|message| Exception::throw_type(ctx, &message)),
    None => Ok(Some(default)),
  }
}

/// `value` for a binding whose type says `T | null`: `None` is `null`.
/// rquickjs turns an `Option` into `undefined` for `None`, which a caller
/// comparing with `=== null` reads as a value.
pub(crate) fn or_null<'js, T: IntoJs<'js>>(ctx: &Ctx<'js>, value: Option<T>) -> rquickjs::Result<Value<'js>> {
  match value {
    Some(value) => value.into_js(ctx),
    None => Ok(Value::new_null(ctx.clone())),
  }
}

/// `value` as Web IDL converts a `USVString`: `ToString`, then each lone
/// surrogate as U+FFFD (the engine hands such a string out as WTF-8, which
/// a Rust string cannot hold).
pub fn usv_string<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<String> {
  let text = Coerced::<rquickjs::String>::from_js(ctx, value)?.0;
  Ok(usv_from_wtf8(text.to_cstring()?.as_bytes()))
}

/// WTF-8 as UTF-8: a surrogate's three bytes as one U+FFFD.
fn usv_from_wtf8(bytes: &[u8]) -> String {
  /// The lead byte of a surrogate's encoding, and the range of its second.
  const SURROGATE_LEAD: u8 = 0xED;
  const SURROGATE_SECOND: std::ops::RangeInclusive<u8> = 0xA0..=0xBF;
  /// The bytes of an encoded surrogate.
  const SURROGATE_LEN: usize = 3;
  let mut out = String::with_capacity(bytes.len());
  let mut rest = bytes;
  loop {
    match std::str::from_utf8(rest) {
      Ok(text) => {
        out.push_str(text);
        return out;
      }
      Err(e) => {
        let (valid, after) = rest.split_at(e.valid_up_to());
        out.push_str(std::str::from_utf8(valid).unwrap_or_default());
        out.push('\u{FFFD}');
        let surrogate =
          after.len() >= SURROGATE_LEN && after[0] == SURROGATE_LEAD && SURROGATE_SECOND.contains(&after[1]);
        let skip = if surrogate { SURROGATE_LEN } else { e.error_len().unwrap_or(after.len()) };
        rest = &after[skip..];
      }
    }
  }
}

/// The promise of a promise-returning operation, as Web IDL makes it: what
/// `run` returns, or, when it fails (a bad argument), a promise rejected
/// with the thrown value (or an `Error` of a Rust-side failure's text)
/// instead of the throw.
pub fn promise_or_reject<'js>(
  ctx: &Ctx<'js>,
  run: impl FnOnce() -> rquickjs::Result<Value<'js>>,
) -> rquickjs::Result<Value<'js>> {
  let thrown = match run() {
    Ok(value) => return Ok(value),
    Err(error) if error.is_exception() => ctx.catch(),
    // A Rust-side error (a conversion that failed) as an `Error` with its
    // text: still a rejection, never a throw.
    Err(error) => Exception::from_message(ctx.clone(), &error.to_string())?.into_value(),
  };
  let (promise, _, reject) = Promise::new(ctx)?;
  reject.call::<_, ()>((thrown,))?;
  Ok(promise.into_value())
}

/// `JS_NewArrayBuffer` max_len sentinel for a fixed-length buffer: QuickJS
/// refuses to resize it or transfer it to a different length.
const FIXED_LENGTH: qjs::size_t = 0;

/// Create an ArrayBuffer aliasing external bytes, with NO realloc/free
/// callback: QuickJS never frees, moves or resizes the bytes, on detach or at
/// finalization, and rejects `resize`/length-changing `transfer` on it.
///
/// Not `ArrayBuffer::from_source`, deliberately: that hands ownership of the
/// bytes to the buffer (its source is dropped when the buffer is freed).
/// Here the bytes belong to someone else and outlive the view: the wasm
/// plugin pins the instance in its registry, the gpu plugin's write lease
/// pins the staging block in alloy's Context until end/destroy.
pub fn array_buffer_over<'js>(ctx: &Ctx<'js>, ptr: *mut u8, len: usize) -> rquickjs::Result<ArrayBuffer<'js>> {
  let value = unsafe {
    let raw =
      qjs::JS_NewArrayBuffer(ctx.as_raw().as_ptr(), ptr, len as _, FIXED_LENGTH, None, std::ptr::null_mut(), false);
    Value::from_raw(ctx.clone(), raw)
  };
  if value.is_exception() {
    return Err(rquickjs::Error::Exception);
  }
  array_buffer_of(&value).ok_or(rquickjs::Error::Unknown)
}

/// Define element `index` of `array` as the standard's CreateDataProperty
/// does (writable, enumerable, configurable), the way a browser builds the
/// array a Web API returns: a setter an app put on `Array.prototype` never
/// runs and never changes the result, where a plain set
/// (`Array::set`, rquickjs's own `Vec` conversion) would call it.
pub fn define_element<'js, V: IntoJs<'js>>(array: &Array<'js>, index: usize, value: V) -> rquickjs::Result<()> {
  let value = value.into_js(array.ctx())?;
  let index = u32::try_from(index).map_err(|_| rquickjs::Error::new_into_js("usize", "array index"))?;
  array.as_object().prop(index, Property::from(value).writable().enumerable().configurable())
}

/// A JS array of `items`, each element defined (`define_element`).
pub fn array_of<'js, V: IntoJs<'js>>(
  ctx: &Ctx<'js>,
  items: impl IntoIterator<Item = V>,
) -> rquickjs::Result<Array<'js>> {
  let array = Array::new(ctx.clone())?;
  for (index, item) in items.into_iter().enumerate() {
    define_element(&array, index, item)?;
  }
  Ok(array)
}

/// A list handed to JS as an array built by `array_of`: what every native
/// returns in place of a `Vec`, whose own conversion sets each element.
pub struct JsArray<T>(pub Vec<T>);

impl<'js, T: IntoJs<'js>> IntoJs<'js> for JsArray<T> {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    array_of(ctx, self.0).map(Array::into_value)
  }
}

/// Define the field `key` of `object` as the standard's CreateDataProperty
/// does (writable, enumerable, configurable), the way a browser builds a
/// result object: a setter an app put on `Object.prototype` never runs, and
/// a key `"__proto__"` from outside (a column name, a map key) is an own
/// field, where a plain set (`Object::set`) would call the setter or change
/// the prototype.
pub fn define_field<'js, K: rquickjs::IntoAtom<'js>, V: IntoJs<'js>>(
  object: &Object<'js>,
  key: K,
  value: V,
) -> rquickjs::Result<()> {
  let value = value.into_js(object.ctx())?;
  object.prop(key, Property::from(value).writable().enumerable().configurable())
}

/// Fields of fresh result objects (made by `Object::new`, so their
/// prototype is `Object.prototype`), defined as `define_field` defines them,
/// for a conversion that fills many objects with the same keys (the rows of
/// a query). A key `Object.prototype` has no property for is set: on a
/// fresh object that is the same own data property CreateDataProperty
/// makes, and cheaper through rquickjs than a define. Any other key
/// (`__proto__`, a name an app gave `Object.prototype`) is defined. What
/// `Object.prototype` holds is read once per key, so one of these lives for
/// one conversion, in which no app code runs.
pub struct FreshFields<'js> {
  object_prototype: Object<'js>,
  /// Each key read so far (as its atom, the engine's interned name) and
  /// whether it is plain; a short list (a row's columns), searched in
  /// order.
  plain: Vec<(rquickjs::Atom<'js>, bool)>,
  /// Where the next key is likely: rows list their keys in one order.
  next: usize,
}

/// The most keys a `FreshFields` remembers; a key past them is defined.
const FRESH_FIELDS_KEYS: usize = 64;

impl<'js> FreshFields<'js> {
  pub fn new(ctx: &Ctx<'js>) -> rquickjs::Result<Self> {
    let object_prototype = Object::new(ctx.clone())?
      .get_prototype()
      .ok_or_else(|| Exception::throw_internal(ctx, "a new object has Object.prototype"))?;
    Ok(FreshFields { object_prototype, plain: Vec::new(), next: 0 })
  }

  /// Define the field `key` of the fresh `object`.
  pub fn define(&mut self, object: &Object<'js>, key: &str, value: Value<'js>) -> rquickjs::Result<()> {
    let atom = rquickjs::Atom::from_str(object.ctx().clone(), key)?;
    let hinted = self.plain.get(self.next).filter(|(known, _)| *known == atom).map(|_| self.next);
    let found = hinted.or_else(|| self.plain.iter().position(|(known, _)| *known == atom));
    let plain = match found {
      Some(at) => {
        self.next = (at + 1) % self.plain.len();
        self.plain[at].1
      }
      None if self.plain.len() < FRESH_FIELDS_KEYS => {
        let plain = !self.object_prototype.contains_key(atom.clone())?;
        self.plain.push((atom.clone(), plain));
        self.next = 0;
        plain
      }
      None => false,
    };
    match plain {
      true => object.set(atom, value),
      false => define_field(object, atom, value),
    }
  }
}

// Per-engine JS sources: plain JS a plugin embeds and loads once per
// context, for a surface that is short in JS and long in rquickjs (the
// streams, URL, flux:test). One mechanism for all of them, so every source has
// the same shape and the same file name in its stack frames.
//
// The convention (flux/CLAUDE.md, "Plugin layering"):
// - A source is one file, `<name>.js` beside the Rust file that owns it, in
//   one of build.rs's `SOURCE_DIRS`: a module whose one export is the
//   default, a factory `export default (deps) => ({ ...exports })`, written
//   as prettier formats it. `deps` is one object of named natives and of
//   other sources' exports; a factory that needs nothing takes no argument.
//   A module is strict code.
// - build.rs compiles each source on the host to bytecode, the module
//   `flux:<name>` (the name its stack frames cite) in flux's bytecode format
//   (src/bytecode.rs), with its line table and its source text kept
//   (`Function.prototype.toString`). `include_source!("<name>")` embeds it.
// - `build` loads the bytecode, evaluates the module and calls its factory
//   with `deps`. A module name is no import specifier: an import resolves
//   only a name a plugin registered, and one that a source shares
//   (flux:test) is that plugin's module, declared before the source is
//   built, so an import finds it first.
// - `install_globals` defines the exports a standard names as globals, as
//   Web IDL defines an interface object (writable, configurable, not
//   enumerable).
// - `define_class` defines a native (rquickjs) class's interface object the
//   same way, so every interface object on the global has one shape; an
//   operation on the global (`setTimeout`, `reportError`) is enumerable
//   (`install_operations`, `install_operation`).
// - What Rust calls later (a brand check, a constructor for a native value,
//   a dispatch) the factory returns under the one key `internals`.
//   `store_internals::<Tag>` keeps the exports in context userdata under the
//   source's tag type (a `Persistent` in userdata, never inside a class:
//   flux/CLAUDE.md, "Persistent handles and classes"); `call::<Tag, R>` and
//   `internal::<Tag>` reach an internal, `exports::<Tag>` the exports, for
//   a source that builds on them.
// - A source reaches another source's internals only through `deps`, never
//   through a global an app can replace. Web IDL's binding (the shaping of
//   an interface, the brand check, the argument conversions) is written
//   once, in webidl.js (standards_plugins/webidl.rs), built first: a source
//   that needs it takes its exports as `deps.webidl`, never a copy.
//
// Nothing here panics: a module (flux:test) throws the error, context setup
// expects it.

use std::marker::PhantomData;

use rquickjs::class::JsClass;
use rquickjs::function::{Constructor, IntoArgs};
use rquickjs::object::Property;
use rquickjs::{Class, Ctx, Exception, FromJs, Function, IntoJs, JsLifetime, Module, Object, Persistent, Value};

/// One embedded source: `name` gives the file name its stack frames cite
/// (`flux:<name>`), `bytecode` the module build.rs compiled it to. Made by
/// `include_source!`, which keeps the bytecode this engine's own.
pub(crate) struct JsSource {
  name: &'static str,
  bytecode: &'static [u8],
}

impl JsSource {
  /// The source `name` with its compiled module `bytecode`.
  ///
  /// # Safety
  /// `bytecode` is a module in flux's bytecode format (src/bytecode.rs),
  /// written by the engine this crate links: `build` hands it to QuickJS,
  /// which does not verify bytecode.
  pub(crate) const unsafe fn new(name: &'static str, bytecode: &'static [u8]) -> Self {
    Self { name, bytecode }
  }

  /// The file name stack frames inside the source cite: `flux:<name>`.
  pub(crate) fn file_name(&self) -> String {
    format!("flux:{}", self.name)
  }
}

/// The `JsSource` of `<name>.js`, a file in one of build.rs's `SOURCE_DIRS`:
/// its name and the bytecode build.rs compiled it to.
macro_rules! include_source {
  ($name:literal) => {
    // SAFETY: the bytes are build.rs's compilation of `<name>.js` to flux's
    // bytecode format, by the rquickjs this crate links (the same pin; the
    // test `the_build_compiles_with_the_runtime_engine` checks the format).
    unsafe {
      $crate::plugins::js_source::JsSource::new(
        $name,
        include_bytes!(concat!(env!("OUT_DIR"), "/js_source/", $name, ".qjsbc")),
      )
    }
  };
}
pub(crate) use include_source;

/// The key of the factory among a source module's exports.
const FACTORY_EXPORT: &str = "default";

/// Load `source`'s module, evaluate it and call its factory with `deps`
/// (`()` for a factory with no argument, `(object,)` for one). Returns the
/// exports object, or the error of the load, of the factory, or of a result
/// that is no object.
pub(crate) fn build<'js, A: IntoArgs<'js>>(
  ctx: &Ctx<'js>,
  source: &JsSource,
  deps: A,
) -> rquickjs::Result<Object<'js>> {
  // SAFETY: `source.bytecode` is a module in this engine's bytecode format,
  // the contract of `JsSource::new`.
  let module = unsafe { Module::load(ctx.clone(), source.bytecode) }?;
  // The module's body only defines its default export: its evaluation ends
  // at once, so the promise it returns is settled and holds nothing.
  let (module, _) = module.eval()?;
  let factory: Function<'js> = module.get(FACTORY_EXPORT)?;
  factory.call(deps)
}

/// Define each of `names` on the global object as the export of that name,
/// as Web IDL defines an interface object: writable, configurable, not
/// enumerable. A name the exports do not hold is a `TypeError`, not an
/// `undefined` global.
pub(crate) fn install_globals<'js>(ctx: &Ctx<'js>, exports: &Object<'js>, names: &[&str]) -> rquickjs::Result<()> {
  for name in names {
    install_interface(ctx, name, export(ctx, exports, name)?)?;
  }
  Ok(())
}

/// Define each of `names` on the global object as the export of that name,
/// as Web IDL defines an operation on the global: writable, enumerable,
/// configurable (`reportError`).
pub(crate) fn install_operations<'js>(ctx: &Ctx<'js>, exports: &Object<'js>, names: &[&str]) -> rquickjs::Result<()> {
  for name in names {
    install_operation(ctx, name, export(ctx, exports, name)?)?;
  }
  Ok(())
}

/// Define `value` on the global object as Web IDL defines an interface
/// object: writable, configurable, not enumerable.
pub(crate) fn install_interface<'js>(ctx: &Ctx<'js>, name: &str, value: impl IntoJs<'js>) -> rquickjs::Result<()> {
  ctx.globals().prop(name, Property::from(value).writable().configurable())
}

/// Define `value` on the global object as Web IDL defines an operation on
/// the global: writable, enumerable, configurable. Unlike a plain `set`, it
/// replaces an engine builtin's descriptor (the engine's `queueMicrotask` is
/// not enumerable).
pub(crate) fn install_operation<'js>(ctx: &Ctx<'js>, name: &str, value: impl IntoJs<'js>) -> rquickjs::Result<()> {
  ctx.globals().prop(name, Property::from(value).writable().enumerable().configurable())
}

/// Define the native class `C`'s constructor on the global object as an
/// interface object (`install_interface`), where `Class::define` would make
/// it enumerable, its members named and its operations enumerable as Web
/// IDL has them (`name_members`). After webidl.js is built.
pub(crate) fn define_class<'js, C: JsClass<'js>>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
  let (constructor, _) = class::<C>(ctx)?;
  install_interface(ctx, C::NAME, constructor)
}

/// The constructor and the prototype of the native class `C`, their members
/// named and their operations enumerable: what `define_class` puts on the
/// global, for a module that exports the class.
pub(crate) fn class<'js, C: JsClass<'js>>(ctx: &Ctx<'js>) -> rquickjs::Result<(Constructor<'js>, Object<'js>)> {
  let (Some(constructor), Some(prototype)) = (Class::<C>::create_constructor(ctx)?, Class::<C>::prototype(ctx)?) else {
    return Err(Exception::throw_type(ctx, &format!("js_source: the class {} has no constructor", C::NAME)));
  };
  name_members(ctx, &prototype)?;
  name_members(ctx, &constructor)?;
  Ok((constructor, prototype))
}

/// Name the members of `target`, a native class's prototype or the class,
/// and make its operations enumerable (webidl.js `nameMembers`): rquickjs
/// leaves a function's name empty and a method not enumerable.
pub(crate) fn name_members<'js>(ctx: &Ctx<'js>, target: &Object<'js>) -> rquickjs::Result<()> {
  let name: Function<'js> = crate::standards_plugins::webidl::exports(ctx)?.get("nameMembers")?;
  name.call((target.clone(),))
}

/// The export `name` of `exports`; a name the exports do not hold is a
/// `TypeError`.
pub(crate) fn export<'js>(ctx: &Ctx<'js>, exports: &Object<'js>, name: &str) -> rquickjs::Result<Value<'js>> {
  let value: Value<'js> = exports.get(name)?;
  if value.is_undefined() {
    return Err(Exception::throw_type(ctx, &format!("js_source: the exports have no {name}")));
  }
  Ok(value)
}

/// The `internals` object of `exports`, what the plugin keeps in userdata.
/// A factory that returns none is a `TypeError`.
pub(crate) fn internals<'js>(ctx: &Ctx<'js>, exports: &Object<'js>) -> rquickjs::Result<Object<'js>> {
  /// The key under which a factory returns what Rust calls later.
  const INTERNALS: &str = "internals";
  match export(ctx, exports, INTERNALS)?.into_object() {
    Some(internals) => Ok(internals),
    None => Err(Exception::throw_type(ctx, &format!("js_source: the exports' {INTERNALS} is no object"))),
  }
}

/// The tag of one source's exports in context userdata: a unit type per
/// source, so each source's stored exports are a userdata type of their own.
pub(crate) trait SourceTag: 'static {
  /// The source, named in the error of a context that has not built it.
  const SOURCE: JsSource;
}

/// A source's exports, kept by `store_internals` under its tag.
struct Stored<T> {
  exports: Persistent<Object<'static>>,
  _tag: PhantomData<T>,
}

// SAFETY: `Stored` holds no `'js` value: its `Persistent` is `'static`, and
// the tag is a plain type.
unsafe impl<'js, T: SourceTag> JsLifetime<'js> for Stored<T> {
  type Changed<'to> = Stored<T>;
}

/// Keep `exports` (with their `internals`) in context userdata under `T`,
/// for `call`, `internal` and `exports`. Exports without `internals` are a
/// `TypeError`.
pub(crate) fn store_internals<'js, T: SourceTag>(ctx: &Ctx<'js>, exports: &Object<'js>) -> rquickjs::Result<()> {
  internals(ctx, exports)?;
  store_exports::<T>(ctx, exports)
}

/// Keep `exports` in context userdata under `T`, for a source whose exports
/// other sources take (webidl.js) and Rust calls nothing of.
pub(crate) fn store_exports<'js, T: SourceTag>(ctx: &Ctx<'js>, exports: &Object<'js>) -> rquickjs::Result<()> {
  let stored = Stored::<T> { exports: Persistent::save(ctx, exports.clone()), _tag: PhantomData };
  if ctx.store_userdata(stored).is_err() {
    return Err(Exception::throw_internal(ctx, &format!("{}: the exports are in use", T::SOURCE.file_name())));
  }
  Ok(())
}

/// The exports `store_internals` kept under `T`, for a source that builds
/// on them (its deps). A context that has not built the source is an error.
pub(crate) fn exports<'js, T: SourceTag>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
  // The guard is dropped before any JS runs: a call may reach userdata.
  let Some(stored) = ctx.userdata::<Stored<T>>().map(|stored| stored.exports.clone()) else {
    return Err(Exception::throw_message(ctx, &format!("{}: not initialized", T::SOURCE.file_name())));
  };
  stored.restore(ctx)
}

/// The internal `name` of the source tagged `T`.
pub(crate) fn internal<'js, T: SourceTag>(ctx: &Ctx<'js>, name: &str) -> rquickjs::Result<Function<'js>> {
  internals(ctx, &exports::<T>(ctx)?)?.get(name)
}

/// Call the internal `name` of the source tagged `T` with `args`.
pub(crate) fn call<'js, T: SourceTag, R: FromJs<'js>>(
  ctx: &Ctx<'js>,
  name: &str,
  args: impl IntoArgs<'js>,
) -> rquickjs::Result<R> {
  internal::<T>(ctx, name)?.call(args)
}

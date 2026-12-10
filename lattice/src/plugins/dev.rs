use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use flux::rquickjs::function::MutFn;
use flux::rquickjs::module::{Declarations, Exports, ModuleDef};
use flux::rquickjs::{Array, Ctx, Exception, Function, JsLifetime, Null, Persistent, Value};

// The `sol:dev` module: the dev-server control surface (connect / discover /
// stop) used by the default app's connection UI. The actual command plumbing
// lives in the go layer (connection.rs); here we only marshal it to JS.
//
// The module is registered unconditionally so the default app's static import
// resolves in every build, but the underlying control is installed only in go
// builds via `install`. When absent (record / non-go runtimes), `available` is
// false and the functions are no-ops, which is what the default app guards on.

// The dev control installed as context userdata. Holds engine-agnostic closures
// so this module never references the go-only command channel directly.
#[derive(Clone, JsLifetime)]
pub struct DevControl(#[qjs(skip_trace)] Rc<DevControlInner>);

pub struct DevControlInner {
  pub connect: Box<dyn Fn(String)>,
  pub discover: Box<dyn Fn()>,
  pub stop: Box<dyn Fn()>,
  pub can_discover: bool,
  pub recents: Vec<String>,
  // Dev-server address delivered at launch (sol client --android); the default
  // app auto-connects to it. None when launched without one.
  pub launch_address: Option<String>,
}

// Constructed and installed by go::control only (see the module doc above);
// other builds run the module with no userdata.
#[cfg_attr(not(feature = "go"), allow(dead_code))]
impl DevControl {
  pub fn new(inner: DevControlInner) -> Self {
    Self(Rc::new(inner))
  }
}

// Installs the dev control as userdata. Call from a go engine plugin before the
// default app imports `sol:dev`.
#[cfg_attr(not(feature = "go"), allow(dead_code))]
pub fn install(ctx: &Ctx<'_>, control: DevControl) {
  ctx.store_userdata(control).expect("store dev control");
}

/// Debug commands the app registered via `registerDebug`, listed and called
/// through the dev server (the list_debug / call_debug MCP tools). Context
/// userdata, so a hot reload's fresh engine starts empty and module init
/// re-registers. Registration works in every build; only go builds ever call
/// anything, so elsewhere the registry is a write nothing reads.
#[derive(Clone, Default, JsLifetime)]
pub struct DebugRegistry(#[qjs(skip_trace)] Rc<RefCell<DebugCommands>>);

/// A registered command with the id of its registration, so the unregister
/// one `registerDebug` call returned removes nothing once the name has been
/// registered again.
struct DebugEntry {
  id: u64,
  func: Persistent<Function<'static>>,
}

#[derive(Default)]
struct DebugCommands {
  next_id: u64,
  by_name: HashMap<String, DebugEntry>,
}

// The readers are `call_debug` below and go::connection's listing; see the
// struct doc - elsewhere the registry is a write nothing reads.
#[cfg_attr(not(any(feature = "go", feature = "test")), allow(dead_code))]
impl DebugRegistry {
  /// Registered command names, sorted.
  pub fn names(&self) -> Vec<String> {
    let mut names: Vec<String> = self.0.borrow().by_name.keys().cloned().collect();
    names.sort();
    names
  }

  /// The command's function, if registered.
  pub fn get(&self, name: &str) -> Option<Persistent<Function<'static>>> {
    self.0.borrow().by_name.get(name).map(|e| e.func.clone())
  }
}

/// The time a debug command's promise is given to settle over the control
/// API (`debug_call`), in wall-clock ms, unless the caller says otherwise:
/// past what a query, a file read or a local fetch takes, short enough that
/// a command waiting on nothing fails promptly. A test gives it app time
/// instead (`sol:test` `debug`, the settle default).
#[cfg_attr(not(feature = "go"), allow(dead_code))]
pub const DEBUG_MAX_MS: f64 = 10000.0;

/// What a debug call came to: what the command returned (or its promise
/// fulfilled with) as JSON, undefined as null; or why there is none.
pub type DebugOutcome = Result<serde_json::Value, String>;

/// Call a registered debug command with JSON args; `done` gets what it
/// came to. A command that returns a Promise is awaited: `done` runs when
/// the promise settles, with the value it fulfilled with, or with its
/// rejection as the error, formatted as a throw is. Anything else (an
/// unknown name, a throw, a plain value) runs `done` before this returns.
/// `done` never runs for a promise that never settles: it drops with the
/// promise's reactions, so it captures Rust state only (flux `on_settled`).
/// One call path for the control API (`debug_call`) and for a test
/// (`sol:test` `debug`).
#[cfg_attr(not(any(feature = "go", feature = "test")), allow(dead_code))]
pub fn call_debug<'js>(
  ctx: &Ctx<'js>,
  name: &str,
  args: Option<serde_json::Value>,
  done: impl FnOnce(DebugOutcome) + 'js,
) {
  let value = match start_debug(ctx, name, args) {
    Ok(value) => value,
    Err(e) => return done(Err(e)),
  };
  let Some(promise) = value.as_promise().cloned() else {
    return done(encode_debug(ctx, value));
  };
  // Shared with the reactions, so a failure to attach them still answers.
  let done = Rc::new(std::cell::Cell::new(Some(done)));
  let settle = done.clone();
  let attached = flux::on_settled(ctx, promise, move |ctx, outcome| {
    let Some(done) = settle.take() else { return };
    done(match outcome {
      Ok(value) => encode_debug(&ctx, value),
      Err(reason) => Err(caught(reason).to_string()),
    })
  });
  if let Err(e) = attached {
    if let Some(done) = done.take() {
      done(Err(format!("awaiting its promise failed: {}", flux::rquickjs::CaughtError::from_error(ctx, e))));
    }
  }
}

/// Look the command up and call it with `args`: what it returned, or the
/// error.
fn start_debug<'js>(ctx: &Ctx<'js>, name: &str, args: Option<serde_json::Value>) -> Result<Value<'js>, String> {
  let Some(registry) = ctx.userdata::<DebugRegistry>() else {
    return Err(format!("no debug command '{name}' (none registered)"));
  };
  let Some(persistent) = registry.get(name) else {
    let names = registry.names();
    let hint =
      if names.is_empty() { "none registered".to_string() } else { format!("registered: {}", names.join(", ")) };
    return Err(format!("no debug command '{name}' ({hint})"));
  };
  let func = persistent.restore(ctx).map_err(|e| format!("restore failed: {e}"))?;
  let result: flux::rquickjs::Result<Value<'js>> = match args {
    Some(a) => match ctx.json_parse(a.to_string()) {
      Ok(parsed) => func.call((parsed,)),
      Err(e) => return Err(format!("args parse failed: {e}")),
    },
    None => func.call(()),
  };
  result.map_err(|e| flux::rquickjs::CaughtError::from_error(ctx, e).to_string())
}

/// A command's result as JSON (undefined is null), or why JSON cannot
/// carry it.
fn encode_debug<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> DebugOutcome {
  match ctx.json_stringify(value) {
    Ok(Some(s)) => {
      let text = s.to_string().unwrap_or_default();
      Ok(serde_json::from_str(&text).unwrap_or(serde_json::Value::Null))
    }
    Ok(None) => Ok(serde_json::Value::Null),
    Err(e) => {
      Err(format!("return value is not JSON-serializable: {}", flux::rquickjs::CaughtError::from_error(ctx, e)))
    }
  }
}

/// A rejection reason as a throw of it is caught: an Error with its
/// message and stack, any other value as itself.
fn caught(reason: Value<'_>) -> flux::rquickjs::CaughtError<'_> {
  match reason.as_object().and_then(|o| flux::rquickjs::Exception::from_object(o.clone())) {
    Some(exception) => flux::rquickjs::CaughtError::Exception(exception),
    None => flux::rquickjs::CaughtError::Value(reason),
  }
}

/// Where the app says it is: the string it last reported through
/// `reportLocation` (a router does it on every navigation; an app routing by
/// hand may too). The runtime never interprets it. Owned by the engine loop
/// and shared, not context userdata that dies with an engine: the dev
/// connection answers `GET /__control__/link` (the get_location MCP tool)
/// from it without a JS-thread round trip, and the loop reads it after an
/// engine ends to hand it to a reload of the same app as its launch link, so
/// a rebuild comes back to the screen it left. Installed into every engine's
/// context, cleared for each new one. Reporting works in every build; only
/// go builds read it.
#[derive(Clone, Default, JsLifetime)]
pub struct LocationSlot(#[qjs(skip_trace)] Arc<Mutex<Option<String>>>);

impl LocationSlot {
  /// The last reported location, if any.
  pub fn get(&self) -> Option<String> {
    self.0.lock().expect("location slot lock poisoned").clone()
  }

  pub fn set(&self, location: Option<String>) {
    *self.0.lock().expect("location slot lock poisoned") = location;
  }
}

/// `reportLocation(string | null)`: a later call replaces the value, null
/// withdraws it (a router unmounting).
fn report_location_impl<'js>(ctx: Ctx<'js>, location: Value<'js>) -> flux::rquickjs::Result<()> {
  let slot = ctx.userdata::<LocationSlot>().expect("location slot installed").clone();
  if location.is_null() || location.is_undefined() {
    slot.set(None);
    return Ok(());
  }
  let Some(text) = location.as_string() else {
    return Err(Exception::throw_type(&ctx, "reportLocation(location): expected a string or null"));
  };
  slot.set(Some(text.to_string()?));
  Ok(())
}

/// The runtime policies the app's core last reported through
/// `reportRuntimePolicies`, as JSON text: core's `runtimePolicies` record,
/// re-reported on every change. The runtime never interprets it. Owned by
/// the engine loop and shared like `LocationSlot`, so the dev connection
/// answers `GET /__control__/policies` (the get_policies MCP tool) without
/// a JS-thread round trip. Installed into every engine's context, cleared
/// for each new one. Reporting works in every build; only go builds read
/// it.
#[derive(Clone, Default, JsLifetime)]
pub struct PoliciesSlot(#[qjs(skip_trace)] Arc<Mutex<Option<String>>>);

impl PoliciesSlot {
  /// The last reported policies, if any (the go connection's read).
  #[cfg(feature = "go")]
  pub fn get(&self) -> Option<String> {
    self.0.lock().expect("policies slot lock poisoned").clone()
  }

  pub fn set(&self, policies: Option<String>) {
    *self.0.lock().expect("policies slot lock poisoned") = policies;
  }
}

/// `reportRuntimePolicies(string | null)`: a later call replaces the value,
/// null withdraws it.
fn report_runtime_policies_impl<'js>(ctx: Ctx<'js>, json: Value<'js>) -> flux::rquickjs::Result<()> {
  let slot = ctx.userdata::<PoliciesSlot>().expect("policies slot installed").clone();
  if json.is_null() || json.is_undefined() {
    slot.set(None);
    return Ok(());
  }
  let Some(text) = json.as_string() else {
    return Err(Exception::throw_type(&ctx, "reportRuntimePolicies(json): expected a string or null"));
  };
  slot.set(Some(text.to_string()?));
  Ok(())
}

/// `registerDebug(name, fn)`: duplicate names replace. Returns the
/// unregister, which removes the command while this registration is still
/// the one under the name. Both fetch the registry from userdata when
/// called: the unregister captures the name and the id only, never the
/// registry handle. A native closure alive at teardown (an unregister held
/// in a cleanup list, the documented pattern) is finalized after the
/// runtime's leak check, so a handle it shares with the registry would keep
/// every command's function alive past that check, and QuickJS aborts the
/// process on it (`JS_FreeRuntime: list_empty(&rt->gc_obj_list)`). A
/// command may return a Promise (an async function): `call_debug` awaits
/// it.
fn register_debug_impl<'js>(ctx: Ctx<'js>, name: String, func: Function<'js>) -> flux::rquickjs::Result<Function<'js>> {
  let registry = ctx.userdata::<DebugRegistry>().expect("debug registry installed").clone();
  let persistent = Persistent::save(&ctx, func);
  let id = {
    let mut commands = registry.0.borrow_mut();
    let id = commands.next_id;
    commands.next_id += 1;
    commands.by_name.insert(name.clone(), DebugEntry { id, func: persistent });
    id
  };
  Function::new(ctx.clone(), move |ctx: Ctx<'_>| {
    let Some(registry) = ctx.userdata::<DebugRegistry>() else { return };
    let mut commands = registry.0.borrow_mut();
    if commands.by_name.get(&name).is_some_and(|e| e.id == id) {
      commands.by_name.remove(&name);
    }
  })
}

/// Counters the app registered via `registerStat`, read into the stats
/// query's `app` block (Godot's `Performance.add_custom_monitor`, Unity's
/// ProfilerCounter): a name and a function returning the current number.
/// Context userdata like the debug registry: a hot reload's fresh engine
/// starts empty and module init re-registers; go builds read it, elsewhere
/// it is a write nothing reads.
#[derive(Clone, Default, JsLifetime)]
pub struct StatRegistry(#[qjs(skip_trace)] Rc<RefCell<DebugCommands>>);

/// Read every registered stat now: a name to its number, null where the
/// reader threw or returned something other than a finite number (the
/// name still shows, so a broken reader is visible). Runs on the JS
/// thread.
#[cfg_attr(not(feature = "go"), allow(dead_code))]
pub fn read_stats(ctx: &Ctx<'_>) -> serde_json::Map<String, serde_json::Value> {
  let mut out = serde_json::Map::new();
  let Some(registry) = ctx.userdata::<StatRegistry>() else {
    return out;
  };
  let readers: Vec<(String, Persistent<Function<'static>>)> =
    registry.0.borrow().by_name.iter().map(|(name, e)| (name.clone(), e.func.clone())).collect();
  for (name, persistent) in readers {
    // A failed reader reads as null AND says why through the engine
    // logger (what get_logs shows), so the cause is named, not guessed.
    let value = match persistent.restore(ctx).and_then(|f| f.call::<_, Value>(())) {
      Ok(v) => match v.as_number().filter(|n| n.is_finite()) {
        Some(n) => serde_json::Value::from(n),
        None => {
          log::warn!("[stats] registered stat '{name}' returned something other than a finite number");
          serde_json::Value::Null
        }
      },
      Err(e) => {
        log::warn!("[stats] registered stat '{name}' threw: {}", flux::rquickjs::CaughtError::from_error(ctx, e));
        serde_json::Value::Null
      }
    };
    out.insert(name, value);
  }
  out
}

/// `registerStat(name, fn)`: the same registry contract as `registerDebug`
/// (duplicate names replace, the unregister captures the name and the id
/// only), for a reader the stats query calls.
fn register_stat_impl<'js>(ctx: Ctx<'js>, name: String, func: Function<'js>) -> flux::rquickjs::Result<Function<'js>> {
  let registry = ctx.userdata::<StatRegistry>().expect("stat registry installed").clone();
  let persistent = Persistent::save(&ctx, func);
  let id = {
    let mut stats = registry.0.borrow_mut();
    let id = stats.next_id;
    stats.next_id += 1;
    stats.by_name.insert(name.clone(), DebugEntry { id, func: persistent });
    id
  };
  Function::new(ctx.clone(), move |ctx: Ctx<'_>| {
    let Some(registry) = ctx.userdata::<StatRegistry>() else { return };
    let mut stats = registry.0.borrow_mut();
    if stats.by_name.get(&name).is_some_and(|e| e.id == id) {
      stats.by_name.remove(&name);
    }
  })
}

pub struct SolDevModule;

impl ModuleDef for SolDevModule {
  fn declare<'js>(decl: &Declarations<'js>) -> flux::rquickjs::Result<()> {
    decl.declare("available")?;
    decl.declare("connect")?;
    decl.declare("discover")?;
    decl.declare("stop")?;
    decl.declare("canDiscover")?;
    decl.declare("recents")?;
    decl.declare("launchAddress")?;
    decl.declare("registerDebug")?;
    decl.declare("registerStat")?;
    decl.declare("reportLocation")?;
    decl.declare("reportRuntimePolicies")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> flux::rquickjs::Result<()> {
    // The registries exist in every build (unlike the go-only control),
    // installed on first import of this module.
    if ctx.userdata::<DebugRegistry>().is_none() {
      ctx.store_userdata(DebugRegistry::default()).expect("store debug registry");
    }
    if ctx.userdata::<StatRegistry>().is_none() {
      ctx.store_userdata(StatRegistry::default()).expect("store stat registry");
    }
    exports.export("registerDebug", Function::new(ctx.clone(), register_debug_impl)?)?;
    exports.export("registerStat", Function::new(ctx.clone(), register_stat_impl)?)?;
    // The location and policies slots are the engine loop's, installed at
    // engine build.
    exports.export("reportLocation", Function::new(ctx.clone(), report_location_impl)?)?;
    exports.export("reportRuntimePolicies", Function::new(ctx.clone(), report_runtime_policies_impl)?)?;

    match ctx.userdata::<DevControl>() {
      Some(control) => {
        let connect = control.clone();
        let discover = control.clone();
        let stop = control.clone();

        exports.export("available", true)?;
        exports
          .export("connect", Function::new(ctx.clone(), MutFn::from(move |addr: String| (connect.0.connect)(addr)))?)?;
        exports.export("discover", Function::new(ctx.clone(), MutFn::from(move || (discover.0.discover)()))?)?;
        exports.export("stop", Function::new(ctx.clone(), MutFn::from(move || (stop.0.stop)()))?)?;
        exports.export("canDiscover", control.0.can_discover)?;

        let recents = Array::new(ctx.clone())?;
        for (i, addr) in control.0.recents.iter().enumerate() {
          recents.set(i, addr.clone())?;
        }
        exports.export("recents", recents)?;
        match &control.0.launch_address {
          Some(addr) => exports.export("launchAddress", addr.clone())?,
          None => exports.export("launchAddress", Null)?,
        };
      }
      None => {
        exports.export("available", false)?;
        exports.export("connect", Function::new(ctx.clone(), MutFn::from(|_: String| {}))?)?;
        exports.export("discover", Function::new(ctx.clone(), MutFn::from(|| {}))?)?;
        exports.export("stop", Function::new(ctx.clone(), MutFn::from(|| {}))?)?;
        exports.export("canDiscover", false)?;
        exports.export("recents", Array::new(ctx.clone())?)?;
        exports.export("launchAddress", Null)?;
      }
    }
    Ok(())
  }
}

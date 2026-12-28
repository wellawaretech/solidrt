use rquickjs::{Ctx, JsLifetime};
use std::any::Any;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use rquickjs::module::ModuleDef;

use crate::heap::Heap;
use crate::logger::{
  default_logger, report_error, report_job_error, report_thrown, CtxLogger, LogKind, LogLevel, Logger, UncaughtHook,
};
use crate::plugins::rejections::{self, RejectionsPending};
use crate::plugins::{self, ModuleFn, PluginFn, UserdataFn};

type ShutdownFn = Box<dyn FnOnce(&Logger) + Send>;
pub(crate) type ExecFn = Box<dyn for<'js> FnOnce(Ctx<'js>) + Send>;

/// The JS call-stack limit of an engine that sets none: QuickJS's own
/// `JS_DEFAULT_STACK_SIZE`, so such an engine keeps the limit it always had.
pub const DEFAULT_JS_STACK_SIZE: usize = rquickjs::qjs::JS_DEFAULT_STACK_SIZE as usize;

/// The largest JS call-stack limit an engine can have. rquickjs 0.15
/// (`RawRuntime::set_max_stack_size`, its `MAX_SANE`) maps any larger limit
/// to 0, which disables QuickJS's check entirely: deep recursion would then
/// run into the native stack's guard page and abort the process instead of
/// throwing a `RangeError`.
pub const MAX_JS_STACK_SIZE: usize = 16 * 1024 * 1024;

/// The native stack a thread that runs an engine reserves beyond its JS
/// call-stack limit. QuickJS measures its limit from where the runtime was
/// created, so the thread must also hold (a) the frames already on the stack
/// when the runtime is created (tokio's `block_on`, the engine futures, large
/// in debug builds), (b) the native frames that run past the deepest JS check
/// (a plugin's Rust frames, QuickJS's C frames, a wasmtime call's host stack)
/// and (c) the TLS and guard page the C library carves from the thread's
/// mapping. Address space, committed only as it is used.
pub const NATIVE_STACK_HEADROOM: usize = 8 * 1024 * 1024;

/// The native stack a thread needs to run an engine whose JS call-stack limit
/// is `js_limit` (see [`NATIVE_STACK_HEADROOM`]).
pub const fn native_stack_size(js_limit: usize) -> usize {
  js_limit + NATIVE_STACK_HEADROOM
}

/// Spawn the thread `name` that runs `f`, an engine with the JS call-stack
/// limit `js_limit`, its native stack sized to hold it. The one place flux
/// and its embedders spawn a thread for an engine: a thread spawned any
/// other way, with a JS limit above its native stack, overflows that stack
/// on deep recursion and aborts the process instead of throwing a catchable
/// `RangeError`. The thread keeps its name for its life
/// (`ore::threads::keep_name`, its first statement, before `f` can reach a
/// facility or library that attaches it to the JavaVM) and runs on every
/// core, whatever its spawner's placement (`ore::threads::release`). The window's UI
/// thread is alloy's, not spawned here, and lattice derives its JS limit
/// from that thread's reservation. Errs as `std::thread::Builder::spawn`.
pub fn engine_thread<F, T>(
  name: impl Into<String>,
  js_limit: usize,
  f: F,
) -> std::io::Result<std::thread::JoinHandle<T>>
where
  F: FnOnce() -> T + Send + 'static,
  T: Send + 'static,
{
  std::thread::Builder::new().name(name.into()).stack_size(native_stack_size(js_limit)).spawn(move || {
    ore::threads::keep_name();
    ore::threads::release();
    f()
  })
}

/// How long an engine's runtime waits at its end for the blocking work
/// still on its pool, the default the hosts pass to `end_runtime`. Work the
/// script awaited is done by then (forge's file writes flush before they
/// resolve); what is left was abandoned, such as a read of a child's pipe
/// on Windows (tokio reads those on the pool) that a surviving descendant
/// of a plain child holds.
pub const RUNTIME_END_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// End the runtime an engine ran on, once its run is over, waiting `wait`
/// at most for the blocking work still on its pool and leaving what is
/// left to the process's end. A plain drop waits for that work without a
/// bound, so an abandoned pipe read would hold the thread (and a host that
/// joins it, or ends with it) until the last holder of that pipe exits.
pub fn end_runtime(runtime: tokio::runtime::Runtime, wait: std::time::Duration) {
  runtime.shutdown_timeout(wait);
}

/// The module name an entry is evaluated under (`eval_source`, and the
/// hosts that evaluate an entry with `eval_module_or`): what its stack
/// frames cite, and so what a sourcemap for it is keyed by.
pub const ENTRY_MODULE: &str = "main";

#[derive(Clone, JsLifetime)]
pub struct ShutdownHooks {
  #[qjs(skip_trace)]
  inner: Arc<Mutex<Vec<ShutdownFn>>>,
}

impl ShutdownHooks {
  pub(crate) fn new() -> Self {
    Self { inner: Arc::new(Mutex::new(Vec::new())) }
  }

  pub fn add<F: FnOnce(&Logger) + Send + 'static>(&self, f: F) {
    self.inner.lock().expect("shutdown hooks lock poisoned").push(Box::new(f));
  }

  /// Run the hooks registered so far, each once: a second run finds none.
  /// The engine's own end and `flux:process` exit both come through here,
  /// so a hook runs whichever way the process ends.
  pub(crate) fn run(&self, logger: &Logger) {
    let hooks: Vec<ShutdownFn> = self.inner.lock().expect("shutdown hooks lock poisoned").drain(..).collect();
    for hook in hooks {
      hook(logger);
    }
  }
}

/// Run the engine's shutdown hooks now, from inside a JS call that is about
/// to end the process.
pub(crate) fn run_shutdown_hooks(ctx: &Ctx<'_>, logger: &Logger) {
  if let Some(hooks) = ctx.userdata::<ShutdownHooks>() {
    hooks.run(logger);
  }
}

pub fn on_shutdown<F: FnOnce(&Logger) + Send + 'static>(ctx: &Ctx<'_>, f: F) {
  ctx.userdata::<ShutdownHooks>().unwrap().add(f);
}

/// Send-safe handle for pushing closures into the engine from other threads.
#[derive(Clone)]
pub struct ExecHandle {
  tx: tokio::sync::mpsc::UnboundedSender<ExecFn>,
}

impl ExecHandle {
  pub fn exec<F>(&self, f: F)
  where
    F: for<'js> FnOnce(Ctx<'js>) + Send + 'static,
  {
    let _ = self.tx.send(Box::new(f));
  }

  /// Whether two handles drive the same engine instance. Closures queued via
  /// `exec` die with their engine, so state that tracks an in-flight closure
  /// (e.g. the runner's per-pointer move gate) must reset when the engine it
  /// was queued on is replaced.
  pub fn same_engine(&self, other: &ExecHandle) -> bool {
    self.tx.same_channel(&other.tx)
  }
}

/// The engine's own exec handle in its context's userdata: how native work
/// that runs outside the engine's spawner (an unheld timer's sleep, which
/// must not keep the engine loop waiting) gets back in.
#[derive(Clone, JsLifetime)]
pub(crate) struct EngineExec(#[qjs(skip_trace)] pub(crate) ExecHandle);

/// A JS module ready to evaluate: source text (dev, standalone `flux`) or
/// QuickJS bytecode (packed apps; the production runtime has no compiler).
#[derive(Clone)]
pub enum ModuleCode {
  Source(String),
  Bytecode(Vec<u8>),
}

/// The embedder's answer to "where is isolate `<id>`": the module a
/// `"use isolate"` entry compiles to, by the id `isolate(id)` was called
/// with. `Err` is the message the caller's promise rejects with. Standalone
/// `flux` reads `<entry dir>/isolates/<id>.js`; packed runners (solidrt,
/// fluxrt) use [`resolve_isolate_from_assets`].
pub type IsolateResolver = Arc<dyn Fn(&str) -> Result<ModuleCode, String> + Send + Sync>;

/// Resolve an isolate id through the forge assets mount: an app's isolate
/// modules travel as manifest assets under `isolates/` - packed as bytecode
/// (`isolates/<id>.fluxbc`), pushed in dev as source (`isolates/<id>.js`). Both
/// read through the mount, so an installed version dir, a pack folder, and a
/// packed executable resolve alike; nothing mounted means no isolates.
pub fn resolve_isolate_from_assets(id: &str) -> Result<ModuleCode, String> {
  if id.is_empty() || id.starts_with('/') || id.split('/').any(|c| c.is_empty() || c == "." || c == "..") {
    return Err(format!("isolate '{id}': not a module id"));
  }
  if let Ok(bytes) = forge::fs::read_sync(&format!("isolates/{id}.fluxbc")) {
    return Ok(ModuleCode::Bytecode(bytes));
  }
  match forge::fs::read_sync(&format!("isolates/{id}.js")) {
    Ok(bytes) => String::from_utf8(bytes).map(ModuleCode::Source).map_err(|_| format!("isolate '{id}': not UTF-8")),
    Err(_) => Err(format!("isolate '{id}': no such isolate module in this app")),
  }
}

/// The host-describing part of an engine's configuration: what a runtime
/// passes on unchanged to the runtimes it spawns (`flux:isolate`). Stored in
/// context userdata so a child can be built from `FluxEngine::config(&ctx)`.
/// App-specific setup (plugins, userdata, module overrides) is not part of it.
#[derive(Clone, JsLifetime)]
pub struct EngineConfig {
  #[qjs(skip_trace)]
  pub logger: Logger,
  #[qjs(skip_trace)]
  pub cache_dir: Option<PathBuf>,
  #[qjs(skip_trace)]
  pub user_agent: Option<String>,
  /// The JS call-stack limit, in bytes. An isolate child inherits it, and
  /// its thread is sized for it (`engine_thread`).
  #[qjs(skip_trace)]
  pub stack_size: usize,
  #[qjs(skip_trace)]
  pub isolate_resolver: Option<IsolateResolver>,
  /// The engine flux:wasm parses and runs modules with. One per process is
  /// the intended shape (an embedder that also precompiles at install hands
  /// in the same one); left unset, `build` makes one. None only when this
  /// host cannot set one up, and flux:wasm then throws at `new Module`.
  #[cfg(feature = "wasm")]
  #[qjs(skip_trace)]
  pub wasm: Option<forge::wasm::WasmEngine>,
  /// The app's per-host fetch limits: one per app, so every fetch of the
  /// root engine and its isolates, through any client, takes the same slots
  /// and waits out the same cooldown. `build` makes them; an isolate child
  /// gets its parent's.
  #[cfg(feature = "http")]
  #[qjs(skip_trace)]
  pub fetch_limits: Arc<forge::fetch::HostLimits>,
  /// The app's TLS client configs (flux:net `connectTls` and `startTls`):
  /// one cache per app, so a connection resumes a session of an earlier one
  /// with equal options, in this engine or another isolate of the app.
  #[cfg(feature = "tls")]
  #[qjs(skip_trace)]
  pub tls_client_configs: Arc<forge::tls::ClientConfigs>,
}

/// Browser convention for per-host connection concurrency on HTTP/1.1: the
/// slots of the app's `HostLimits`.
#[cfg(feature = "http")]
const FETCHES_PER_HOST: usize = 6;

pub struct FluxEngineBuilder {
  plugins: Vec<PluginFn>,
  userdata: Vec<UserdataFn>,
  modules: Vec<ModuleFn>,
  logger: Option<Logger>,
  cache_dir: Option<PathBuf>,
  user_agent: Option<String>,
  stack_size: usize,
  memory_limit: Option<usize>,
  heap_headroom: Option<usize>,
  isolate_resolver: Option<IsolateResolver>,
  #[cfg(feature = "wasm")]
  wasm: Option<forge::wasm::WasmEngine>,
  #[cfg(feature = "http")]
  fetch_limits: Option<Arc<forge::fetch::HostLimits>>,
  #[cfg(feature = "tls")]
  tls_client_configs: Option<Arc<forge::tls::ClientConfigs>>,
  interrupt: Option<Arc<AtomicBool>>,
  on_uncaught: Option<UncaughtHook>,
  busy: Option<Arc<AtomicBool>>,
}

impl FluxEngineBuilder {
  /// A builder pre-set from a config (see `FluxEngine::config`); the child of
  /// an isolate starts here.
  pub fn from_config(config: EngineConfig) -> Self {
    // Through the checked setter: the config's fields are public, so a
    // changed limit must not bypass the cap.
    let mut b = FluxEngine::builder().stack_size(config.stack_size);
    b.logger = Some(config.logger);
    b.cache_dir = config.cache_dir;
    b.user_agent = config.user_agent;
    b.isolate_resolver = config.isolate_resolver;
    #[cfg(feature = "wasm")]
    {
      b.wasm = config.wasm;
    }
    #[cfg(feature = "http")]
    {
      b.fetch_limits = Some(config.fetch_limits);
    }
    #[cfg(feature = "tls")]
    {
      b.tls_client_configs = Some(config.tls_client_configs);
    }
    b
  }

  pub fn plugin<F>(mut self, f: F) -> Self
  where
    F: for<'js> FnOnce(Ctx<'js>) + Send + 'static,
  {
    self.plugins.push(Box::new(f));
    self
  }

  /// Store a value in the JS context's userdata before any plugins run.
  /// Plugins can then retrieve it with `ctx.userdata::<T>()`.
  pub fn userdata<T>(mut self, value: T) -> Self
  where
    T: for<'js> JsLifetime<'js> + Send + 'static,
    for<'js> <T as JsLifetime<'js>>::Changed<'static>: Any,
  {
    self.userdata.push(Box::new(move |ctx| {
      ctx.store_userdata(value).expect("failed to store userdata");
    }));
    self
  }

  /// The log sink, as a closure given each line's level, its kind
  /// (`LogKind`: a host that prints a trace apart reads it; one that files
  /// a line by its level alone ignores it) and its text.
  pub fn logger<F: Fn(LogLevel, LogKind, &str) + Send + Sync + 'static>(self, f: F) -> Self {
    self.logger_sink(Logger::new(f))
  }

  /// An existing log sink (a parent's, a shared one) instead of a closure.
  pub fn logger_sink(mut self, logger: Logger) -> Self {
    self.logger = Some(logger);
    self
  }

  pub fn module<D: ModuleDef + Send + 'static>(mut self, name: &'static str, def: D) -> Self {
    self.modules.push(Box::new(move |resolver, loader| {
      resolver.add_module(name);
      loader.add_module(name, def);
    }));
    self
  }

  /// The JS call-stack limit, in bytes (default `DEFAULT_JS_STACK_SIZE`, at
  /// most `MAX_JS_STACK_SIZE`). Deeper recursion throws a `RangeError`,
  /// provided the engine runs on a thread from `engine_thread` with the same
  /// limit. Panics on 0 (QuickJS's "no check") or a limit above
  /// `MAX_JS_STACK_SIZE`: that is an embedder's constant gone wrong, which
  /// rquickjs would silently turn into no check at all.
  pub fn stack_size(mut self, limit: usize) -> Self {
    assert!(
      limit > 0 && limit <= MAX_JS_STACK_SIZE,
      "JS stack size {limit} must be above 0 and at most {MAX_JS_STACK_SIZE}, the largest limit rquickjs passes to QuickJS"
    );
    self.stack_size = limit;
    self
  }

  /// Heap limit in bytes for this engine's runtime (QuickJS's memory limit):
  /// once reached, allocations fail with an out-of-memory error where they
  /// happen instead of growing the process. The limit takes effect once the
  /// engine's startup is done, and the startup's own heap counts toward it: a
  /// limit below that baseline leaves an engine that starts and whose entry
  /// fails to load (with too little room QuickJS throws `null` instead of
  /// building its out-of-memory error), instead of failing startup. Per
  /// engine, not part of the inherited `EngineConfig`: an isolate's limit
  /// does not cascade to the isolates it spawns.
  pub fn memory_limit(mut self, limit: usize) -> Self {
    self.memory_limit = Some(limit);
    self
  }

  /// Leave the moment of a garbage collection to the host: bytes the heap may
  /// grow after a collection before the host is to run the next one
  /// (`heap::grown`, `heap::collect`), usize::MAX for no bound. The engine
  /// itself then collects only at a multiple of it, for one long piece of
  /// work. Without it the engine keeps its own rule and collects inside an
  /// allocation, when the heap has grown by half. So does an engine with a
  /// `memory_limit`, whatever this says. Per engine, as the memory limit is.
  pub fn heap_headroom(mut self, bytes: usize) -> Self {
    self.heap_headroom = Some(bytes);
    self
  }

  /// How `flux:isolate` finds the module for `isolate(id)`. Without one every
  /// `isolate()` call rejects. Inherited by spawned runtimes, so isolates nest.
  pub fn isolate_resolver<F>(mut self, f: F) -> Self
  where
    F: Fn(&str) -> Result<ModuleCode, String> + Send + Sync + 'static,
  {
    self.isolate_resolver = Some(Arc::new(f));
    self
  }

  /// A kill switch: while `flag` is set, running JS is interrupted (an
  /// uncatchable error unwinds it) so the engine's loop regains control. Used
  /// by isolates so `terminate()` can stop a busy child; the flag alone does
  /// not end the loop, the owner drops the engine future once it yields.
  /// The flag interrupts what the engine is given to run (the queued exec
  /// closures, the entry and everything after it), never its startup (the
  /// built-in globals and the builder's plugins), which always completes.
  /// QuickJS reads the flag at a periodic check, not at once: with a flag
  /// already set when the engine starts, a short entry can run to its end
  /// before the first check.
  pub fn interrupt_flag(mut self, flag: Arc<AtomicBool>) -> Self {
    self.interrupt = Some(flag);
    self
  }

  /// A busy indicator: set while the engine runs an exec closure and the
  /// microtask checkpoint after it, clear while the loop waits for the next.
  /// An embedder whose other threads must know whether the JS thread is in
  /// the middle of work (a frame being built) reads it; the flag reports, it
  /// never controls anything.
  pub fn busy_flag(mut self, flag: Arc<AtomicBool>) -> Self {
    self.busy = Some(flag);
    self
  }

  /// Called with every uncaught error this engine reports (a module-level
  /// throw, an unhandled rejection, a throw out of a fire-and-forget callback),
  /// after it is logged. Isolates use it to forward the error to the parent's
  /// port; without a hook, logging is the only report.
  pub fn on_uncaught<F: Fn(&str) + Send + Sync + 'static>(mut self, f: F) -> Self {
    self.on_uncaught = Some(UncaughtHook(Arc::new(f)));
    self
  }

  /// Directory for the fetch disk cache (`fetch(url, { cache: "force-cache" })`).
  /// Created lazily on first cached write. Without it the `cache` option is
  /// accepted but every request goes to the network.
  /// The wasm engine flux:wasm uses (see `EngineConfig::wasm`). An embedder
  /// shares one engine between its runtimes and its install-time precompile
  /// through this; otherwise `build` makes a private one.
  #[cfg(feature = "wasm")]
  pub fn wasm_engine(mut self, engine: forge::wasm::WasmEngine) -> Self {
    self.wasm = Some(engine);
    self
  }

  pub fn cache_dir(mut self, dir: PathBuf) -> Self {
    self.cache_dir = Some(dir);
    self
  }

  /// The `User-Agent` product token outgoing `fetch` requests carry. An
  /// embedder sets its own identity here (e.g. `SolidRT/<version>`); the
  /// default is the runtime's own, `FluxRT/<version>`.
  pub fn user_agent(mut self, agent: String) -> Self {
    self.user_agent = Some(agent);
    self
  }

  pub fn build(self) -> FluxEngine {
    #[cfg(feature = "wasm")]
    let wasm = self.wasm.or_else(|| match forge::wasm::WasmEngine::new() {
      Ok(engine) => Some(engine),
      Err(e) => {
        log::warn!("[flux] wasm engine unavailable, flux:wasm will throw: {e}");
        None
      }
    });
    let config = EngineConfig {
      logger: self.logger.unwrap_or_else(default_logger),
      cache_dir: self.cache_dir,
      user_agent: self.user_agent,
      stack_size: self.stack_size,
      isolate_resolver: self.isolate_resolver,
      #[cfg(feature = "wasm")]
      wasm,
      #[cfg(feature = "http")]
      fetch_limits: self.fetch_limits.unwrap_or_else(|| Arc::new(forge::fetch::HostLimits::new(FETCHES_PER_HOST))),
      #[cfg(feature = "tls")]
      tls_client_configs: self.tls_client_configs.unwrap_or_else(|| Arc::new(forge::tls::ClientConfigs::new())),
    };
    // The config lands in userdata whole: the fetch and http initializers
    // read their settings from it, and an isolate child inherits it.
    let mut userdata = self.userdata;
    let stored = config.clone();
    userdata.push(Box::new(move |ctx| {
      ctx.store_userdata(stored).expect("store engine config");
    }));
    let (exec_tx, exec_rx) = tokio::sync::mpsc::unbounded_channel();
    let exec = EngineExec(ExecHandle { tx: exec_tx.clone() });
    userdata.push(Box::new(move |ctx| {
      ctx.store_userdata(exec).expect("store the engine's exec handle");
    }));
    FluxEngine {
      setups: self.plugins,
      userdata,
      modules: self.modules,
      exec_tx,
      exec_rx,
      logger: config.logger,
      stack_size: config.stack_size,
      memory_limit: self.memory_limit,
      heap_headroom: self.heap_headroom,
      interrupt: self.interrupt,
      on_uncaught: self.on_uncaught,
      busy: self.busy,
    }
  }
}

pub struct FluxEngine {
  setups: Vec<PluginFn>,
  userdata: Vec<UserdataFn>,
  modules: Vec<ModuleFn>,
  exec_tx: tokio::sync::mpsc::UnboundedSender<ExecFn>,
  exec_rx: tokio::sync::mpsc::UnboundedReceiver<ExecFn>,
  logger: Logger,
  stack_size: usize,
  memory_limit: Option<usize>,
  heap_headroom: Option<usize>,
  interrupt: Option<Arc<AtomicBool>>,
  on_uncaught: Option<UncaughtHook>,
  busy: Option<Arc<AtomicBool>>,
}

impl FluxEngine {
  pub fn builder() -> FluxEngineBuilder {
    FluxEngineBuilder {
      plugins: Vec::new(),
      userdata: Vec::new(),
      modules: Vec::new(),
      logger: None,
      cache_dir: None,
      user_agent: None,
      stack_size: DEFAULT_JS_STACK_SIZE,
      memory_limit: None,
      heap_headroom: None,
      isolate_resolver: None,
      #[cfg(feature = "wasm")]
      wasm: None,
      #[cfg(feature = "http")]
      fetch_limits: None,
      #[cfg(feature = "tls")]
      tls_client_configs: None,
      interrupt: None,
      on_uncaught: None,
      busy: None,
    }
  }

  /// The running engine's host config, for building a child engine.
  pub fn config(ctx: &Ctx<'_>) -> EngineConfig {
    ctx.userdata::<EngineConfig>().expect("engine config userdata").clone()
  }

  pub fn new() -> Self {
    Self::builder().build()
  }

  /// Returns a Send-safe handle for pushing closures into the engine from other threads.
  pub fn exec_handle(&self) -> ExecHandle {
    ExecHandle { tx: self.exec_tx.clone() }
  }

  /// Evaluate pre-compiled bytecode as a module and run the event loop.
  pub async fn eval(self, bytecode: Vec<u8>) {
    self
      .run(|ctx| {
        use rquickjs::{CatchResultExt, Module};
        let loaded = unsafe { Module::load(ctx.clone(), &bytecode) };
        match loaded {
          Ok(module) => match module.eval().map(|(_, promise)| promise).catch(&ctx) {
            Ok(promise) => report_rejection(&ctx, promise),
            Err(e) => ModuleFailure::Caught(e).report(&ctx),
          },
          Err(e) => report_error(&ctx, &format!("bytecode load error: {e}")),
        }
      })
      .await;
  }

  /// Evaluate JS source as a module and run the event loop.
  #[cfg(feature = "compile")]
  pub async fn eval_source(self, code: &str) {
    let code = code.to_string();
    self
      .run(move |ctx| {
        use rquickjs::{CatchResultExt, Module};
        match Module::evaluate(ctx.clone(), ENTRY_MODULE, code).catch(&ctx) {
          Ok(promise) => report_rejection(&ctx, promise),
          Err(e) => ModuleFailure::Caught(e).report(&ctx),
        }
      })
      .await;
  }

  /// Evaluate a module and, once its top level has finished (including any
  /// top-level `await`), hand its namespace to `on_ready`; then run the event
  /// loop. A failed evaluation is reported like the entry module's; `on_ready`
  /// is not called. This is how an isolate serves its exports. `name` is the
  /// module name stack frames cite; bytecode carries its own, baked in at
  /// compile time.
  pub async fn eval_module<F>(self, name: String, code: ModuleCode, on_ready: F)
  where
    F: for<'js> FnOnce(Ctx<'js>, rquickjs::Object<'js>) + Send + 'static,
  {
    self.eval_module_or(name, code, on_ready, |_| {}).await
  }

  /// `eval_module` for a host that has to know when the evaluation failed
  /// (it did not load, it threw, its top-level `await` rejected): `on_failed`
  /// is called then, after the failure is reported, and `on_ready` is not.
  /// The loop runs on either way: what the module left pending keeps the
  /// engine alive, so without this a host waiting on `on_ready` would wait
  /// until the engine ends.
  pub async fn eval_module_or<F, E>(self, name: String, code: ModuleCode, on_ready: F, on_failed: E)
  where
    F: for<'js> FnOnce(Ctx<'js>, rquickjs::Object<'js>) + Send + 'static,
    E: for<'js> FnOnce(Ctx<'js>) + Send + 'static,
  {
    self
      .run(move |ctx| {
        use rquickjs::{CatchResultExt, Module};
        let declared = match code {
          ModuleCode::Bytecode(bytes) => unsafe { Module::load(ctx.clone(), &bytes) }
            .map_err(|e| ModuleFailure::Text(format!("bytecode load error: {e}"))),
          #[cfg(feature = "compile")]
          ModuleCode::Source(source) => {
            Module::declare(ctx.clone(), name, source).catch(&ctx).map_err(ModuleFailure::Caught)
          }
          #[cfg(not(feature = "compile"))]
          ModuleCode::Source(_) => {
            Err(ModuleFailure::Text(format!("this build cannot evaluate source module '{name}' (compile feature off)")))
          }
        };
        let evaluated = declared.and_then(|m| m.eval().catch(&ctx).map_err(ModuleFailure::Caught));
        let (module, promise) = match evaluated {
          Ok(pair) => pair,
          Err(failure) => {
            failure.report(&ctx);
            return on_failed(ctx);
          }
        };
        report_rejection(&ctx, promise.clone());
        // The namespace exists once the module is linked, before its top
        // level has run; its exports read once the promise settles. It
        // reaches `on_ready` as a bound argument of the fulfillment handler,
        // a JS value the runtime owns, never a capture of the Rust closure:
        // a captured JS value stays alive in the closure's finalizer when an
        // entry still on a top-level await is torn down (a cut run), and
        // trips QuickJS's shutdown assertion (see flux/CLAUDE.md,
        // "Persistent handles and classes"). The rejection itself is
        // report_rejection's to report; it is observed here all the same.
        let namespace = match module.namespace() {
          Ok(ns) => ns,
          Err(e) => {
            report_error(&ctx, &format!("module namespace error: {e}"));
            return on_failed(ctx);
          }
        };
        drop(module);
        let attached = attach_entry_handlers(&ctx, promise, namespace, on_ready, on_failed);
        if let Err(e) = attached {
          ctx.logger().error(&format!("failed to attach fulfillment handler: {e}"));
        }
      })
      .await;
  }

  async fn run<F>(self, task: F)
  where
    F: for<'js> FnOnce(Ctx<'js>) + Send,
  {
    let shutdown_hooks = ShutdownHooks::new();
    let logger = self.logger.clone();
    let mut exec_rx = self.exec_rx;
    let busy = self.busy;
    let set_busy = |b: bool| {
      if let Some(flag) = &busy {
        flag.store(b, std::sync::atomic::Ordering::Release);
      }
    };

    let (runtime, context, pending, rejections, heap) = plugins::init_context(
      self.setups,
      self.userdata,
      self.modules,
      self.logger,
      self.stack_size,
      self.memory_limit,
      self.heap_headroom,
      self.interrupt,
      self.on_uncaught,
      shutdown_hooks.clone(),
    )
    .await;

    // What the embedder queued between build and eval (the launch facts, a
    // replayed connection state) lands before the entry module runs, so a
    // read at module scope sees it: those closures describe the world the
    // app starts in, and are not events the app could have subscribed to
    // in time.
    while let Ok(f) = exec_rx.try_recv() {
      context.with(|ctx| f(ctx)).await;
    }
    drain_job_queue(&context).await;
    context.with(|ctx| task(ctx)).await;
    // Checkpoint after the entry evaluation too: exec closures queued during
    // startup must not race the module's own microtasks.
    checkpoint(&context).await;

    // Set once runtime.idle() completes (jobs drained, spawner empty) while
    // pending ops still hold the engine open. Re-polling idle() then resolves
    // immediately, so the arm is disabled and the loop parks on the exec
    // channel and the release notification; an exec closure re-arms it.
    let mut runtime_drained = false;
    loop {
      // A turn of this loop: what waits on one (a settle, see
      // `PendingOps::settled`) is woken from here, outside any pass over
      // the engine's tasks.
      pending.turn();
      settle_heap(&runtime, &context, &heap).await;
      // Register for the release notification before re-checking the count:
      // Notify stores no permit, so a release landing between the check and
      // the await would otherwise be lost and park the loop for good.
      let notified = pending.notified();
      tokio::pin!(notified);
      notified.as_mut().enable();
      if runtime_drained && pending.is_idle() {
        break;
      }
      tokio::select! {
          Some(f) = exec_rx.recv() => {
              set_busy(true);
              context.with(|ctx| f(ctx)).await;
              let fired = checkpoint(&context).await;
              set_busy(false);
              yield_after(fired).await;
              runtime_drained = false;
          }
          _ = &mut notified => {}
          pass = idle_pass(&runtime, &rejections), if !runtime_drained => match pass {
              // A rejection was recorded while other work stands (a timer,
              // a server, a socket): the job queue is dry, so this is its
              // checkpoint, not the end of everything.
              IdlePass::Checkpoint => {
                  let fired = checkpoint(&context).await;
                  yield_after(fired).await;
              }
              // idle() stops at a failed job: report it, then poll again to
              // run the rest of the queue.
              IdlePass::Drained(Err(e)) => context.with(|ctx| report_job_error(&ctx, &e)).await,
              IdlePass::Drained(Ok(())) => {
                  // Nothing left to run: the final checkpoint. Its
                  // listeners may have queued work: then poll again.
                  if context.with(|ctx| rejections::flush(&ctx)).await {
                      yield_after(true).await;
                      continue;
                  }
                  if pending.is_idle() {
                      break;
                  }
                  runtime_drained = true;
              }
          }
      }
    }

    shutdown_hooks.run(&logger);
  }
}

/// The microtask checkpoint after each JS entry (the initial evaluation, then
/// every exec closure): run the job queue dry so the next closure (the next
/// event dispatch) observes every signal write the previous one queued. Runs only ready work - unlike `idle()`, this never
/// waits on futures spawned inside the runtime (timers, serve loops).
async fn drain_job_queue(context: &rquickjs::AsyncContext) {
  context
    .with(|ctx| {
      // A drain stops at a failed job; the next call goes on with the rest.
      while let Err(e) = ctx.drain_jobs() {
        report_job_error(&ctx, &e);
      }
    })
    .await;
}

/// What the last piece of work left to do for the heap: count a collection
/// the engine ran in it, and set the engine's threshold where one of ours or
/// a new headroom moved it. That needs the runtime's lock, which is held
/// while JS runs.
async fn settle_heap(runtime: &rquickjs::AsyncRuntime, context: &rquickjs::AsyncContext, heap: &Heap) {
  if heap.collected() {
    context.with(|ctx| heap.look(&ctx)).await;
  }
  if let Some(threshold) = heap.take_threshold() {
    runtime.set_gc_threshold(threshold).await;
  }
}

/// The microtask checkpoint: the job queue run dry, then the unhandled
/// rejections recorded since the last one reported (`rejections::flush`).
/// A rejection may be handled a microtask later, so only what is left once
/// the queue is dry is unhandled.
/// True when the report fired an event.
async fn checkpoint(context: &rquickjs::AsyncContext) -> bool {
  drain_job_queue(context).await;
  context.with(|ctx| rejections::flush(&ctx)).await
}

/// After a checkpoint that fired an event, a turn for the rest of the
/// runtime: a listener that rejects again on every event would otherwise
/// keep the loop on checkpoints, and the timers, the I/O and the exec
/// queue would never get one.
async fn yield_after(fired: bool) {
  if fired {
    tokio::task::yield_now().await;
  }
}

/// What one poll of the engine's idle future gave.
enum IdlePass {
  /// `runtime.idle()` finished: the jobs and every spawned future are done,
  /// or a job failed.
  Drained(Result<(), rquickjs::runtime::JobError>),
  /// The poll left work standing, and a rejection waits for its
  /// checkpoint.
  Checkpoint,
}

/// `runtime.idle()`, which also resolves `Checkpoint` once a poll of it
/// returns pending with a rejection recorded: each poll runs the job queue
/// dry before it polls the spawned futures, so that is the first dry point
/// after the rejection, whatever else is still running. The flag is clear
/// after the checkpoint, so the loop does not spin on it.
fn idle_pass<'a>(
  runtime: &'a rquickjs::AsyncRuntime,
  pending: &'a RejectionsPending,
) -> impl std::future::Future<Output = IdlePass> + 'a {
  let mut idle = Box::pin(runtime.idle());
  std::future::poll_fn(move |cx| match std::future::Future::poll(idle.as_mut(), cx) {
    std::task::Poll::Ready(result) => std::task::Poll::Ready(IdlePass::Drained(result)),
    std::task::Poll::Pending if pending.is_set() => std::task::Poll::Ready(IdlePass::Checkpoint),
    std::task::Poll::Pending => std::task::Poll::Pending,
  })
}

/// Attach the entry module's completion handlers: `on_ready` with the
/// module namespace when the promise fulfills, `on_failed` when it rejects.
/// The namespace travels as a bound argument (`Function.prototype.bind`), so
/// the handler closures capture Rust state only; see `eval_module_or`.
fn attach_entry_handlers<'js, F, E>(
  ctx: &Ctx<'js>,
  promise: rquickjs::Promise<'js>,
  namespace: rquickjs::Object<'js>,
  on_ready: F,
  on_failed: E,
) -> rquickjs::Result<()>
where
  F: FnOnce(Ctx<'js>, rquickjs::Object<'js>) + 'js,
  E: FnOnce(Ctx<'js>) + 'js,
{
  use rquickjs::function::{OnceFn, This};
  use rquickjs::{Function, Undefined, Value};

  let fulfilled = Function::new(
    ctx.clone(),
    OnceFn::from(move |ctx: Ctx<'js>, namespace: rquickjs::Object<'js>, _value: Value<'js>| on_ready(ctx, namespace)),
  )?;
  let bind: Function<'js> = fulfilled.get("bind")?;
  let fulfilled: Function<'js> = bind.call((This(fulfilled), Undefined, namespace))?;
  let rejected = Function::new(ctx.clone(), OnceFn::from(move |ctx: Ctx<'js>, _reason: Value<'js>| on_failed(ctx)))?;
  let then = promise.then()?;
  then.call::<_, ()>((This(promise), fulfilled, rejected))
}

/// Why a module did not run: a load that failed with no JS value, or what
/// its declaration or evaluation threw.
enum ModuleFailure<'js> {
  Text(String),
  Caught(rquickjs::CaughtError<'js>),
}

impl<'js> ModuleFailure<'js> {
  /// A thrown value is reported as every uncaught one is, the global's
  /// `error` event first (HTML reports a module's exception so); a
  /// cancelled one goes no further.
  fn report(self, ctx: &Ctx<'js>) {
    use rquickjs::CaughtError;
    const LEAD: &str = "module error: ";
    match self {
      ModuleFailure::Text(text) => report_error(ctx, &text),
      ModuleFailure::Caught(CaughtError::Exception(exception)) => report_thrown(ctx, exception.into_value(), LEAD),
      ModuleFailure::Caught(CaughtError::Value(value)) => report_thrown(ctx, value, LEAD),
      ModuleFailure::Caught(CaughtError::Error(error)) => report_error(ctx, &format!("{LEAD}{error}")),
    }
  }
}

/// The entry module's promise rejected (a top-level throw or a rejected
/// top-level `await`): reported through the global's `error` event first.
fn entry_rejected<'js>(ctx: Ctx<'js>, err: rquickjs::Value<'js>) {
  report_thrown(&ctx, err, "");
}

/// Attach a rejection handler to the entry module promise so a rejection is
/// reported even when it occurs after a top-level `await`. At that point the
/// promise is still pending when `eval`/`eval_source` returns, so inspecting its
/// state once is not enough: a later rejection (for example a synchronous throw
/// from `serve()` running after an awaited import) would otherwise be swallowed
/// and the process would exit cleanly with no diagnostic. The handler also fires
/// for an already-rejected promise, since `then` schedules it as a microtask the
/// run loop drains. The engine's own promises of the module's evaluation are
/// handled by then, so the rejection log holds only the app's: a top-level
/// throw is reported once, and an app's rejection of the same value
/// (`Promise.reject(e); throw e`) is still its own report
/// (flux/tests/promises.rs).
fn report_rejection<'js>(ctx: &Ctx<'js>, promise: rquickjs::Promise<'js>) {
  use rquickjs::function::{MutFn, This};
  use rquickjs::{Function, Undefined};

  let on_rejected = match Function::new(ctx.clone(), MutFn::from(entry_rejected)) {
    Ok(f) => f,
    Err(e) => {
      ctx.logger().error(&format!("failed to build rejection handler: {e}"));
      return;
    }
  };

  let then = match promise.then() {
    Ok(then) => then,
    Err(e) => {
      ctx.logger().error(&format!("failed to attach rejection handler: {e}"));
      return;
    }
  };
  if let Err(e) = then.call::<_, ()>((This(promise), Undefined, on_rejected)) {
    ctx.logger().error(&format!("failed to attach rejection handler: {e}"));
  }
}

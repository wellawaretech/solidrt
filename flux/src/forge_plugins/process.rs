use rquickjs::function::MutFn;
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::{Array, Ctx, Exception, Function, JsLifetime, Object, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use tokio::sync::Notify;

use crate::heap::{self, Collection, CollectionCause};
use crate::logger::CtxLogger;
use crate::plugins::events::{add_listener, emit_event, has_listeners, remove_listener};
use crate::plugins::marshal::{define_element, define_field, or_null, whole_number, OptArg};
use forge::process::{
  alive, arch, descendants, env_vars, exec_path, exit, home_dir, ignored_at_start, kill, pid, platform, rss, sigkill,
  Sendable, SignalStream,
};

// flux:process - process-level events. The first such surface flux owns on top
// of its own event bus (register_listener + emit_event), separate from the UI
// event surface a host like lattice provides. Currently just OS signals:
//
//   import { on } from "flux:process"
//   on("SIGINT", (sig) => { ... })
//
// A signal listener registered through on/once holds the engine loop alive (via
// the bus keep-alive) so the process waits for the signal; the callback
// receives the signal name. The OS watcher behind a signal is a long-lived
// spawned task, so it is torn down once the signal's last listener is gone
// (a fired once(), or the final unsubscribe followed by a delivery) - otherwise
// it would keep the engine from ever going idle. The OS-specific signal source
// lives in `forge::process::SignalStream`; this layer owns the spawn + bus.

// flux:process also exposes the process argument vector:
//
//   import { argv } from "flux:process"
//
// The host sets it with FluxEngine::builder().userdata(ProcessArgs(...)); when
// unset, argv is an empty array. The contract is app arguments only: no
// executable path, no script slot - argv[0] is the first argument passed to
// the app. Deliberately simpler than Node/Bun's two leading entries, which
// would force filler values in hosts without a script path (packed binaries,
// lattice apps).
#[derive(Clone, JsLifetime, Default)]
pub struct ProcessArgs(#[qjs(skip_trace)] pub Vec<String>);

// flux:process also exposes the host OS and CPU architecture (platform/arch) and
// current-process memory usage (Node/Bun parity):
//
//   import { platform, arch, memoryUsage, collectGarbage } from "flux:process"
//   memoryUsage()    // { rss, heapUsed, collections }: the process's resident
//                    // set and this engine's heap, in bytes, and what its
//                    // garbage collections did (crate::heap)
//   collectGarbage() // { cause: "app", ms, freedBytes }: collect now
//
// Node returns { rss, heapTotal, heapUsed, external, arrayBuffers }. A
// companion cpuUsage() is deferred until we settle on a portable user/system
// CPU-time split (getrusage / GetProcessTimes).
fn memory_usage(ctx: Ctx<'_>) -> rquickjs::Result<Object<'_>> {
  let obj = Object::new(ctx.clone())?;
  let heap = heap::stats(&ctx);
  define_field(&obj, "rss", rss() as f64)?;
  define_field(&obj, "heapUsed", heap.used_bytes as f64)?;
  let collections = Object::new(ctx.clone())?;
  define_field(&collections, "count", heap.collections)?;
  define_field(&collections, "totalMs", heap.total_ms)?;
  define_field(&collections, "maxMs", heap.max_ms)?;
  let last = heap.last.map(|last| collection_object(&ctx, last)).transpose()?;
  define_field(&collections, "last", or_null(&ctx, last)?)?;
  define_field(&obj, "collections", collections)?;
  Ok(obj)
}

fn collect_garbage(ctx: Ctx<'_>) -> rquickjs::Result<Object<'_>> {
  collection_object(&ctx, heap::collect(&ctx, CollectionCause::App))
}

fn collection_object<'js>(ctx: &Ctx<'js>, collection: Collection) -> rquickjs::Result<Object<'js>> {
  let obj = Object::new(ctx.clone())?;
  define_field(&obj, "cause", collection.cause.name())?;
  define_field(&obj, "ms", or_null(ctx, collection.measured.map(|m| m.ms))?)?;
  define_field(&obj, "freedBytes", or_null(ctx, collection.measured.map(|m| m.freed_bytes as f64))?)?;
  Ok(obj)
}

// flux:process also exposes the user's home directory, the running
// executable, a portable kill and a liveness probe:
//
//   import { homedir, execPath, kill, alive, descendants } from "flux:process"
//   homedir()  // "/home/me", or null when the environment names none
//   execPath   // "/opt/solidrt/solidrt-go", or null when the OS cannot say
//   kill(pid)  // true when the process was terminated (SIGKILL / TerminateProcess)
//   alive(pid) // true while a process with that id exists
//   descendants(pid, startedAt?) // [{ pid, name, startedAt, guard }]: what pid started, theirs included
//
// homedir names the one path a tool needs first (the machine-wide ~/.solidrt
// state) without spelling the HOME/USERPROFILE split. execPath is what a dev
// tool spawns to get another instance of the runtime it runs in (a value,
// snapshotted at evaluation like pid: the executable does not move). In a
// packed app it is the app itself, so spawning it launches that app, not a
// bare runtime. kill takes a pid only - no signal argument - matching the portable
// contract of Child.kill in flux:subprocess. alive is the "signal 0" idiom
// with its own name: a registry reader asks it before trusting a record.
fn homedir_impl(ctx: Ctx<'_>) -> rquickjs::Result<Value<'_>> {
  or_null(&ctx, home_dir())
}

/// The pid an app passes to `kill`/`alive`/`descendants` (`api`): a whole
/// number an OS pid can be, never truncated (1.5 is not pid 1).
fn pid_arg(ctx: &Ctx<'_>, value: Value<'_>, api: &str) -> rquickjs::Result<u32> {
  match value.as_number().and_then(whole_number).map(u32::try_from) {
    Some(Ok(pid)) => Ok(pid),
    _ => Err(Exception::throw_type(ctx, &format!("{api}: pid must be a process id (a whole number, 0 or more)"))),
  }
}

/// An optional start time an app passes to `kill`/`alive` (`api`), as
/// `descendants` reports it: a whole number of milliseconds, 0 or more.
fn started_at_arg<'js>(ctx: &Ctx<'js>, value: OptArg<Value<'js>>, api: &str) -> rquickjs::Result<Option<u64>> {
  let Some(value) = value.0.filter(|value| !value.is_undefined()) else {
    return Ok(None);
  };
  match value.as_number().and_then(whole_number) {
    Some(ms) if ms >= 0 => Ok(Some(ms as u64)),
    _ => Err(Exception::throw_type(
      ctx,
      &format!("{api}: startedAt must be a start time as descendants() reports it (whole milliseconds)"),
    )),
  }
}

// kill(pid, { startedAt?, signal? }): `signal` is a name of
// SENDABLE_SIGNALS this platform can send (SIGKILL when absent); options of
// undefined or null are none given, as Web IDL takes an options dictionary.
fn kill_impl<'js>(ctx: Ctx<'js>, pid: Value<'js>, options: OptArg<Value<'js>>) -> rquickjs::Result<bool> {
  let pid = pid_arg(&ctx, pid, "kill")?;
  let throw = |message: &str| Exception::throw_type(&ctx, &format!("kill: {message}"));
  let (started_at, signal) = match options.0 {
    None => (None, sigkill()),
    Some(value) => {
      let Some(options) = value.into_object() else {
        return Err(throw("the options must be an object"));
      };
      let started_at = started_at_arg(&ctx, OptArg(Some(options.get("startedAt")?)), "kill")?;
      let signal: Value<'js> = options.get("signal")?;
      let signal = match signal.is_undefined() {
        true => sigkill(),
        false => match signal.as_string().map(|name| name.to_string()).transpose()? {
          Some(name) => Sendable::parse(&name).map_err(|message| throw(&message))?,
          None => return Err(throw("signal must be a signal name such as \"SIGTERM\"")),
        },
      };
      (started_at, signal)
    }
  };
  Ok(kill(pid, started_at, signal))
}

fn alive_impl<'js>(ctx: Ctx<'js>, pid: Value<'js>, started_at: OptArg<Value<'js>>) -> rquickjs::Result<bool> {
  let pid = pid_arg(&ctx, pid, "alive")?;
  Ok(alive(pid, started_at_arg(&ctx, started_at, "alive")?))
}

// ignoredAtStart(signal) says whether the process was started with the
// signal ignored (a `nohup` SIGHUP), or null where the platform cannot say:
// what a tool reads before it subscribes, to honour that.
fn ignored_at_start_impl<'js>(ctx: Ctx<'js>, signal: String) -> rquickjs::Result<Value<'js>> {
  let ignored =
    ignored_at_start(&signal).map_err(|message| Exception::throw_type(&ctx, &format!("ignoredAtStart: {message}")))?;
  or_null(&ctx, ignored)
}

// descendants(pid) lists what a process started, and what those started, as
// `{ pid, name, startedAt, guard }` objects, parents first (forge::process::descendants): what a
// tool that ends stops beside its own children, a child's children included.
fn descendants_impl<'js>(
  ctx: Ctx<'js>,
  pid: Value<'js>,
  started_at: OptArg<Value<'js>>,
) -> rquickjs::Result<Array<'js>> {
  let pid = pid_arg(&ctx, pid, "descendants")?;
  let started_at = started_at_arg(&ctx, started_at, "descendants")?;
  let list = Array::new(ctx.clone())?;
  for (i, descendant) in descendants(pid, started_at).into_iter().enumerate() {
    let entry = Object::new(ctx.clone())?;
    define_field(&entry, "pid", descendant.pid)?;
    define_field(&entry, "name", descendant.name)?;
    define_field(&entry, "startedAt", descendant.started_at as f64)?;
    define_field(&entry, "guard", descendant.guard)?;
    define_element(&list, i, entry)?;
  }
  Ok(list)
}

// flux:process also ends the process:
//
//   import { exit } from "flux:process"
//   exit(1)
//
// Node's process.exit, for the command line tool that is done or has
// failed: the process ends inside the call with that status (0 when none is
// given), nothing pending runs, and what was printed is flushed. The status
// is what every OS carries, an integer in 0..255. The engine's shutdown
// hooks run first, as they do when a script ends by itself.
//
// Ending the process is the host's to allow: it sets ProcessExit with
// FluxEngine::builder().userdata(ProcessExit), which the command line
// binaries do. Anywhere else the call throws: a host with a life cycle of
// its own (a windowed app and its quit hooks) ends its app its own way, and
// an isolate is not the process.
#[derive(Clone, JsLifetime)]
pub struct ProcessExit;

fn exit_impl(ctx: Ctx<'_>, code: OptArg<f64>) -> rquickjs::Result<()> {
  if ctx.userdata::<ProcessExit>().is_none() {
    return Err(Exception::throw_message(
      &ctx,
      "exit: this host does not end through flux:process (it is for a command line script; an app ends through its host, an isolate by returning)",
    ));
  }
  let code = code.0.unwrap_or(0.0);
  if code.fract() != 0.0 || !(0.0..=f64::from(u8::MAX)).contains(&code) {
    return Err(Exception::throw_message(&ctx, &format!("exit: code {code} is not an integer in 0..255")));
  }
  crate::engine::run_shutdown_hooks(&ctx, &ctx.logger());
  exit(code as u8)
}

// flux:process also exposes the environment:
//
//   import { env } from "flux:process"
//   env.SOLIDRT_HOME  // the value, or undefined
//
// A plain object snapshotted when the module is evaluated (Node's process.env
// is live and writable; a dev tool reads its environment once at startup, so
// the snapshot is the whole contract).
fn env_object<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
  let env = Object::new(ctx.clone())?;
  for (name, value) in env_vars() {
    define_field(&env, name.as_str(), value.as_str())?;
  }
  Ok(env)
}

// Signals that already have an OS watcher installed for this context, so
// repeated on()/once() calls do not spawn duplicate watchers, each with the
// wakeup that tells the watcher to stop. A watcher removes its own entry when
// it stops, so a later subscribe reinstalls it.
#[derive(Clone, rquickjs::JsLifetime, Default)]
struct InstalledSignals(#[qjs(skip_trace)] Rc<RefCell<HashMap<String, Arc<Notify>>>>);

pub struct ProcessModule;

impl ModuleDef for ProcessModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare("on")?;
    decl.declare("once")?;
    decl.declare("argv")?;
    decl.declare("platform")?;
    decl.declare("arch")?;
    decl.declare("memoryUsage")?;
    decl.declare("collectGarbage")?;
    decl.declare("pid")?;
    decl.declare("homedir")?;
    decl.declare("execPath")?;
    decl.declare("kill")?;
    decl.declare("alive")?;
    decl.declare("descendants")?;
    decl.declare("ignoredAtStart")?;
    decl.declare("env")?;
    decl.declare("exit")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    let _ = ctx.store_userdata(InstalledSignals::default());
    exports.export("on", Function::new(ctx.clone(), on_impl)?)?;
    exports.export("once", Function::new(ctx.clone(), once_impl)?)?;

    let argv = Array::new(ctx.clone())?;
    if let Some(args) = ctx.userdata::<ProcessArgs>() {
      for (i, arg) in args.0.iter().enumerate() {
        define_element(&argv, i, arg.as_str())?;
      }
    }
    exports.export("argv", argv)?;
    exports.export("platform", platform())?;
    exports.export("arch", arch())?;
    exports.export("memoryUsage", Function::new(ctx.clone(), memory_usage)?)?;
    exports.export("collectGarbage", Function::new(ctx.clone(), collect_garbage)?)?;
    exports.export("pid", pid())?;
    exports.export("homedir", Function::new(ctx.clone(), homedir_impl)?)?;
    exports.export("execPath", or_null(ctx, exec_path())?)?;
    exports.export("kill", Function::new(ctx.clone(), kill_impl)?)?;
    exports.export("alive", Function::new(ctx.clone(), alive_impl)?)?;
    exports.export("descendants", Function::new(ctx.clone(), descendants_impl)?)?;
    exports.export("ignoredAtStart", Function::new(ctx.clone(), ignored_at_start_impl)?)?;
    exports.export("env", env_object(ctx)?)?;
    exports.export("exit", Function::new(ctx.clone(), exit_impl)?)?;
    Ok(())
  }
}

fn on_impl<'js>(ctx: Ctx<'js>, signal: String, callback: Function<'js>) -> rquickjs::Result<Function<'js>> {
  subscribe(ctx, signal, callback, false)
}

fn once_impl<'js>(ctx: Ctx<'js>, signal: String, callback: Function<'js>) -> rquickjs::Result<Function<'js>> {
  subscribe(ctx, signal, callback, true)
}

// Register on the bus and hand JS an unsubscribe that captures only the
// signal name and the listener id (never a JS value: one captured in a native
// closure still alive at teardown is never released, and the runtime asserts
// on it). Removing the last listener wakes the watcher so it stops and an
// engine whose only remaining work was the watcher can go idle; without that
// wakeup the watcher would only notice on the signal's next delivery.
fn subscribe<'js>(
  ctx: Ctx<'js>,
  signal: String,
  callback: Function<'js>,
  once: bool,
) -> rquickjs::Result<Function<'js>> {
  ensure_watcher(&ctx, &signal);
  let id = add_listener(&ctx, signal.clone(), callback, once);
  let unsubscribe = Function::new(ctx.clone(), {
    let signal = signal.clone();
    MutFn::from(move |ctx: Ctx<'_>| {
      if remove_listener(&ctx, &signal, id) {
        stop_watcher(&ctx, &signal);
      }
    })
  });
  // A failure building the unsubscribe (an engine at its memory limit) rolls
  // the registration back, so the script's throw leaves no standing listener
  // or watcher it has no way to stop.
  if unsubscribe.is_err() && remove_listener(&ctx, &signal, id) {
    stop_watcher(&ctx, &signal);
  }
  unsubscribe
}

// Wake the watcher for `signal` so it stops; a no-op when none is installed.
fn stop_watcher(ctx: &Ctx<'_>, signal: &str) {
  let installed = ctx.userdata::<InstalledSignals>().expect("installed signals userdata");
  let notify = installed.0.borrow().get(signal).cloned();
  if let Some(notify) = notify {
    notify.notify_one();
  }
}

// Installs a once-per-context OS watcher for `signal` that emits the signal name
// through the event bus on each delivery, stopping when the signal has no more
// listeners. The OS source (and the unix vs non-unix split) lives in
// `forge::process::SignalStream`; an unopenable signal (unknown name, unsupported
// on this platform, install failure) logs and installs nothing.
fn ensure_watcher(ctx: &Ctx<'_>, signal: &str) {
  let installed = ctx.userdata::<InstalledSignals>().expect("installed signals userdata");
  if installed.0.borrow().contains_key(signal) {
    return;
  }
  let mut stream = match SignalStream::open(signal) {
    Ok(stream) => stream,
    Err(msg) => {
      ctx.logger().error(&format!("[flux:process] {msg}"));
      return;
    }
  };
  let stop = Arc::new(Notify::new());
  installed.0.borrow_mut().insert(signal.to_string(), stop.clone());

  let name = signal.to_string();
  let ctx_cb = ctx.clone();
  ctx.spawn(async move {
    loop {
      // Deliveries and the last unsubscribe both end the wait; only the
      // former dispatches. A listener added since the wakeup (off() then
      // on() in one tick) keeps the watcher: it is the one ensure_watcher
      // saw as installed.
      let delivered = tokio::select! {
        got = stream.recv() => got,
        _ = stop.notified() => {
          if has_listeners(&ctx_cb, &name) {
            continue;
          }
          false
        }
      };
      if !delivered {
        break;
      }
      emit_event(&ctx_cb, &name, name.clone());
      // A fired once() listener is pruned by the bus; if no listeners remain,
      // stop watching so the engine can go idle.
      if !has_listeners(&ctx_cb, &name) {
        break;
      }
    }
    if let Some(installed) = ctx_cb.userdata::<InstalledSignals>() {
      installed.0.borrow_mut().remove(&name);
    }
  });
}

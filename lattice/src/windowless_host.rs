//! The windowless host: the app's background entry run in its own flux
//! engine (okf/design/platform-layering.md, "Windowless run mode").
//!
//! `run_engine` is the engine alone: a second QuickJS runtime on the
//! calling thread (a current-thread tokio runtime), the non-GUI modules
//! only (`sol:events`, `sol:app` and the flux modules; no `sol:render`,
//! `sol:dev`, `sol:apps` or `sol:test`), the run's `wake` events (the
//! wake's own, then one per scheduled fire) emitted plain once the entry's
//! top level has run, then the `wake` listeners dropped (the source has
//! ended: they hold the engine no longer), ended by idleness, `exit()`, the
//! deadline or a stop. Timers run on wall time, as in headless flux. It uses whatever `ore::Platform` the process holds and
//! never the pump, so the GUI host runs it too (`wake::deliver_under_gui`).
//! `run` is the host: it holds the platform lease, owns `ore::Platform`,
//! pumps `wait_windowless` on its own thread, and runs `run_engine` beside
//! it on `sol-bg`; on the desktop its engine is the one a wake during the
//! run reaches (`wake::deliver`: a timer's scheduled fire). No alloy. Nothing here
//! names a platform.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use flux::{FluxEngine, FluxEngineBuilder};

use crate::plugins;
use crate::storage::{self, Storage, StorageSpec};
use crate::wake::{self, Holder, Wake};
use crate::{AppSource, Program};

/// How long a background run may take when its platform entry sets no
/// budget of its own: the command line's `--deadline` default and the runs
/// under the GUI host. A run still holding work then ends anyway.
pub(crate) const DEFAULT_DEADLINE: Duration = Duration::from_secs(30);
/// How long one pump wait blocks at most. The engine thread's end and the
/// activity's stop (`wake::on_windowless_stop`) wake the pump at once; this
/// bounds what has no wake: SDL's quit signal flag and SDL's other work
/// that runs only in its pump (audio and camera device changes). It also
/// times `ENGINE_STOP_WAIT`.
const PUMP_WAIT: Duration = Duration::from_millis(100);
/// How long the pump thread waits for the engine thread after the stop was
/// requested before it gives up and ends the run with it still running (a
/// wedged JS thread; the watchdog's interrupt normally ends it within
/// `IN_FLIGHT_REPORT_WAIT` and one QuickJS check).
const ENGINE_STOP_WAIT: Duration = Duration::from_millis(500);
/// How long a run cut short (the deadline, a stop) waits for its engine to
/// report what it still had in flight, for the log line, before its JS is
/// interrupted: the bound for JS that never yields. A run that ends sooner
/// ends this wait with it.
pub(crate) const IN_FLIGHT_REPORT_WAIT: Duration = Duration::from_millis(100);

/// The stop of a background run, and the signal its watchdog waits on:
/// `request` sets it and wakes the watchdog at once, and the run's end
/// wakes the watchdog through it too (`run_engine`). Runs may share one, one
/// after the other (the GUI host's): each of their watchdogs re-checks its
/// own run on a wake.
pub(crate) struct RunStop {
  requested: Mutex<bool>,
  changed: Condvar,
  // A test's report wait in place of `IN_FLIGHT_REPORT_WAIT`.
  #[cfg(test)]
  report_wait: Duration,
  // How the last watchdog on this stop ended.
  #[cfg(test)]
  watch_end: Mutex<Option<WatchEnd>>,
}

/// How a run's watchdog ended (a test observable, `RunStop::watch_end`).
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WatchEnd {
  /// The run was over before a cut.
  Uncut,
  /// The run was cut, and was over before the report wait ran out.
  OverInReport,
  /// The run was cut and the report wait ran out: its JS was interrupted.
  Interrupted,
}

impl RunStop {
  pub(crate) fn new() -> RunStop {
    RunStop {
      requested: Mutex::new(false),
      changed: Condvar::new(),
      #[cfg(test)]
      report_wait: IN_FLIGHT_REPORT_WAIT,
      #[cfg(test)]
      watch_end: Mutex::new(None),
    }
  }

  /// A stop whose runs' watchdogs give the engine `report_wait` to report.
  #[cfg(test)]
  pub(crate) fn with_report_wait(report_wait: Duration) -> RunStop {
    RunStop { report_wait, ..RunStop::new() }
  }

  /// How the last watchdog on this stop ended, once one has.
  #[cfg(test)]
  pub(crate) fn watch_end(&self) -> Option<WatchEnd> {
    *self.watch_end.lock().unwrap_or_else(PoisonError::into_inner)
  }

  // Record how a watchdog on this stop ended (see `watch_end`).
  #[cfg(test)]
  fn watch_ended(&self, end: WatchEnd) {
    *self.watch_end.lock().unwrap_or_else(PoisonError::into_inner) = Some(end);
  }

  // How long a cut run's watchdog gives the engine to report.
  fn report_wait(&self) -> Duration {
    #[cfg(test)]
    {
      self.report_wait
    }
    #[cfg(not(test))]
    {
      IN_FLIGHT_REPORT_WAIT
    }
  }

  /// Stop the runs of this stop, and wake their watchdogs.
  pub(crate) fn request(&self) {
    let mut requested = self.lock();
    if !*requested {
      *requested = true;
      self.changed.notify_all();
    }
  }

  /// Let the next run of this stop proceed (the GUI host's lease).
  pub(crate) fn clear(&self) {
    *self.lock() = false;
  }

  /// Whether the stop was requested.
  pub(crate) fn requested(&self) -> bool {
    *self.lock()
  }

  // Wake every watchdog waiting on this stop: a run of it changed state
  // (it is over). Under the lock, so a watchdog between its check and its
  // wait does not miss it.
  fn signal(&self) {
    let _requested = self.lock();
    self.changed.notify_all();
  }

  fn lock(&self) -> MutexGuard<'_, bool> {
    self.requested.lock().unwrap_or_else(PoisonError::into_inner)
  }

  // Wait on the stop's signal, `timeout` at most.
  fn wait<'a>(&self, requested: MutexGuard<'a, bool>, timeout: Duration) -> MutexGuard<'a, bool> {
    self.changed.wait_timeout(requested, timeout).unwrap_or_else(PoisonError::into_inner).0
  }
}

/// One background run: the entry, the wake it handles, its budget, the
/// capabilities the app's project left out, the argument vector
/// (`flux:process` argv), and whether its engine takes the wakes that
/// arrive during the run (`wake::deliver`): the desktop `--windowless` run,
/// which owns the platform; not a run under the GUI host, nor Android's,
/// where a broadcast during a run is refused and redelivered once it ends.
pub(crate) struct WindowlessRun {
  pub entry: AppSource,
  pub wake: Wake,
  pub deadline: Duration,
  pub declared: crate::manifest::Declared,
  pub args: Vec<String>,
  pub own_platform: bool,
}

/// How a background run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowlessOutcome {
  /// The engine had nothing pending any more.
  Ended,
  /// The entry called `exit()`.
  Exited,
  /// An uncaught error was reported.
  Failed,
  /// The deadline cut it short.
  Deadline,
  /// A stop cut it short (the activity starting, a quit, the GUI host's
  /// end).
  Stopped,
}

impl WindowlessOutcome {
  /// The command line's exit code: 0 ended on its own or by `exit()`, 1 an
  /// uncaught error, 3 the deadline; a stop is no failure of the run.
  pub(crate) fn exit_code(self) -> i32 {
    match self {
      WindowlessOutcome::Ended | WindowlessOutcome::Exited | WindowlessOutcome::Stopped => 0,
      WindowlessOutcome::Failed => 1,
      WindowlessOutcome::Deadline => 3,
    }
  }
}

// Why a run was cut short, as the watchdog records it.
const CUT_NONE: u8 = 0;
const CUT_DEADLINE: u8 = 1;
const CUT_STOP: u8 = 2;

/// The engine alone, on the calling thread, which it blocks until the run
/// ends; the caller holds a `Platform` (see the module doc). The calling
/// thread must come from `flux::engine_thread` with `crate::JS_STACK_SIZE`,
/// as the sol-bg spawns do, or deep recursion aborts the process. `install`
/// applies the program's modules to the builder; `stop` is the run's
/// external stop, read and waited on, never cleared, here.
pub(crate) fn run_engine(
  run: &WindowlessRun,
  storage: Option<&'static Storage>,
  install: &dyn Fn(FluxEngineBuilder) -> FluxEngineBuilder,
  stop: Arc<RunStop>,
) -> WindowlessOutcome {
  let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
    Ok(runtime) => runtime,
    Err(e) => {
      log::error!("[sol] the background run could not start its runtime: {e}");
      return WindowlessOutcome::Failed;
    }
  };
  // The engine's kill switch (exit(), and a cut once its report is in),
  // what exit() asked for, whether an uncaught error was reported, why the
  // watchdog cut the run, and whether the run is over.
  let interrupt = Arc::new(AtomicBool::new(false));
  let exited = Arc::new(AtomicBool::new(false));
  let failed = Arc::new(AtomicBool::new(false));
  let cut = Arc::new(AtomicU8::new(CUT_NONE));
  // Tells the engine loop of the cut at once (`notify_one` keeps it when
  // the loop is not waiting yet).
  let cut_signal = Arc::new(tokio::sync::Notify::new());
  let over = Arc::new(AtomicBool::new(false));
  // Whether the entry's top level ran to its end, its fires handed out.
  let top_level_ran = Arc::new(AtomicBool::new(false));

  // The watchdog: JS that never yields cannot see a deadline from its own
  // thread, so the deadline and the stop are waited for here, on a thread
  // of their own, in one wait on the stop's signal with the deadline as its
  // timeout; the run's end wakes it too. It records the cut and tells the
  // engine loop, gives the engine `IN_FLIGHT_REPORT_WAIT` to report what
  // was in flight (a run that ends meanwhile ends that wait), then
  // interrupts its JS.
  let watchdog = {
    let (interrupt, cut, cut_signal, over, stop) =
      (interrupt.clone(), cut.clone(), cut_signal.clone(), over.clone(), stop.clone());
    let deadline = Instant::now() + run.deadline;
    std::thread::Builder::new().name("sol-bg-watch".to_string()).spawn(move || {
      let mut requested = stop.lock();
      let reason = loop {
        if over.load(Ordering::Acquire) {
          #[cfg(test)]
          stop.watch_ended(WatchEnd::Uncut);
          return;
        }
        if *requested {
          break CUT_STOP;
        }
        let now = Instant::now();
        if now >= deadline {
          break CUT_DEADLINE;
        }
        requested = stop.wait(requested, deadline - now);
      };
      cut.store(reason, Ordering::Release);
      cut_signal.notify_one();
      let report_until = Instant::now() + stop.report_wait();
      loop {
        if over.load(Ordering::Acquire) {
          #[cfg(test)]
          stop.watch_ended(WatchEnd::OverInReport);
          return;
        }
        let now = Instant::now();
        if now >= report_until {
          break;
        }
        requested = stop.wait(requested, report_until - now);
      }
      drop(requested);
      interrupt.store(true, Ordering::Relaxed);
      #[cfg(test)]
      stop.watch_ended(WatchEnd::Interrupted);
    })
  };
  let watchdog = match watchdog {
    Ok(handle) => handle,
    Err(e) => {
      log::error!("[sol] the background run could not start its watchdog: {e}");
      return WindowlessOutcome::Failed;
    }
  };

  let builder = FluxEngine::builder()
    .stack_size(crate::JS_STACK_SIZE)
    .user_agent(format!("SolidRT/{}", crate::VERSION))
    .isolate_resolver(flux::resolve_isolate_from_assets)
    .interrupt_flag(interrupt.clone())
    .logger(|level, _, msg| match level {
      flux::LogLevel::Debug => log::debug!("{msg}"),
      flux::LogLevel::Log => log::info!("{msg}"),
      flux::LogLevel::Warn => log::warn!("{msg}"),
      flux::LogLevel::Error => log::error!("{msg}"),
    });
  let builder = {
    let (failed, interrupt) = (failed.clone(), interrupt.clone());
    // The interruption that ends a cut or exited run is no error of the
    // app's.
    builder.on_uncaught(move |_| {
      if !interrupt.load(Ordering::Relaxed) {
        failed.store(true, Ordering::Relaxed);
      }
    })
  };
  // The app's cache dir: beside the data sandbox storage anchored.
  let builder = match storage.and_then(|store| store.data_dir.parent()) {
    Some(app_dir) => builder.cache_dir(app_dir.join(storage::CACHE_DIR)),
    None => builder,
  };
  let builder = builder
    .module("sol:events", plugins::events::SolEventsModule)
    .module("sol:app", plugins::app::SolAppModule)
    .userdata(flux::ProcessArgs(run.args.clone()));
  // exit() ends the run; background() and the runtime policies (the frame
  // pacing, the cadence hold, the snapshot raster budget) mean nothing
  // without a window: their setters validate and do nothing.
  let builder = {
    let (exited, interrupt) = (exited.clone(), interrupt.clone());
    builder.plugin(move |ctx| {
      let (exited, interrupt) = (exited.clone(), interrupt.clone());
      plugins::app::install(
        &ctx,
        plugins::app::AppControl::new(plugins::app::AppControlInner {
          exit: Box::new(move || {
            exited.store(true, Ordering::Relaxed);
            interrupt.store(true, Ordering::Relaxed);
          }),
          background: Box::new(|| {}),
          set_cadence_hold: Box::new(|_| None),
          reset_cadence_hold: Box::new(|| {}),
          set_frame_pacing: Box::new(|_| None),
          set_snapshot_raster_budget: Box::new(|_| None),
          set_power_preference: Box::new(|_| None),
          garbage_collection: Box::new(|| crate::policy::DEFAULT_GARBAGE_COLLECTION),
          set_garbage_collection: Box::new(|_| None),
        }),
      );
    })
  };
  let builder = install(builder);
  let builder = {
    let declared = run.declared.clone();
    builder.plugin(move |ctx| declared.install(&ctx))
  };
  let engine = builder.build();
  let exec = engine.exec_handle();
  if run.own_platform {
    wake::set_windowless_engine(exec.clone());
  }

  let local = tokio::task::LocalSet::new();
  let ended_by = runtime.block_on(local.run_until(async {
    let code = match &run.entry {
      AppSource::Text(source) => flux::ModuleCode::Source(source.clone()),
      AppSource::Bytecode(bytes) => flux::ModuleCode::Bytecode(bytes.clone()),
    };
    // Once the entry's top level has run (a subscriber anywhere in it,
    // after a top-level await too, is in place), the run's `wake` events
    // reach the top-level subscribers, one plain event each: the wake's
    // own, then one per fire. Then the source has ended for good: the
    // listeners are dropped, so they hold the engine no longer and the run
    // ends when the work the handlers started is done. A late subscriber
    // holds the run again, which is how a desktop run waits for a timer's
    // fire. A desktop run's own fires that came in during the top level
    // (requeued, no listener yet) ride this run too, when the entry
    // listens. Not under the GUI host, whose own engine takes the queue.
    let wake_of_run = run.wake.clone();
    let own_platform = run.own_platform;
    let top_level_ran = top_level_ran.clone();
    let wake_delivered = move |ctx: flux::rquickjs::Ctx<'_>, _: flux::rquickjs::Object<'_>| {
      top_level_ran.store(true, Ordering::Relaxed);
      wake::emit_wake(&ctx, &wake_of_run);
      if own_platform && flux::has_listeners(&ctx, wake::WAKE_EVENT) {
        wake::emit_fires(&ctx, &ore::wake::take_pending());
      }
      flux::clear_listeners(&ctx, wake::WAKE_EVENT);
    };
    let eval = engine.eval_module_or(flux::ENTRY_MODULE.to_string(), code, wake_delivered, |_| {});
    tokio::pin!(eval);
    // The tick reads `exited`; the watchdog's signal brings the cut at once.
    let mut tick = tokio::time::interval(crate::HOOK_TIMER_PUMP);
    loop {
      tokio::select! {
        _ = &mut eval => return CUT_NONE,
        _ = tick.tick() => {}
        _ = cut_signal.notified() => {}
      }
      if exited.load(Ordering::Relaxed) {
        return CUT_STOP;
      }
      let reason = cut.load(Ordering::Acquire);
      if reason != CUT_NONE {
        // The entry may end on its own while the report is asked for:
        // then it ended, it was not cut.
        let ended = report_in_flight(&exec, &mut eval).await;
        return if ended { CUT_NONE } else { reason };
      }
    }
  }));
  drop(local);
  flux::end_runtime(runtime, flux::RUNTIME_END_WAIT);
  if run.own_platform {
    wake::clear_windowless_engine();
  }
  // A run cut (a stop, the deadline, exit() or an error) before its top
  // level ended never handed its scheduled fires out: they wait for the next
  // run or host. A repeated fire beats a lost one.
  if !top_level_ran.load(Ordering::Relaxed) && !run.wake.fires.is_empty() {
    log::info!(
      "[sol] the background run ended before its top level did; its {} scheduled fires wait",
      run.wake.fires.len()
    );
    ore::wake::requeue(run.wake.fires.clone());
  }
  interrupt.store(true, Ordering::Relaxed);
  // Over, then the signal: a watchdog in either of its waits ends now.
  over.store(true, Ordering::Release);
  stop.signal();
  if watchdog.join().is_err() {
    log::error!("[sol] the background run's watchdog panicked");
  }
  if exited.load(Ordering::Relaxed) {
    WindowlessOutcome::Exited
  } else if failed.load(Ordering::Relaxed) {
    WindowlessOutcome::Failed
  } else {
    match ended_by {
      CUT_DEADLINE => WindowlessOutcome::Deadline,
      CUT_STOP => WindowlessOutcome::Stopped,
      _ => WindowlessOutcome::Ended,
    }
  }
}

// Log what the engine still held when its run was cut, asked for while its
// loop keeps running (bounded by IN_FLIGHT_REPORT_WAIT: JS that never yields
// answers nothing). True when the entry ended on its own meanwhile.
async fn report_in_flight(exec: &flux::ExecHandle, eval: &mut (impl std::future::Future<Output = ()> + Unpin)) -> bool {
  let (tx, rx) = tokio::sync::oneshot::channel();
  exec.exec(move |ctx| {
    let _ = tx.send(flux::in_flight(&ctx));
  });
  tokio::select! {
    _ = eval => true,
    answer = tokio::time::timeout(IN_FLIGHT_REPORT_WAIT, rx) => match answer {
      Ok(Ok(kinds)) if !kinds.is_empty() => {
        log::warn!("[sol] the background run was cut with work in flight: {}", flux::describe_in_flight(&kinds));
        false
      }
      Ok(Ok(_)) => false,
      _ => {
        log::warn!("[sol] the background run was cut while its JavaScript was busy");
        false
      }
    },
  }
}

/// Run `run` to its end on this thread (the main thread, or the receiver's
/// thread on Android), after the caller ran `prelude`. Takes the platform
/// lease, builds the platform, anchors storage, runs the engine on `sol-bg`
/// while this thread pumps, drops the platform. The deadline counts from
/// this call, the wait for the lease included. A run that finds the
/// windowless runs stopped for a GUI host to come (`wake::windowless_stopped`)
/// ends at once, `Stopped`, with no platform. Every scheduled fire that waits
/// once storage is anchored rides the run (`run.wake.fires`).
pub(crate) fn run(mut run: WindowlessRun, spec: StorageSpec, program: Program) -> WindowlessOutcome {
  let called = Instant::now();
  let _lease = wake::lease(Holder::Windowless);
  run.deadline = run.deadline.saturating_sub(called.elapsed());
  // Declared after the lease, so a run that never reaches its engine
  // requeues its fires before the lease goes, and the GUI host that takes
  // the lease next finds them.
  let run = Unstarted::new(run);
  if wake::windowless_stopped() {
    log::info!("[sol] Windowless run for {} not started: a window is starting", run.get().wake);
    return WindowlessOutcome::Stopped;
  }
  run_with_platform(run, &spec, program)
}

/// A run not handed to its engine yet: dropped so (a window is starting,
/// the platform or the storage failed, no thread), its scheduled fires go back
/// to ore's queue, the one exit every early return shares. `run_engine`
/// takes over from `take`, and requeues them itself when the run ends
/// before its top level did.
struct Unstarted(Option<WindowlessRun>);

impl Unstarted {
  fn new(run: WindowlessRun) -> Unstarted {
    Unstarted(Some(run))
  }

  fn get(&self) -> &WindowlessRun {
    self.0.as_ref().expect("an unstarted run is there until taken")
  }

  fn get_mut(&mut self) -> &mut WindowlessRun {
    self.0.as_mut().expect("an unstarted run is there until taken")
  }

  fn take(mut self) -> WindowlessRun {
    self.0.take().expect("an unstarted run is taken once")
  }
}

impl Drop for Unstarted {
  fn drop(&mut self) {
    if let Some(run) = self.0.take().filter(|run| !run.wake.fires.is_empty()) {
      log::info!("[sol] Windowless run for {} not run; its {} fires wait", run.wake, run.wake.fires.len());
      ore::wake::requeue(run.wake.fires);
    }
  }
}

fn run_with_platform(mut run: Unstarted, spec: &StorageSpec, program: Program) -> WindowlessOutcome {
  // This run's stop: a quit from the pump, or the windowless runs stopped
  // for a GUI host to come; the engine's watchdog waits on it.
  let stop = Arc::new(RunStop::new());
  // A real platform: sound stays on (a background audio feature needs no
  // change later).
  let mut platform =
    match ore::platform::Platform::init(ore::platform::PlatformConfig { app_id: crate::APP_ID, headless: false }) {
      Ok(platform) => platform,
      Err(e) => {
        log::error!("[sol] the windowless platform could not start: {e}");
        return WindowlessOutcome::Failed;
      }
    };
  // The activity's stop wakes this run's pump, until the slot is emptied:
  // at the run's end, before the platform goes (an early return drops it
  // first, as it is declared after the platform).
  let stop_wake = {
    let waker = platform.waker();
    wake::on_windowless_stop(Arc::new(move || waker.wake()))
  };
  let store = match storage::enter(spec, true) {
    Ok(store) => store,
    Err(e) => {
      log::error!("[sol] {e}");
      return WindowlessOutcome::Failed;
    }
  };
  // The schedule is open (storage::enter): every scheduled fire that waits
  // rides this run.
  run.get_mut().wake.fires.extend(ore::wake::take_pending());
  let label = run.get().wake.to_string();
  log::info!("[sol] Windowless run for {label}");
  let done = Arc::new(AtomicBool::new(false));
  let engine = {
    let (done, waker, stop) = (done.clone(), platform.waker(), stop.clone());
    let modules = program.modules;
    // The guard moves into the thread: a thread that cannot start drops it
    // with its fires requeued.
    flux::engine_thread("sol-bg", crate::JS_STACK_SIZE, move || {
      let run = run.take();
      let outcome = run_engine(&run, store, &|builder| modules.install(builder), stop);
      done.store(true, Ordering::Release);
      waker.wake();
      outcome
    })
  };
  let engine = match engine {
    Ok(handle) => handle,
    Err(e) => {
      log::error!("[sol] the background run could not start its thread: {e}");
      return WindowlessOutcome::Failed;
    }
  };
  let pumped = pump(&done, &stop, |timeout| platform.wait_windowless(timeout));
  drop(stop_wake);
  if pumped == Pumped::Wedged {
    drop(platform);
    return WindowlessOutcome::Stopped;
  }
  let outcome = engine.join().unwrap_or_else(|_| {
    log::error!("[sol] the background run panicked");
    WindowlessOutcome::Failed
  });
  log::info!("[sol] Windowless run for {label} ended: {outcome:?}");
  drop(platform);
  outcome
}

/// How the pump of a windowless run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pumped {
  /// The engine thread ended.
  Ended,
  /// The engine thread did not end within `ENGINE_STOP_WAIT` of the stop.
  Wedged,
}

/// The pump of a windowless run, on the platform's thread, until the
/// engine thread is `done`: `wait` is the platform's `wait_windowless`. A
/// quit sets the run's `stop`, and so do the windowless runs stopped for a
/// GUI host to come (`wake::windowless_stopped`), read before every wait:
/// the first read is after the host set the stop's wake slot, so a stop
/// that came before the slot is not slept through.
pub(crate) fn pump(
  done: &AtomicBool,
  stop: &RunStop,
  mut wait: impl FnMut(Duration) -> Vec<(ore::event::PlatformEvent, Instant)>,
) -> Pumped {
  let mut stopped_at: Option<Instant> = None;
  loop {
    if wake::windowless_stopped() {
      stop.request();
    }
    if stop.requested() {
      let since = *stopped_at.get_or_insert_with(Instant::now);
      if !done.load(Ordering::Acquire) && since.elapsed() >= ENGINE_STOP_WAIT {
        log::warn!(
          "[sol] the background run did not stop within {} ms; ending it with its JavaScript still running",
          ENGINE_STOP_WAIT.as_millis()
        );
        return Pumped::Wedged;
      }
    }
    if done.load(Ordering::Acquire) {
      return Pumped::Ended;
    }
    for (event, _) in wait(PUMP_WAIT) {
      match event {
        ore::event::PlatformEvent::Quit => stop.request(),
        ore::event::PlatformEvent::Visibility { visible } => log::info!("[sol] windowless: app visible {visible}"),
        _ => {}
      }
    }
  }
}

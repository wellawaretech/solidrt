//! The windowless host: the app's background entry run in its own flux
//! engine (okf/design/platform-layering.md, "Windowless run mode").
//!
//! `run_engine` is the engine alone: a second QuickJS runtime on the
//! calling thread (a current-thread tokio runtime), the non-GUI modules
//! only (`sol:events`, `sol:app` and the flux modules; no `sol:render`,
//! `sol:dev`, `sol:apps` or `sol:test`), the wake sticky and its listeners
//! dropped once the entry's top level has run (the source has ended: they
//! hold the engine no longer), ended by idleness, `exit()`, the deadline or
//! a stop. Timers run on wall time, as
//! in headless flux. It uses whatever `ore::Platform` the process holds and
//! never the pump, so the GUI host runs it too (`wake::deliver_under_gui`).
//! `run` is the host: it holds the platform lease, owns `ore::Platform`,
//! pumps `wait_windowless` on its own thread, and runs `run_engine` beside
//! it on `sol-bg`. No alloy. Nothing here names a platform.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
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
/// How long one pump wait blocks before it re-checks the run; the waker
/// cuts it short when the engine thread ends.
const PUMP_WAIT: Duration = Duration::from_millis(100);
/// How long the pump thread waits for the engine thread after the stop was
/// requested before it gives up and ends the run with it still running (a
/// wedged JS thread; the interrupt flag normally ends it within one QuickJS
/// check).
const ENGINE_STOP_WAIT: Duration = Duration::from_millis(500);
/// How long a run cut short (the deadline, a stop) waits for its engine to
/// report what it still had in flight, for the log line, before its JS is
/// interrupted.
const IN_FLIGHT_REPORT_WAIT: Duration = Duration::from_millis(100);

/// One background run: the entry, the wake it handles, its budget, the
/// capabilities the app's project left out, and the argument vector
/// (`flux:process` argv).
pub(crate) struct WindowlessRun {
  pub entry: AppSource,
  pub wake: Wake,
  pub deadline: Duration,
  pub excluded_capabilities: Vec<&'static str>,
  pub args: Vec<String>,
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
/// ends; the caller holds a `Platform` (see the module doc). `install`
/// applies the program's modules to the builder; `stop` is the run's
/// external stop, read, never cleared, here.
pub(crate) fn run_engine(
  run: &WindowlessRun,
  storage: Option<&'static Storage>,
  install: &dyn Fn(FluxEngineBuilder) -> FluxEngineBuilder,
  stop: Arc<AtomicBool>,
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
  let over = Arc::new(AtomicBool::new(false));

  // The watchdog: JS that never yields cannot see a deadline from its own
  // thread, so the deadline and the stop are read here, on a thread of
  // their own. It records the cut, gives the engine a moment to report
  // what was in flight, then interrupts its JS.
  let watchdog = {
    let (interrupt, cut, over, stop) = (interrupt.clone(), cut.clone(), over.clone(), stop.clone());
    let deadline = Instant::now() + run.deadline;
    std::thread::Builder::new().name("sol-bg-watch".to_string()).spawn(move || {
      while !over.load(Ordering::Relaxed) {
        let reason = if stop.load(Ordering::Relaxed) {
          CUT_STOP
        } else if Instant::now() >= deadline {
          CUT_DEADLINE
        } else {
          CUT_NONE
        };
        if reason != CUT_NONE {
          cut.store(reason, Ordering::Relaxed);
          std::thread::sleep(IN_FLIGHT_REPORT_WAIT);
          interrupt.store(true, Ordering::Relaxed);
          return;
        }
        std::thread::sleep(crate::HOOK_TIMER_PUMP);
      }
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
    .logger(|level, msg| match level {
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
  // exit() ends the run; background() and the cadence hold mean nothing
  // without a window.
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
          set_cadence_hold: Box::new(|_| {}),
          reset_cadence_hold: Box::new(|| {}),
        }),
      );
    })
  };
  let builder = install(builder);
  let builder = {
    let excluded = run.excluded_capabilities.clone();
    builder.plugin(move |ctx| {
      for name in &excluded {
        flux::exclude_capability(&ctx, name);
      }
    })
  };
  let engine = builder.build();
  let exec = engine.exec_handle();
  wake::emit(&exec, &run.wake, true);

  let local = tokio::task::LocalSet::new();
  let ended_by = runtime.block_on(local.run_until(async {
    let code = match &run.entry {
      AppSource::Text(source) => flux::ModuleCode::Source(source.clone()),
      AppSource::Bytecode(bytes) => flux::ModuleCode::Bytecode(bytes.clone()),
    };
    // Once the entry's top level has run, the run's one wake has reached
    // its handlers (sticky: at subscribe), and the wake source has ended
    // for good: its listeners are dropped, so they hold the engine no
    // longer and the run ends when the work the handlers started is done.
    let wake_delivered = |ctx: flux::rquickjs::Ctx<'_>, _: flux::rquickjs::Object<'_>| {
      flux::clear_listeners(&ctx, "wake");
    };
    let eval = engine.eval_module_or(flux::ENTRY_MODULE.to_string(), code, wake_delivered, |_| {});
    tokio::pin!(eval);
    let mut tick = tokio::time::interval(crate::HOOK_TIMER_PUMP);
    loop {
      tokio::select! {
        _ = &mut eval => return CUT_NONE,
        _ = tick.tick() => {
          if exited.load(Ordering::Relaxed) {
            return CUT_STOP;
          }
          let reason = cut.load(Ordering::Relaxed);
          if reason != CUT_NONE {
            // The entry may end on its own while the report is asked for:
            // then it ended, it was not cut.
            let ended = report_in_flight(&exec, &mut eval).await;
            return if ended { CUT_NONE } else { reason };
          }
        }
      }
    }
  }));
  interrupt.store(true, Ordering::Relaxed);
  over.store(true, Ordering::Relaxed);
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
/// ends at once, `Stopped`, with no platform.
pub(crate) fn run(mut run: WindowlessRun, spec: StorageSpec, program: Program) -> WindowlessOutcome {
  let called = Instant::now();
  let _lease = wake::lease(Holder::Windowless);
  if wake::windowless_stopped() {
    log::info!("[sol] windowless run for wake \"{}\" not started: a window is starting", run.wake.reason);
    return WindowlessOutcome::Stopped;
  }
  run.deadline = run.deadline.saturating_sub(called.elapsed());
  run_with_platform(run, &spec, program)
}

fn run_with_platform(run: WindowlessRun, spec: &StorageSpec, program: Program) -> WindowlessOutcome {
  // This run's stop: a quit from the pump, or the windowless runs stopped
  // for a GUI host to come; the engine reads it.
  let stop = Arc::new(AtomicBool::new(false));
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
  let store = match storage::enter(spec) {
    Ok(store) => store,
    Err(e) => {
      log::error!("[sol] {e}");
      return WindowlessOutcome::Failed;
    }
  };
  let reason = run.wake.reason.clone();
  log::info!("[sol] windowless run for wake \"{reason}\"");
  let done = Arc::new(AtomicBool::new(false));
  let engine = {
    let (done, waker, stop) = (done.clone(), platform.waker(), stop.clone());
    let modules = program.modules;
    std::thread::Builder::new().name("sol-bg".to_string()).spawn(move || {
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
  let mut stopped_at: Option<Instant> = None;
  while !done.load(Ordering::Acquire) {
    for (event, _) in platform.wait_windowless(PUMP_WAIT) {
      match event {
        ore::event::PlatformEvent::Quit => stop.store(true, Ordering::Relaxed),
        ore::event::PlatformEvent::Visibility { visible } => log::info!("[sol] windowless: app visible {visible}"),
        _ => {}
      }
    }
    if wake::windowless_stopped() {
      stop.store(true, Ordering::Relaxed);
    }
    if stop.load(Ordering::Relaxed) {
      let since = *stopped_at.get_or_insert_with(Instant::now);
      if !done.load(Ordering::Acquire) && since.elapsed() >= ENGINE_STOP_WAIT {
        log::warn!(
          "[sol] the background run did not stop within {} ms; ending it with its JavaScript still running",
          ENGINE_STOP_WAIT.as_millis()
        );
        drop(platform);
        return WindowlessOutcome::Stopped;
      }
    }
  }
  let outcome = engine.join().unwrap_or_else(|_| {
    log::error!("[sol] the background run panicked");
    WindowlessOutcome::Failed
  });
  log::info!("[sol] windowless run for wake \"{reason}\" ended: {outcome:?}");
  drop(platform);
  outcome
}

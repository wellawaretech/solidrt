// flux - run a JS source file via FluxEngine, or (`--test`, in a build
// with the `test` feature) run it as a test file: every test it registers
// in an engine of its own, each result one record line on stdout.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use flux::{FluxEngine, FluxEngineBuilder, LogLevel, ModuleCode, ProcessArgs, ProcessExit};

// "log" and "debug" on stdout, "warn" and "error" on stderr, as Node, Deno
// and Bun print them: a script whose stdout is its result keeps its
// diagnostics off it. Through forge::tty so a line breaks correctly while
// the terminal is in raw mode (flux:tty setRawMode), where a bare "\n"
// would not return the carriage.
fn log_fn(level: LogLevel, msg: &str) {
  match level {
    LogLevel::Debug | LogLevel::Log => forge::tty::write_line(msg),
    LogLevel::Warn | LogLevel::Error => forge::tty::write_error_line(msg),
  }
}

// The builder of one engine. `exit` is whether the program may end the
// process (`exit()` from flux:process): a plain run is the process, so yes;
// a test engine is one of a file's many, and ending the process would end
// the file's run without its closing line, so a test host holds it back as
// a windowed app's engine and the isolates do.
//
// `base` is where `isolate(id)` looks: `<base>/isolates/` on disk for a
// plain run; `None` for a test run, which resolves through the assets mount
// (`--assets`) as the runtime does, since its cwd is the sandbox.
fn engine_builder(base: Option<&Path>, argv: &[String], exit: bool) -> FluxEngineBuilder {
  let builder = FluxEngine::builder().logger(log_fn).userdata(ProcessArgs(argv.to_vec()));
  let builder = match base {
    None => builder.isolate_resolver(flux::resolve_isolate_from_assets),
    Some(base) => {
      let base = base.to_path_buf();
      builder.isolate_resolver(move |id| {
        // Bytecode first, like the lattice resolver: a compiled bundle dir
        // ships isolates/<id>.fluxbc, a source layout isolates/<id>.js.
        let dir = base.join("isolates");
        if let Ok(bytes) = std::fs::read(dir.join(format!("{id}.fluxbc"))) {
          return Ok(ModuleCode::Bytecode(bytes));
        }
        let file = dir.join(format!("{id}.js"));
        std::fs::read_to_string(&file)
          .map(ModuleCode::Source)
          .map_err(|e| format!("isolate '{id}': cannot read {}: {e}", file.display()))
      })
    }
  };
  if exit {
    builder.userdata(ProcessExit)
  } else {
    builder
  }
}

// The engine runs on a thread of its own, its native stack sized for the
// engine's JS call-stack limit (the default one): the main thread's stack is
// the platform's (1 MiB on Windows), with no room for that limit. A panic on
// it ends the process as a panic on the main thread did.
fn main() {
  let engine = flux::engine_thread("flux", flux::DEFAULT_JS_STACK_SIZE)
    .spawn(|| {
      let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap_or_else(|e| {
        eprintln!("flux: failed to start the async runtime: {e}");
        std::process::exit(1);
      });
      runtime.block_on(run());
    })
    .unwrap_or_else(|e| {
      eprintln!("flux: failed to start the engine thread: {e}");
      std::process::exit(1);
    });
  if let Err(panic) = engine.join() {
    std::panic::resume_unwind(panic);
  }
}

async fn run() {
  forge::process::return_large_allocations();
  // The first argument is the script path ("-" or absent: stdin); everything
  // after it is the program's argument vector, forwarded to JS through
  // flux:process (which exposes app arguments only, no executable/script).
  // Raw terminal mode is process-wide state the terminal keeps after we are
  // gone: put it back on every way out, the panic path included.
  let default_panic = std::panic::take_hook();
  std::panic::set_hook(Box::new(move |info| {
    forge::tty::restore();
    default_panic(info);
  }));
  forge::process::report_crashes();

  let mut args = std::env::args().skip(1).peekable();
  #[cfg(feature = "test")]
  let test = test_options(&mut args);
  let path = args.next();
  let argv: Vec<String> = args.collect();

  let source = match path.as_deref() {
    Some("-") | None => {
      let mut s = String::new();
      std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).unwrap_or_else(|e| {
        eprintln!("flux: failed to read stdin: {e}");
        std::process::exit(1);
      });
      s
    }
    Some(p) => std::fs::read_to_string(p).unwrap_or_else(|e| {
      eprintln!("flux: failed to read {p}: {e}");
      std::process::exit(1);
    }),
  };

  // In a plain run `isolate("worker")` is `<entry dir>/isolates/worker.js`;
  // a stdin script has no directory, so its isolates live under the working
  // directory.
  let base: PathBuf = match path.as_deref() {
    Some("-") | None => PathBuf::from("."),
    Some(p) => Path::new(p).parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf(),
  };

  #[cfg(feature = "test")]
  if let Some(TestRun { options, sandbox, assets }) = test {
    // The project's files, mounted as an app's are: `assets/...` reads the
    // project's assets folder and `isolate(id)` its `isolates/<id>.js` (or
    // `.fluxbc`), read-only, while the cwd is the sandbox.
    // Absolutized ahead of entering the sandbox, like the sandbox itself.
    if let Some(dir) = assets {
      let dir = std::path::absolute(&dir).unwrap_or_else(|e| {
        eprintln!("flux: --assets path '{}' is unusable: {e}", dir.display());
        std::process::exit(2);
      });
      if !dir.is_dir() {
        eprintln!("flux: --assets path '{}' is not a directory", dir.display());
        std::process::exit(2);
      }
      forge::fs::set_assets_base(Some(forge::fs::AssetsBase::Dir(dir)));
    }
    // The sandbox is the working directory, emptied ahead of every engine
    // (okf/done/test-harness.md, D38): a test starts from no stored state,
    // whatever the tests before it wrote, and writes relative paths.
    if let Some(dir) = &sandbox {
      std::env::set_current_dir(dir).unwrap_or_else(|e| {
        eprintln!("flux: cannot enter the sandbox {}: {e}", dir.display());
        std::process::exit(2);
      });
    }
    let builder = || {
      if let Some(dir) = &sandbox {
        empty_dir(dir);
      }
      engine_builder(None, &argv, false)
    };
    let passed = flux::test::run_file(ModuleCode::Source(source), options, builder, |record| {
      forge::tty::write_line(&record.line())
    })
    .await;
    std::process::exit(if passed { 0 } else { 1 });
  }

  // Any uncaught error (module-level throw, unhandled rejection, throw out of
  // a timer or event callback) fails the run: the engine reports and keeps
  // going, the binary turns that into a nonzero exit like node and bun do.
  let failed = Arc::new(AtomicBool::new(false));
  let mark_failed = failed.clone();
  let engine =
    engine_builder(Some(&base), &argv, true).on_uncaught(move |_| mark_failed.store(true, Ordering::Relaxed)).build();
  engine.eval_source(&source).await;
  forge::tty::restore();
  if failed.load(Ordering::Relaxed) {
    std::process::exit(1);
  }
}

// Remove everything in `dir`; the folder itself stays, as it is the
// working directory.
#[cfg(feature = "test")]
fn empty_dir(dir: &Path) {
  let Ok(entries) = std::fs::read_dir(dir) else { return };
  for entry in entries.flatten() {
    let path = entry.path();
    let removed = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
    if let Err(e) = removed {
      eprintln!("flux: could not remove {} from the sandbox: {e}", path.display());
    }
  }
}

// A test run as the command line asks for it: the host's options, the
// sandbox the tests run in (`--data-root`) and the project directory whose
// `assets/` and `isolates/` they read (`--assets`).
#[cfg(feature = "test")]
struct TestRun {
  options: flux::test::RunOptions,
  sandbox: Option<PathBuf>,
  assets: Option<PathBuf>,
}

// The test flags, which come ahead of the script path: `--test`, then
// `--filter <text>`, `--seed <n>`, `--data-root <dir>` and `--assets <dir>`
// in any order. None without `--test`.
#[cfg(feature = "test")]
fn test_options(args: &mut std::iter::Peekable<impl Iterator<Item = String>>) -> Option<TestRun> {
  args.next_if(|arg| arg == "--test")?;
  let mut options = flux::test::RunOptions::default();
  let mut sandbox = None;
  let mut assets = None;
  while let Some(flag) =
    args.next_if(|arg| arg == "--filter" || arg == "--seed" || arg == "--data-root" || arg == "--assets")
  {
    let Some(value) = args.next() else {
      eprintln!("flux: {flag} requires a value");
      std::process::exit(2);
    };
    match flag.as_str() {
      "--filter" => options.filter = Some(value),
      "--data-root" => sandbox = Some(PathBuf::from(value)),
      "--assets" => assets = Some(PathBuf::from(value)),
      _ => {
        options.seed = value.parse().unwrap_or_else(|_| {
          eprintln!("flux: --seed value must be a non-negative integer");
          std::process::exit(2);
        })
      }
    }
  }
  Some(TestRun { options, sandbox, assets })
}

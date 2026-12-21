// fluxrt - self-contained flux runtime; runs the payload appended to this binary

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use flux::{FluxEngine, LogLevel, ProcessArgs, ProcessExit};

const MAGIC: &[u8; 8] = b"FLUXRT\x88\x44";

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

// The engine runs on a thread of its own, its native stack sized for the
// engine's JS call-stack limit (the default one): the main thread's stack is
// the platform's (1 MiB on Windows), with no room for that limit. A panic on
// it ends the process as a panic on the main thread did.
fn main() {
  let engine = flux::engine_thread("fluxrt", flux::DEFAULT_JS_STACK_SIZE)
    .spawn(|| {
      let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap_or_else(|e| {
        eprintln!("fluxrt: failed to start the async runtime: {e}");
        std::process::exit(1);
      });
      runtime.block_on(run());
    })
    .unwrap_or_else(|e| {
      eprintln!("fluxrt: failed to start the engine thread: {e}");
      std::process::exit(1);
    });
  if let Err(panic) = engine.join() {
    std::panic::resume_unwind(panic);
  }
}

async fn run() {
  forge::process::return_large_allocations();
  // The same section trailer the solidrt runner uses (forge::trailer; written
  // by packages/cli/src/packer.ts). A fluxrt payload carries only kind-2 file
  // sections: "bundle.fluxbc" is the program, "isolates/<id>.fluxbc" its isolate
  // modules. The program is read once here; isolates stay in place and
  // resolve by ranged reads through the assets mount, exactly as in solidrt.
  let Some(trailer) = forge::trailer::read_own(MAGIC) else {
    eprintln!("fluxrt: no embedded payload found");
    std::process::exit(1);
  };
  let main = trailer
    .sections
    .iter()
    .find(|s| s.kind == forge::trailer::SECTION_FILE && s.name == "bundle.fluxbc")
    .and_then(|s| trailer.section_bytes(s).ok())
    .unwrap_or_else(|| {
      eprintln!("fluxrt: no embedded payload found");
      std::process::exit(1);
    });
  let index = trailer.file_index();
  forge::fs::set_assets_base(Some(forge::fs::AssetsBase::Packed { exe: trailer.exe, index }));

  // Everything after the executable is the program's argument vector,
  // forwarded to JS through flux:process (app arguments only).
  let argv: Vec<String> = std::env::args().skip(1).collect();

  // Any uncaught error fails the run with a nonzero exit (see bin/flux.rs).
  let failed = Arc::new(AtomicBool::new(false));
  let mark_failed = failed.clone();
  let engine = FluxEngine::builder()
    .logger(log_fn)
    .userdata(ProcessArgs(argv))
    .userdata(ProcessExit)
    .on_uncaught(move |_| mark_failed.store(true, Ordering::Relaxed))
    .isolate_resolver(flux::resolve_isolate_from_assets)
    .build();
  engine.eval(main).await;
  if failed.load(Ordering::Relaxed) {
    std::process::exit(1);
  }
}

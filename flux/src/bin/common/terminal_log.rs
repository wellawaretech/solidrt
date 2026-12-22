// The log sink of the flux binaries (flux, fluxrt), which print to a
// terminal: "log" and "debug" on stdout; "warn", "error" and a trace on
// stderr, as Node, Deno and Bun print them, so a script whose stdout is its
// result keeps its diagnostics off it. Every other host files a trace at
// "log" (LogKind). Through ore::tty so a line breaks correctly while the
// terminal is in raw mode (flux:tty setRawMode), where a bare "\n" would not
// return the carriage.

use flux::{LogKind, LogLevel};

pub fn terminal_log(level: LogLevel, kind: LogKind, msg: &str) {
  match (level, kind) {
    (_, LogKind::Trace) | (LogLevel::Warn | LogLevel::Error, _) => ore::tty::write_error_line(msg),
    (LogLevel::Debug | LogLevel::Log, LogKind::Plain) => ore::tty::write_line(msg),
  }
}

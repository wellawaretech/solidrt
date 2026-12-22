//! Engine-free logging sink.
//!
//! Names no scripting-engine types. A `Logger` is a cloneable handle over a log
//! callback; capability cores take one and call `warn`/`error` on it. The host
//! (flux) supplies the callback and owns the engine-specific glue (storing the
//! logger in JS context userdata, formatting JS exceptions) on top of this.

use std::sync::Arc;

/// Log level passed to the logger callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
  Debug,
  Log,
  Warn,
  Error,
}

/// What made a line, beside its level. A host files a line by its level;
/// the kind lets one print a kind apart: every host files a trace at
/// "log", and the flux binary prints it on stderr, as Node does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
  /// Any line but a trace.
  Line,
  /// `console.trace`'s: `Trace: <data>` and the stack of the call.
  Trace,
}

/// Shared log sink: a cloneable handle over a `(level, kind, message)`
/// callback.
#[derive(Clone)]
pub struct Logger(Arc<dyn Fn(LogLevel, LogKind, &str) + Send + Sync>);

impl Logger {
  /// Build a logger from a log callback that files a line by its level
  /// alone.
  pub fn new(sink: LogFn) -> Self {
    Logger(Arc::new(move |level, _, msg| sink(level, msg)))
  }

  /// Build a logger from a callback that is given each line's kind too.
  pub fn with_kind(sink: impl Fn(LogLevel, LogKind, &str) + Send + Sync + 'static) -> Self {
    Logger(Arc::new(sink))
  }

  /// One line, of any level and kind (a forward from another logger).
  pub fn line(&self, level: LogLevel, kind: LogKind, msg: &str) {
    (self.0)(level, kind, msg);
  }

  pub fn debug(&self, msg: &str) {
    (self.0)(LogLevel::Debug, LogKind::Line, msg);
  }

  pub fn log(&self, msg: &str) {
    (self.0)(LogLevel::Log, LogKind::Line, msg);
  }

  /// A trace, at the "log" level.
  pub fn trace(&self, msg: &str) {
    (self.0)(LogLevel::Log, LogKind::Trace, msg);
  }

  pub fn warn(&self, msg: &str) {
    (self.0)(LogLevel::Warn, LogKind::Line, msg);
  }

  pub fn error(&self, msg: &str) {
    (self.0)(LogLevel::Error, LogKind::Line, msg);
  }
}

pub fn default_logger() -> Logger {
  Logger(Arc::new(|level, _, msg| match level {
    LogLevel::Debug => log::debug!("{msg}"),
    LogLevel::Log => log::info!("{msg}"),
    LogLevel::Warn => log::warn!("{msg}"),
    LogLevel::Error => log::error!("{msg}"),
  }))
}

/// Logging function type: receives a log level and message string.
pub type LogFn = Box<dyn Fn(LogLevel, &str) + Send + Sync>;

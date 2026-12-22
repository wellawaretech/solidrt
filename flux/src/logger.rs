use std::cell::Cell;
use std::sync::Arc;

use rquickjs::{Coerced, Ctx, Exception, FromJs, JsLifetime, Object, Value};

// The logging sink itself is engine-free and lives in forge; flux adds the
// rquickjs glue: storing it in JS context userdata, fetching it via `ctx`, and
// formatting JS exceptions for it.
pub use forge::logger::{default_logger, LogKind, LogLevel, Logger};

/// Userdata wrapper so the engine-free `forge::logger::Logger` can be stored in
/// the JS context. rquickjs userdata must impl `JsLifetime`, which forge's type
/// cannot derive without depending on the engine; this flux-local wrapper can.
#[derive(Clone, JsLifetime)]
struct LoggerUd(#[qjs(skip_trace)] Logger);

/// Store the logger in the JS context as userdata, so `ctx.logger()` can reach it,
/// and the flag of the descriptions it reports (`Describing`).
pub(crate) fn store_logger(ctx: &Ctx<'_>, logger: Logger) {
  ctx.store_userdata(LoggerUd(logger)).expect("store logger userdata");
  ctx.store_userdata(Describing(Cell::new(false))).expect("store the describing flag");
}

/// Optional observer of uncaught errors (see `FluxEngineBuilder::on_uncaught`),
/// stored in context userdata next to the logger.
#[derive(Clone, JsLifetime)]
pub struct UncaughtHook(#[qjs(skip_trace)] pub Arc<dyn Fn(&str) + Send + Sync>);

impl UncaughtHook {
  pub fn call(&self, msg: &str) {
    (self.0)(msg);
  }
}

pub(crate) fn store_uncaught_hook(ctx: &Ctx<'_>, hook: UncaughtHook) {
  ctx.store_userdata(hook).expect("store uncaught hook userdata");
}

/// Report an uncaught error: log it at error level and, if the engine has an
/// `on_uncaught` hook, hand it the same message. Every "nobody caught this"
/// site (module error, unhandled rejection, fire-and-forget callback throw)
/// goes through here so an isolate's parent sees exactly what the log sees.
pub(crate) fn report_error(ctx: &Ctx<'_>, msg: &str) {
  ctx.logger().error(msg);
  if let Some(hook) = ctx.userdata::<UncaughtHook>() {
    hook.call(msg);
  }
}

pub trait CtxLogger {
  fn logger(&self) -> Logger;
}

impl CtxLogger for Ctx<'_> {
  fn logger(&self) -> Logger {
    self.userdata::<LoggerUd>().expect("logger userdata").0.clone()
  }
}

/// Formats a `rquickjs::Error` for display. When it is a pending JS exception,
/// clears it from the context and returns the exception's text and stack
/// (`format_thrown`); otherwise returns the Rust error string.
pub fn format_js_error(ctx: &Ctx<'_>, err: rquickjs::Error) -> String {
  if err.is_exception() {
    let thrown = ctx.catch();
    format_thrown(ctx, &thrown)
  } else {
    err.to_string()
  }
}

/// A thrown value as the log shows it: its text (`thrown_text`) and, for an
/// object with a `stack`, the stack on the lines after it.
pub(crate) fn format_thrown<'js>(ctx: &Ctx<'js>, thrown: &Value<'js>) -> String {
  describe_thrown(ctx, thrown).with_stack()
}

/// A thrown value in one line, as the browsers word an uncaught one
/// (`describe_thrown`).
pub(crate) fn thrown_text<'js>(ctx: &Ctx<'js>, thrown: &Value<'js>) -> String {
  describe_thrown(ctx, thrown).text
}

/// A thrown value described once, for every place a report shows it.
pub(crate) struct ThrownDescription {
  /// One line, as the browsers word it: "AbortError: the reason", "42",
  /// "[object Object]". What the global's `error` event says.
  pub(crate) text: String,
  /// The value's `stack`, when it is an object with one.
  pub(crate) stack: Option<String>,
  /// An object that is no Error as the console prints it (`{ code: 3 }`),
  /// what the log shows in place of `text`.
  pub(crate) printed: Option<String>,
}

impl ThrownDescription {
  /// What the log shows: the printed form of an object that is no Error,
  /// else the text, with the stack on the lines after it.
  pub(crate) fn with_stack(&self) -> String {
    let head = self.printed.as_ref().unwrap_or(&self.text);
    match &self.stack {
      Some(stack) if !stack.is_empty() => format!("{head}\n{}", stack.trim_end()),
      _ => head.clone(),
    }
  }
}

/// Set in a context's userdata while a thrown value is described in it. A
/// getter that reports another error from inside the description (or
/// throws) gets a shallow description, so a report never fans out through
/// its getters. Per context: the description is synchronous, and the flag
/// belongs to the engine whose JS runs it.
#[derive(JsLifetime)]
struct Describing(#[qjs(skip_trace)] Cell<bool>);

/// Mark `ctx` as describing; whether it was already. A context set up
/// without a logger gets the flag at its first description.
fn begin_describing(ctx: &Ctx<'_>) -> bool {
  if let Some(describing) = ctx.userdata::<Describing>() {
    return describing.0.replace(true);
  }
  let _ = ctx.store_userdata(Describing(Cell::new(true)));
  false
}

/// Clears `Describing` when the description ends, on every path.
struct DescribingGuard<'a, 'js>(&'a Ctx<'js>);

impl Drop for DescribingGuard<'_, '_> {
  fn drop(&mut self) {
    if let Some(describing) = self.0.userdata::<Describing>() {
      describing.0.set(false);
    }
  }
}

/// Describe a thrown value, as the browsers word an uncaught one: a function
/// or class as `String(value)` (its source); another object with a `name`
/// or a `message` (an `Error`, a `DOMException`) as
/// `Error.prototype.toString` gives it ("AbortError: the reason"); anything
/// else as `String(value)` ("42", "null", "[object Object]"). An object of
/// the last kind is also printed as the console prints it (`{ code: 3 }`,
/// the printer of `standards_plugins::inspect`), for the log; while the
/// context has no printer yet the log shows the text. A getter that throws
/// counts as a missing property, and nothing here panics. Inside another
/// description (a getter reporting an error), an object is only its type
/// ("[object]"), and no property of it is read.
pub(crate) fn describe_thrown<'js>(ctx: &Ctx<'js>, thrown: &Value<'js>) -> ThrownDescription {
  if begin_describing(ctx) {
    let text = if thrown.is_object() {
      format!("[{}]", thrown.type_name())
    } else {
      value_text(ctx, thrown).unwrap_or_else(|| format!("[{}]", thrown.type_name()))
    };
    return ThrownDescription { text, stack: None, printed: None };
  }
  let _guard = DescribingGuard(ctx);
  let object = thrown.as_object().filter(|_| !thrown.is_function());
  if let Some(object) = object {
    if let Some(text) = error_text(ctx, object) {
      let stack = property_text(ctx, object, "stack");
      return ThrownDescription { text, stack, printed: None };
    }
  }
  let text = value_text(ctx, thrown).unwrap_or_else(|| format!("[{}]", thrown.type_name()));
  let printed = object.and_then(|_| crate::standards_plugins::inspect::inspect_value(ctx, thrown));
  let stack = object.and_then(|object| property_text(ctx, object, "stack"));
  ThrownDescription { text, stack, printed }
}

/// An object with a `name` or a `message` (an `Error`, a `DOMException`) as
/// `Error.prototype.toString` gives it; `None` for any other object.
fn error_text<'js>(ctx: &Ctx<'js>, object: &Object<'js>) -> Option<String> {
  let name = property_text(ctx, object, "name");
  let message = property_text(ctx, object, "message");
  if name.is_none() && message.is_none() {
    return None;
  }
  let name = name.unwrap_or_else(|| "Error".to_string());
  let message = message.unwrap_or_default();
  Some(match (name.is_empty(), message.is_empty()) {
    (true, _) => message,
    (false, true) => name,
    (false, false) => format!("{name}: {message}"),
  })
}

/// `object[key]` as a string; None when it is undefined, when reading it
/// throws, or when it does not convert.
fn property_text<'js>(ctx: &Ctx<'js>, object: &Object<'js>, key: &str) -> Option<String> {
  match object.get::<_, Value>(key) {
    Ok(value) if value.is_undefined() => None,
    Ok(value) => value_text(ctx, &value),
    Err(error) => {
      if error.is_exception() {
        let _ = ctx.catch();
      }
      None
    }
  }
}

/// `String(value)`: a symbol as its description, anything else through the
/// engine's ToString; None when that throws.
fn value_text<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Option<String> {
  if let Some(text) = value.as_string() {
    return text.to_string().ok();
  }
  if let Some(symbol) = value.as_symbol() {
    let description = crate::plugins::marshal::quiet(ctx, symbol.description())
      .and_then(|d| d.as_string().and_then(|s| s.to_string().ok()));
    return Some(format!("Symbol({})", description.unwrap_or_default()));
  }
  match Coerced::<String>::from_js(ctx, value.clone()) {
    Ok(text) => Some(text.0),
    Err(error) => {
      if error.is_exception() {
        let _ = ctx.catch();
      }
      None
    }
  }
}

/// Report a thrown value nobody handled, as HTML reports an exception: a
/// cancelable `error` event on the global first, and only an event no
/// listener cancelled goes on to the log and the host's `on_uncaught` hook,
/// as `<lead><text and stack>`. Every uncaught report goes through here.
/// The value is described once (`describe_thrown`), for the event's message
/// and for the log.
pub(crate) fn report_thrown<'js>(ctx: &Ctx<'js>, thrown: Value<'js>, lead: &str) {
  let description = describe_thrown(ctx, &thrown);
  // The browsers' wording of the event's message: "Uncaught " and the text.
  let message = format!("Uncaught {}", description.text);
  if crate::standards_plugins::event_target::dispatch_error(ctx, &thrown, &message) {
    return;
  }
  report_error(ctx, &format!("{lead}{}", description.with_stack()));
}

/// Reports a failed job (a microtask that threw) with the exception the
/// runtime kept for it.
pub(crate) fn report_job_error(ctx: &Ctx<'_>, err: &rquickjs::JobError) {
  match err.into_value(ctx) {
    Ok(thrown) => report_thrown(ctx, thrown, "job error: "),
    Err(e) => report_error(ctx, &format!("job error: {e}")),
  }
}

/// Reports an error from invoking a JS callback (event listener, timer, etc.)
/// with no JS caller above it. When the error is a thrown JS exception, the
/// pending exception is taken off the context with `ctx.catch()`, so the
/// thrown value reaches `report_uncaught_value` (its text and stack, not a
/// bare "Exception generated by QuickJS"); a Rust-side error becomes an
/// `Error` with its text. Use this anywhere a JS callback is called
/// fire-and-forget, so throws are not silently swallowed.
pub fn report_uncaught(ctx: &Ctx<'_>, err: rquickjs::Error, context: &str) {
  let thrown = if err.is_exception() {
    ctx.catch()
  } else {
    match Exception::from_message(ctx.clone(), &err.to_string()) {
      Ok(error) => error.into_value(),
      Err(_) => {
        report_error(ctx, &format!("[flux] uncaught exception in {context}: {err}"));
        return;
      }
    }
  };
  report_uncaught_value(ctx, thrown, context);
}

/// Report a caught JS value nobody handled (a listener's throw, a callback's,
/// `reportError(value)`) through `report_thrown`, logged as
/// `[flux] uncaught exception in <context>: <text and stack>`.
pub(crate) fn report_uncaught_value<'js>(ctx: &Ctx<'js>, thrown: Value<'js>, context: &str) {
  report_thrown(ctx, thrown, &format!("[flux] uncaught exception in {context}: "));
}

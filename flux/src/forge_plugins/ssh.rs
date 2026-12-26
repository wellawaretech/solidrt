// flux:ssh - commands, shells and connections on another machine, over SSH.
//
//   import { connect } from "flux:ssh"
//   let session = await connect("192.0.2.20", { username, auth: { password }, hostKey: { fingerprint } })
//   let { code, stdout } = await session.command("uname -a").output()
//
// Marshalling only: options become `forge::ssh` types, which check them, and
// sessions, children and streams become JS handles over the forge ones. The
// protocol, the bounds and every rule are in `forge::ssh`.
//
// - A wrong option is a `TypeError`, thrown by the call and not by its
//   promise. Neither it nor any other error holds a value of `auth`.
// - A failure of SSH is an `SshError` (ssh.js). An error of the app's own
//   functions, and the reason of its signal, reject `connect` as they are.
// - A handle holds only Rust state, so a session closes with its last handle,
//   a reload included.

use std::future::Future;
use std::io;
use std::rc::Rc;
use std::time::Duration;

use rquickjs::class::{JsClass, Trace};
use rquickjs::function::MutFn;
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::{MaybePromise, Promised};
use rquickjs::{Class, Ctx, Exception, Function, IntoJs, JsLifetime, Object, Value};

use forge::ssh::{
  self, AlgorithmChoice, Auth, Carrier, ChannelStream, Child, Command, CommandOptions, ConnectOptions, Connecting,
  HostKeyCheck, HostKeyPin, KeepAlive, KeyType, OutputError, Pty, Session, ShellOptions, SshError, Step, UnreadLimits,
  SSH_DEFAULT_PORT,
};

use crate::forge_plugins::net::NetConn;
#[cfg(feature = "p2p")]
use crate::forge_plugins::p2p::P2pStream;
use crate::pending::{Hold, PendingOps};
use crate::plugins::js_error::{JsResult, ThrowJs};
use crate::plugins::js_source::{self, include_source, JsSource, SourceTag};
use crate::plugins::marshal::{
  array_length, brand_check, define_field, limit, mark_observed, or_null, present_field, with_hold, Branded, OptArg,
};
use crate::plugins::value::Neutral;
use crate::standards_plugins::abort::{subscribe, AbortSignal};
use crate::standards_plugins::body::{byte_stream_readable_with, chunk_bytes};
use crate::standards_plugins::streams::writable_to;

// ---- Errors ------------------------------------------------------------------

/// The tag of ssh.js's exports: the `SshError` class and its maker.
struct SshSource;

impl SourceTag for SshSource {
  const SOURCE: JsSource = include_source!("ssh");
}

fn error_value<'js>(ctx: &Ctx<'js>, error: SshError) -> rquickjs::Result<Value<'js>> {
  js_source::call::<SshSource, _>(ctx, "error", (Neutral(error.into()),))
}

impl ThrowJs for SshError {
  fn throw(self, ctx: &Ctx<'_>) -> rquickjs::Error {
    match error_value(ctx, self) {
      Ok(error) => ctx.throw(error),
      Err(error) => error,
    }
  }
}

/// An output that is too large is over the app's own bound: a plain `Error`.
impl ThrowJs for OutputError {
  fn throw(self, ctx: &Ctx<'_>) -> rquickjs::Error {
    match self {
      OutputError::Ssh(error) => error.throw(ctx),
      error @ OutputError::TooLarge { .. } => Exception::throw_message(ctx, &error.to_string()),
    }
  }
}

/// A failed read of a channel: the `SshError` that ended it. Anything else,
/// a stderr over its bound and the reason of an `abort`, is the app's own: a
/// plain `Error`.
fn throw_read(ctx: &Ctx<'_>, error: &io::Error) -> rquickjs::Error {
  match error.get_ref().and_then(|error| error.downcast_ref::<SshError>()) {
    Some(error) => error.clone().throw(ctx),
    None => Exception::throw_message(ctx, &error.to_string()),
  }
}

// ---- Options -----------------------------------------------------------------

/// An options object as one call reads it. Every error is a `TypeError` that
/// names the call and the option, and never the value.
pub(crate) struct Fields<'js> {
  object: Object<'js>,
  api: &'static str,
  /// What stands before the name of an option in an error: "pty.".
  within: &'static str,
}

impl<'js> Fields<'js> {
  /// The options of `api`, which are an object, or absent.
  pub(crate) fn of(ctx: &Ctx<'js>, api: &'static str, options: OptArg<Value<'js>>) -> rquickjs::Result<Fields<'js>> {
    let object = match options.0 {
      None => Object::new(ctx.clone())?,
      Some(value) if value.is_undefined() || value.is_null() => Object::new(ctx.clone())?,
      Some(value) => match value.into_object() {
        Some(object) => object,
        None => return Err(Exception::throw_type(ctx, &format!("{api}: the options must be an object"))),
      },
    };
    Ok(Fields { object, api, within: "" })
  }

  pub(crate) fn error(&self, message: impl std::fmt::Display) -> rquickjs::Error {
    Exception::throw_type(self.object.ctx(), &format!("{}: {message}", self.api))
  }

  fn must_be(&self, name: &str, what: &str) -> rquickjs::Error {
    self.error(format!("{}{name} must be {what}", self.within))
  }

  /// `None` for an option that is absent, `undefined` or `null`.
  pub(crate) fn value(&self, name: &str) -> rquickjs::Result<Option<Value<'js>>> {
    present_field(&self.object, name)
  }

  fn read<T>(
    &self,
    name: &str,
    what: &str,
    read: impl FnOnce(&Value<'js>) -> Option<T>,
  ) -> rquickjs::Result<Option<T>> {
    match self.value(name)? {
      None => Ok(None),
      Some(value) => read(&value).map(Some).ok_or_else(|| self.must_be(name, what)),
    }
  }

  pub(crate) fn text(&self, name: &str) -> rquickjs::Result<Option<String>> {
    self.read(name, "a string", text)
  }

  fn required_text(&self, name: &str) -> rquickjs::Result<String> {
    self.text(name)?.ok_or_else(|| self.must_be(name, "a string"))
  }

  pub(crate) fn texts(&self, name: &str) -> rquickjs::Result<Option<Vec<String>>> {
    match self.value(name)? {
      None => Ok(None),
      Some(value) => match texts(&value)? {
        Some(texts) => Ok(Some(texts)),
        None => Err(self.must_be(name, "an array of strings")),
      },
    }
  }

  pub(crate) fn whole<T: TryFrom<i64>>(&self, name: &str, what: &str) -> rquickjs::Result<Option<T>> {
    self.read(name, what, whole)
  }

  /// A bound: a positive integer, or `Infinity`, which is `T`'s largest.
  fn bound(&self, name: &str) -> rquickjs::Result<Option<u64>> {
    let Some(value) = self.value(name)? else { return Ok(None) };
    let bound = limit(&value, u64::MAX, self.api, &format!("{}{name}", self.within));
    match bound {
      Ok(bound) => Ok(Some(bound.unwrap_or(u64::MAX))),
      Err(message) => Err(Exception::throw_type(self.object.ctx(), &message)),
    }
  }

  fn size(&self, name: &str) -> rquickjs::Result<Option<usize>> {
    Ok(self.bound(name)?.map(|bound| usize::try_from(bound).unwrap_or(usize::MAX)))
  }

  /// A time in milliseconds; `Infinity` is a time that no wait reaches.
  fn time(&self, name: &str) -> rquickjs::Result<Option<Duration>> {
    Ok(self.bound(name)?.map(Duration::from_millis))
  }

  /// The options object under `name`.
  pub(crate) fn within(&self, name: &str, within: &'static str) -> rquickjs::Result<Option<Fields<'js>>> {
    let object = self.read(name, "an object", |value| value.as_object().cloned())?;
    Ok(object.map(|object| Fields { object, api: self.api, within }))
  }
}

/// A lone surrogate makes a string none: it has no UTF-8.
fn text(value: &Value<'_>) -> Option<String> {
  value.as_string()?.to_string().ok()
}

fn whole<T: TryFrom<i64>>(value: &Value<'_>) -> Option<T> {
  T::try_from(crate::plugins::marshal::whole_number(value.as_number()?)?).ok()
}

/// `None` when `value` is no array of strings.
fn texts(value: &Value<'_>) -> rquickjs::Result<Option<Vec<String>>> {
  let Some(array) = value.as_array() else { return Ok(None) };
  let mut texts = Vec::new();
  for index in 0..array_length(array)? {
    match text(&array.get::<Value>(index)?) {
      Some(text) => texts.push(text),
      None => return Ok(None),
    }
  }
  Ok(Some(texts))
}

/// One value, or the values of an array.
pub(crate) fn one_or_more<'js>(value: Value<'js>) -> rquickjs::Result<Vec<Value<'js>>> {
  let Some(array) = value.as_array() else { return Ok(vec![value]) };
  let mut values = Vec::new();
  for index in 0..array_length(array)? {
    values.push(array.get(index)?);
  }
  Ok(values)
}

/// An argument that must be a string.
fn argument(ctx: &Ctx<'_>, api: &str, name: &str, value: &Value<'_>) -> rquickjs::Result<String> {
  text(value).ok_or_else(|| Exception::throw_type(ctx, &format!("{api}: {name} must be a string")))
}

fn type_error(ctx: &Ctx<'_>, api: &str, message: &str) -> rquickjs::Error {
  Exception::throw_type(ctx, &format!("{api}: {message}"))
}

/// What `connect` and `connectOver` read from their options.
struct Login<'js> {
  options: ConnectOptions,
  asks: Asks<'js>,
  signal: Option<Class<'js, AbortSignal<'js>>>,
}

/// The app's own functions.
struct Asks<'js> {
  host_key: Option<Function<'js>>,
  /// By the entry of `auth`.
  challenges: Vec<Option<Function<'js>>>,
}

fn read_login<'js>(fields: &Fields<'js>) -> rquickjs::Result<Login<'js>> {
  let username = fields.required_text("username")?;
  let (auth, challenges) = read_auth(fields)?;
  let (check, host_key) = read_host_key(fields)?;
  let algorithms = read_algorithms(fields, "algorithms")?;
  let mut options = ConnectOptions::new(&username, auth, check, algorithms).map_err(|message| fields.error(message))?;
  if let Some(timeout) = fields.time("timeoutMs")? {
    options.timeout = timeout;
  }
  if let Some(keep_alive) = read_keep_alive(fields)? {
    options.keep_alive = keep_alive;
  }
  let signal = fields.read("signal", "an AbortSignal", |value| value.as_object().and_then(Class::from_object))?;
  Ok(Login { options, asks: Asks { host_key, challenges }, signal })
}

const AUTH: &str = "\"none\", { password }, { privateKey, passphrase? }, { keyboardInteractive } or an array of them";

#[allow(clippy::type_complexity)]
fn read_auth<'js>(fields: &Fields<'js>) -> rquickjs::Result<(Vec<Auth>, Vec<Option<Function<'js>>>)> {
  let entries = one_or_more(fields.value("auth")?.ok_or_else(|| fields.must_be("auth", AUTH))?)?;
  let (mut auth, mut challenges) = (Vec::new(), Vec::new());
  for entry in entries {
    let mut challenge = None;
    auth.push(match (text(&entry).as_deref(), entry.into_object()) {
      (Some("none"), _) => Auth::None,
      (None, Some(object)) => {
        let entry = Fields { object, api: fields.api, within: "auth." };
        let password = entry.text("password")?;
        let key = entry.text("privateKey")?;
        let passphrase = entry.text("passphrase")?;
        challenge = entry.read("keyboardInteractive", "a function", |value| value.as_function().cloned())?;
        match (password, key, &challenge) {
          (Some(password), None, None) if passphrase.is_none() => Auth::password(password),
          (None, Some(text), None) => Auth::key(text, passphrase),
          (None, None, Some(_)) if passphrase.is_none() => Auth::KeyboardInteractive,
          _ => return Err(fields.must_be("auth", AUTH)),
        }
      }
      _ => return Err(fields.must_be("auth", AUTH)),
    });
    challenges.push(challenge);
  }
  Ok((auth, challenges))
}

fn read_host_key<'js>(fields: &Fields<'js>) -> rquickjs::Result<(HostKeyCheck, Option<Function<'js>>)> {
  const HOST_KEY: &str = "{ fingerprint, type? }, an array of them, or a function";
  let value = fields.value("hostKey")?.ok_or_else(|| fields.must_be("hostKey", HOST_KEY))?;
  if let Some(function) = value.as_function() {
    return Ok((HostKeyCheck::Ask, Some(function.clone())));
  }
  let mut pins = Vec::new();
  for pin in one_or_more(value)? {
    let Some(object) = pin.into_object().filter(|object| !object.is_function()) else {
      return Err(fields.must_be("hostKey", HOST_KEY));
    };
    let pin = Fields { object, api: fields.api, within: "hostKey." };
    let (fingerprint, key_type) = (pin.required_text("fingerprint")?, pin.text("type")?);
    pins.push(HostKeyPin::new(&fingerprint, key_type.as_deref()).map_err(|message| fields.error(message))?);
  }
  Ok((HostKeyCheck::Pins(pins), None))
}

pub(crate) fn read_algorithms(fields: &Fields<'_>, name: &str) -> rquickjs::Result<AlgorithmChoice> {
  let Some(lists) = fields.within(name, "algorithms.")? else { return Ok(AlgorithmChoice::default()) };
  Ok(AlgorithmChoice {
    kex: lists.texts("kex")?,
    host_keys: lists.texts("hostKeys")?,
    ciphers: lists.texts("ciphers")?,
    macs: lists.texts("macs")?,
  })
}

/// `Some(None)` for `false`.
fn read_keep_alive(fields: &Fields<'_>) -> rquickjs::Result<Option<Option<KeepAlive>>> {
  const KEEP_ALIVE: &str = "{ intervalMs, maxMissed } or false";
  let Some(value) = fields.value("keepAlive")? else { return Ok(None) };
  if value.as_bool() == Some(false) {
    return Ok(Some(None));
  }
  let Some(object) = value.into_object() else { return Err(fields.must_be("keepAlive", KEEP_ALIVE)) };
  let entry = Fields { object, api: fields.api, within: "keepAlive." };
  let (Some(interval), Some(missed)) = (entry.time("intervalMs")?, entry.bound("maxMissed")?) else {
    return Err(fields.must_be("keepAlive", KEEP_ALIVE));
  };
  let missed = u32::try_from(missed).unwrap_or(u32::MAX);
  KeepAlive::new(interval, missed).map(|keep_alive| Some(Some(keep_alive))).map_err(|message| fields.error(message))
}

fn read_limits(fields: &Fields<'_>) -> rquickjs::Result<UnreadLimits> {
  let (stdout, stderr) = (fields.size("maxUnreadStdout")?, fields.size("maxUnreadStderr")?);
  UnreadLimits::new(stdout, stderr).map_err(|message| fields.error(message))
}

fn read_shell(fields: &Fields<'_>) -> rquickjs::Result<ShellOptions> {
  const COUNT: &str = "a positive integer";
  let mut env = Vec::new();
  if let Some(variables) = fields.within("env", "env.")? {
    for name in variables.object.keys::<String>() {
      let name = name?;
      let value = variables.required_text(&name)?;
      env.push((name, value));
    }
  }
  let pty = match fields.within("pty", "pty.")? {
    None => None,
    Some(pty) => {
      let count = |name| pty.whole(name, COUNT)?.ok_or_else(|| pty.must_be(name, COUNT));
      let (cols, rows) = (count("cols")?, count("rows")?);
      Some(Pty::new(cols, rows, pty.text("term")?.as_deref()).map_err(|message| fields.error(message))?)
    }
  };
  ShellOptions::new(env, pty, read_limits(fields)?).map_err(|message| fields.error(message))
}

/// The options of a command, and whether its output is wanted as bytes.
fn read_command(fields: &Fields<'_>) -> rquickjs::Result<(CommandOptions, bool)> {
  let mut options = CommandOptions { shell: read_shell(fields)?, ..Default::default() };
  if let Some(stdin) = fields.value("stdin")? {
    options.stdin = Some(chunk_bytes(&stdin, "command: stdin")?);
  }
  options.timeout = fields.time("timeoutMs")?;
  if let Some(max) = fields.bound("maxOutputBytes")? {
    options.max_output = max;
  }
  let as_bytes = fields.read("encoding", "\"buffer\" or \"utf8\"", |value| match text(value)?.as_str() {
    "buffer" => Some(true),
    "utf8" => Some(false),
    _ => None,
  })?;
  Ok((options, as_bytes.unwrap_or(false)))
}

// ---- Connecting ----------------------------------------------------------------

/// Why a login gives no session.
enum Failure<'js> {
  Ssh(SshError),
  /// What the app's own function threw, or the reason of its signal.
  Thrown(Value<'js>),
  /// The app's function answered with something else than its type says.
  Answer(String),
  /// The stream of `connectOver` cannot be taken.
  Stream(String),
}

impl Failure<'_> {
  fn throw(self, ctx: &Ctx<'_>) -> rquickjs::Error {
    match self {
      Failure::Ssh(error) => error.throw(ctx),
      Failure::Thrown(value) => value.ctx().throw(value.clone()),
      Failure::Answer(message) => Exception::throw_type(ctx, &message),
      Failure::Stream(message) => Exception::throw_message(ctx, &message),
    }
  }
}

/// The value that `error` threw.
fn thrown<'js>(ctx: &Ctx<'js>, error: rquickjs::Error) -> Failure<'js> {
  if error.is_exception() {
    return Failure::Thrown(ctx.catch());
  }
  Failure::Answer(error.to_string())
}

/// Calls `function` of the app, and waits for the promise it may answer with.
async fn ask<'js>(ctx: &Ctx<'js>, function: &Function<'js>, question: Neutral) -> Result<Value<'js>, Failure<'js>> {
  let answer: Value = function.call((question,)).map_err(|error| thrown(ctx, error))?;
  mark_observed(&answer);
  MaybePromise::from_value(answer).into_future().await.map_err(|error| thrown(ctx, error))
}

/// Takes the steps of a login, and asks the app what the login asks. Dropped
/// midway it ends the login and closes the socket.
async fn steps<'js>(
  ctx: &Ctx<'js>,
  api: &str,
  mut connecting: Connecting,
  asks: &Asks<'js>,
) -> Result<Session, Failure<'js>> {
  // The app's answer to a question. A login that ends first gives its last
  // step in place of it.
  async fn or_the_end<T>(connecting: &mut Connecting, answer: impl Future<Output = T>) -> Result<T, Step> {
    tokio::select! {
      biased;
      step = connecting.next() => Err(step),
      answer = answer => Ok(answer),
    }
  }
  let mut last = None;
  loop {
    let step = match last.take() {
      Some(step) => step,
      None => connecting.next().await,
    };
    match step {
      Step::Done(result) => return result.map_err(Failure::Ssh),
      Step::HostKey(key, answer) => {
        // Only a login with the function asks.
        let Some(function) = &asks.host_key else { continue };
        match or_the_end(&mut connecting, ask(ctx, function, Neutral(key.into()))).await {
          Ok(value) => match value?.as_bool() {
            Some(accepted) => answer.give(accepted),
            None => return Err(Failure::Answer(format!("{api}: hostKey must answer true or false"))),
          },
          Err(step) => last = Some(step),
        }
      }
      Step::Challenge(challenge, answer) => {
        let Some(Some(function)) = asks.challenges.get(challenge.entry) else { continue };
        let question = Neutral(challenge.clone().into());
        match or_the_end(&mut connecting, ask(ctx, function, question)).await {
          // A text without prompts wants no answer.
          Ok(value) if challenge.prompts.is_empty() => {
            value?;
            answer.give(Vec::new());
          }
          Ok(value) => {
            let answers = texts(&value?).map_err(|error| thrown(ctx, error))?;
            let Some(answers) = answers else {
              return Err(Failure::Answer(format!("{api}: keyboardInteractive must answer an array of strings")));
            };
            challenge.check(&answers).map_err(|message| Failure::Answer(format!("{api}: {message}")))?;
            answer.give(answers);
          }
          Err(step) => last = Some(step),
        }
      }
    }
  }
}

/// The promise of a session: the login that `begin` starts, raced against the
/// app's signal.
fn log_in<'js, F>(
  ctx: Ctx<'js>,
  api: &'static str,
  login: Login<'js>,
  begin: impl FnOnce(ConnectOptions) -> F + 'js,
) -> Promised<impl Future<Output = rquickjs::Result<Class<'js, JsSession>>> + 'js>
where
  F: Future<Output = Result<Connecting, String>> + 'js,
{
  let Login { options, asks, signal } = login;
  let hold = PendingOps::of(&ctx).in_flight("ssh connect");
  let aborted = signal.as_ref().map(subscribe);
  Promised(async move {
    let aborted = async {
      match aborted {
        None => std::future::pending().await,
        Some(mut subscription) => {
          // Fails only when the signal is gone, and the subscription holds it.
          let _ = (&mut subscription.rx).await;
          subscription.signal().borrow().reason(ctx.clone())
        }
      }
    };
    let session = async {
      let connecting = begin(options).await.map_err(Failure::Stream)?;
      steps(&ctx, api, connecting, &asks).await
    };
    // A signal that aborted already starts nothing.
    let result = tokio::select! {
      biased;
      reason = aborted => Err(Failure::Thrown(reason)),
      result = session => result,
    };
    drop(hold);
    match result {
      Ok(session) => JsSession::create(&ctx, session),
      Err(failure) => Err(failure.throw(&ctx)),
    }
  })
}

fn ssh_connect<'js>(
  ctx: Ctx<'js>,
  host: Value<'js>,
  options: OptArg<Value<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Class<'js, JsSession>>> + 'js>> {
  const API: &str = "connect";
  const PORT: &str = "an integer from 1 to 65535";
  let host = argument(&ctx, API, "host", &host)?;
  let fields = Fields::of(&ctx, API, options)?;
  let login = read_login(&fields)?;
  let port = match fields.whole("port", PORT)? {
    Some(0) => return Err(fields.must_be("port", PORT)),
    port => port.unwrap_or(SSH_DEFAULT_PORT),
  };
  Ok(log_in(ctx, API, login, move |options| async move { Ok(ssh::connect(&host, port, options)) }))
}

/// A stream a session can run over.
enum Under {
  Net(Rc<forge::net::Conn>),
  #[cfg(feature = "p2p")]
  P2p(Rc<forge::p2p::Stream>),
  Ssh(Rc<ChannelStream>),
}

impl Under {
  fn of(value: &Value<'_>) -> Option<Under> {
    let object = value.as_object()?;
    if let Some(conn) = Class::<NetConn>::from_object(object) {
      return Some(Under::Net(conn.borrow().core()));
    }
    #[cfg(feature = "p2p")]
    if let Some(stream) = Class::<P2pStream>::from_object(object) {
      return Some(Under::P2p(stream.borrow().core()));
    }
    Class::<JsSshStream>::from_object(object).map(|stream| Under::Ssh(stream.borrow().inner.clone()))
  }

  async fn take(self, api: &str) -> Result<Carrier, String> {
    match self {
      Under::Net(conn) => conn.take(api).await.map(Carrier::Net),
      #[cfg(feature = "p2p")]
      Under::P2p(stream) => stream.take_io(api).await.map(Carrier::P2p),
      Under::Ssh(stream) => stream.take(api).await.map(Carrier::Ssh),
    }
  }
}

fn ssh_connect_over<'js>(
  ctx: Ctx<'js>,
  stream: Value<'js>,
  options: OptArg<Value<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Class<'js, JsSession>>> + 'js>> {
  const API: &str = "connectOver";
  let Some(under) = Under::of(&stream) else {
    return Err(type_error(&ctx, API, "the stream must be a Conn, a P2pStream or an SshStream"));
  };
  let login = read_login(&Fields::of(&ctx, API, options)?)?;
  Ok(log_in(ctx, API, login, move |options| async move { Ok(ssh::connect_over(under.take(API).await?, options)) }))
}

// ---- Session -------------------------------------------------------------------

#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "Session")]
pub struct JsSession {
  #[qjs(skip_trace)]
  inner: Session,
}

/// What the console prints of a session, in this order.
const SESSION_FIELDS: [&str; 5] = ["remoteAddress", "hostKey", "authMethod", "algorithms", "banner"];

/// `{ error }` of `session.closed`.
struct Closed(Option<SshError>);

impl<'js> IntoJs<'js> for Closed {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let closed = Object::new(ctx.clone())?;
    let error = self.0.map(|error| error_value(ctx, error)).transpose()?;
    define_field(&closed, "error", or_null(ctx, error)?)?;
    Ok(closed.into_value())
  }
}

impl JsSession {
  /// `hostKey` and `algorithms` are own properties: one object each, for as
  /// long as the session is there.
  fn create<'js>(ctx: &Ctx<'js>, inner: Session) -> rquickjs::Result<Class<'js, JsSession>> {
    let host_key = Neutral(inner.info().host_key.clone().into());
    let algorithms = Neutral(inner.info().algorithms.clone().into());
    let session = Class::instance(ctx.clone(), JsSession { inner })?;
    define_field(&session, "hostKey", host_key)?;
    define_field(&session, "algorithms", algorithms)?;
    Ok(session)
  }
}

#[rquickjs::methods]
impl JsSession {
  #[qjs(constructor)]
  pub fn new(ctx: Ctx<'_>) -> rquickjs::Result<Self> {
    Err(Exception::throw_type(&ctx, "Session: Illegal constructor"))
  }

  #[qjs(get, rename = "remoteAddress")]
  pub fn remote_address<'js>(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    or_null(&ctx, this.borrow().inner.info().remote_address.map(|address| address.ip().to_string()))
  }

  #[qjs(get, rename = "authMethod")]
  pub fn auth_method<'js>(this: Branded<'js, Self>) -> &'static str {
    this.borrow().inner.info().auth_method.as_str()
  }

  #[qjs(get)]
  pub fn banner<'js>(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    or_null(&ctx, this.borrow().inner.info().banner.clone())
  }

  /// One promise, made when the app first asks for it: a session that nobody
  /// watches holds nothing.
  #[qjs(get)]
  pub fn closed<'js>(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let made: Value = js_source::call::<SshSource, _>(&ctx, "closedOf", (this.0.clone(),))?;
    if !made.is_undefined() {
      return Ok(made);
    }
    let closed = this.borrow().inner.closed();
    let hold = PendingOps::of(&ctx).standing("ssh session");
    let promise = with_hold(hold, async move { Ok::<_, SshError>(Closed(closed.await)) }).into_js(&ctx)?;
    js_source::call::<SshSource, ()>(&ctx, "keepClosed", (this.0.clone(), promise.clone()))?;
    Ok(promise)
  }

  pub fn command<'js>(
    this: Branded<'js, Self>,
    ctx: Ctx<'js>,
    line: Value<'js>,
    options: OptArg<Value<'js>>,
  ) -> rquickjs::Result<Object<'js>> {
    const API: &str = "command";
    let line = argument(&ctx, API, "line", &line)?;
    let (options, as_bytes) = read_command(&Fields::of(&ctx, API, options)?)?;
    let command = this.borrow().inner.command(&line, options).map_err(|message| type_error(&ctx, API, &message))?;
    build_command(ctx, command, as_bytes)
  }

  pub fn shell<'js>(
    this: Branded<'js, Self>,
    ctx: Ctx<'js>,
    options: OptArg<Value<'js>>,
  ) -> rquickjs::Result<Promised<impl Future<Output = JsResult<JsChild, SshError>>>> {
    let options = read_shell(&Fields::of(&ctx, "shell", options)?)?;
    let child = this.borrow().inner.shell(options);
    Ok(opening(&ctx, "ssh shell", async move { child.await.map(JsChild) }))
  }

  pub fn subsystem<'js>(
    this: Branded<'js, Self>,
    ctx: Ctx<'js>,
    name: Value<'js>,
    options: OptArg<Value<'js>>,
  ) -> rquickjs::Result<Promised<impl Future<Output = JsResult<JsChild, SshError>>>> {
    const API: &str = "subsystem";
    let name = argument(&ctx, API, "name", &name)?;
    let limits = read_limits(&Fields::of(&ctx, API, options)?)?;
    let child = this.borrow().inner.subsystem(&name, limits).map_err(|message| type_error(&ctx, API, &message))?;
    Ok(opening(&ctx, "ssh subsystem", async move { child.await.map(JsChild) }))
  }

  pub fn connect<'js>(
    this: Branded<'js, Self>,
    ctx: Ctx<'js>,
    host: Value<'js>,
    port: Value<'js>,
  ) -> rquickjs::Result<Promised<impl Future<Output = JsResult<JsConnected, SshError>>>> {
    const API: &str = "connect";
    let host = argument(&ctx, API, "host", &host)?;
    let port = whole(&port).ok_or_else(|| type_error(&ctx, API, "port must be an integer from 1 to 65535"))?;
    let stream = this.borrow().inner.connect(&host, port).map_err(|message| type_error(&ctx, API, &message))?;
    Ok(opening(&ctx, "ssh connection", async move { stream.await.map(JsConnected) }))
  }

  pub fn close<'js>(this: Branded<'js, Self>) {
    this.borrow().inner.close();
  }
}

fn opening<T, E>(
  ctx: &Ctx<'_>,
  kind: &'static str,
  open: impl Future<Output = Result<T, E>>,
) -> Promised<impl Future<Output = JsResult<T, E>>> {
  with_hold(PendingOps::of(ctx).in_flight(kind), open)
}

// ---- Commands and their programs -----------------------------------------------

fn build_command<'js>(ctx: Ctx<'js>, command: Command, as_bytes: bool) -> rquickjs::Result<Object<'js>> {
  let command = Rc::new(command);
  let object = Object::new(ctx.clone())?;
  define_field(&object, "line", command.line())?;
  let output = Function::new(ctx.clone(), {
    let command = command.clone();
    MutFn::from(move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
      let output = command.output();
      Ok(opening(&ctx, "ssh command", async move { output.await.map(|output| Neutral(output.into_value(as_bytes))) }))
    })
  })?;
  define_field(&object, "output", output)?;
  let spawn = MutFn::from(move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
    let child = command.spawn();
    Ok(opening(&ctx, "ssh command", async move { child.await.map(JsChild) }))
  });
  define_field(&object, "spawn", Function::new(ctx, spawn)?)?;
  Ok(object)
}

/// A read of a channel waits on the server: standing.
fn read_hold(ctx: &Ctx<'_>) -> impl Fn() -> Hold + 'static {
  let pending = PendingOps::of(ctx);
  move || pending.standing("ssh read")
}

/// The kind of the hold of a write.
const WRITE: &str = "ssh write";

/// A remote program, for JS.
pub struct JsChild(Child);

impl<'js> IntoJs<'js> for JsChild {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let child = Rc::new(self.0);
    let object = Object::new(ctx.clone())?;
    let stdin = writable_to(
      ctx,
      "RemoteChild.stdin",
      WRITE,
      {
        let child = child.clone();
        move |bytes| Box::pin(child.write(bytes))
      },
      {
        let child = child.clone();
        move || Box::pin(child.close_stdin())
      },
      {
        let child = child.clone();
        move |_reason| Box::pin(child.close_stdin())
      },
    )?;
    define_field(&object, "stdin", stdin)?;
    define_field(&object, "stdout", byte_stream_readable_with(ctx, child.stdout(), read_hold(ctx), throw_read)?)?;
    define_field(&object, "stderr", byte_stream_readable_with(ctx, child.stderr(), read_hold(ctx), throw_read)?)?;

    let kill = Function::new(ctx.clone(), {
      let child = child.clone();
      move |ctx: Ctx<'_>, name: OptArg<Value<'_>>| match name.0.filter(|name| !name.is_undefined()) {
        None => {
          child.kill();
          Ok(())
        }
        Some(name) => {
          let name = argument(&ctx, "kill", "signal", &name)?;
          child.signal(&name).map_err(|message| type_error(&ctx, "kill", &message))
        }
      }
    })?;
    define_field(&object, "kill", kill)?;

    let resize = Function::new(ctx.clone(), {
      let child = child.clone();
      move |ctx: Ctx<'_>, cols: Value<'_>, rows: Value<'_>| {
        let (Some(cols), Some(rows)) = (whole(&cols), whole(&rows)) else {
          return Err(type_error(&ctx, "resize", "cols and rows must be positive integers"));
        };
        child.resize(cols, rows).map_err(|message| type_error(&ctx, "resize", &message))
      }
    })?;
    define_field(&object, "resize", resize)?;

    let status = MutFn::from(move |ctx: Ctx<'_>| -> rquickjs::Result<Promised<_>> {
      let status = child.status();
      let hold = PendingOps::of(&ctx).standing("ssh command");
      Ok(with_hold(hold, async move { status.await.map(|exit| Neutral(exit.into())) }))
    });
    define_field(&object, "status", Function::new(ctx.clone(), status)?)?;
    Ok(object.into_value())
  }
}

// ---- A connection through the server -------------------------------------------

#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "SshStream")]
pub struct JsSshStream {
  #[qjs(skip_trace)]
  inner: Rc<ChannelStream>,
}

/// The result of `session.connect`, for JS.
pub struct JsConnected(ChannelStream);

impl<'js> IntoJs<'js> for JsConnected {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let inner = Rc::new(self.0);
    let readable = byte_stream_readable_with(ctx, inner.readable(), read_hold(ctx), throw_read)?;
    let writable = writable_to(
      ctx,
      "SshStream.writable",
      WRITE,
      {
        let stream = inner.clone();
        move |bytes| Box::pin(stream.write(bytes))
      },
      {
        let stream = inner.clone();
        move || Box::pin(stream.close_write())
      },
      {
        let stream = inner.clone();
        move |reason| {
          stream.abort(reason);
          Box::pin(std::future::ready(Ok::<(), SshError>(())))
        }
      },
    )?;
    let stream = Class::instance(ctx.clone(), JsSshStream { inner })?;
    define_field(&stream, "readable", readable)?;
    define_field(&stream, "writable", writable)?;
    stream.into_js(ctx)
  }
}

#[rquickjs::methods]
impl JsSshStream {
  #[qjs(constructor)]
  pub fn new(ctx: Ctx<'_>) -> rquickjs::Result<Self> {
    Err(Exception::throw_type(&ctx, "SshStream: Illegal constructor"))
  }

  pub fn close<'js>(this: Branded<'js, Self>) {
    this.borrow().inner.close();
  }
}

// ---- Keys and text ---------------------------------------------------------------

fn generate_key<'js>(ctx: Ctx<'js>, options: OptArg<Value<'js>>) -> rquickjs::Result<Neutral> {
  let fields = Fields::of(&ctx, "generateKey", options)?;
  let key_type = match fields.text("type")? {
    None => KeyType::default(),
    Some(name) => KeyType::parse(&name).map_err(|message| fields.error(message))?,
  };
  let comment = fields.text("comment")?.unwrap_or_default();
  let key = ssh::generate_key(key_type, &comment).map_err(|message| fields.error(message))?;
  Ok(Neutral(key.into()))
}

fn parse_private_key<'js>(
  ctx: Ctx<'js>,
  key: Value<'js>,
  options: OptArg<Value<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = JsResult<Neutral, SshError>>>> {
  const API: &str = "parsePrivateKey";
  let key = argument(&ctx, API, "key", &key)?;
  let passphrase = Fields::of(&ctx, API, options)?.text("passphrase")?;
  let parse = ssh::parse_private_key(key, passphrase);
  Ok(opening(&ctx, "ssh key", async move { parse.await.map(|info| Neutral(info.into())) }))
}

fn quote_posix(ctx: Ctx<'_>, args: Value<'_>) -> rquickjs::Result<String> {
  const API: &str = "quotePosix";
  let args = texts(&args)?.ok_or_else(|| type_error(&ctx, API, "args must be an array of strings"))?;
  ssh::quote_posix(&args).map_err(|message| type_error(&ctx, API, &message))
}

// ---- The module --------------------------------------------------------------------

pub struct SshModule;

/// Exports the native class `C`, which the console prints by `fields`. It is
/// there for `instanceof`: its constructor throws.
fn export_class<'js, C: JsClass<'js>>(ctx: &Ctx<'js>, exports: &Exports<'js>, fields: &[&str]) -> rquickjs::Result<()> {
  let (constructor, prototype) = js_source::class::<C>(ctx)?;
  crate::standards_plugins::inspect::define(ctx, &prototype, fields, brand_check::<C>(ctx)?)?;
  exports.export(C::NAME, constructor)?;
  Ok(())
}

impl ModuleDef for SshModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    for name in [
      "connect",
      "connectOver",
      "generateKey",
      "parsePrivateKey",
      "quotePosix",
      "defaultAlgorithms",
      "supportedAlgorithms",
      "Session",
      "SshStream",
      "SshError",
    ] {
      decl.declare(name)?;
    }
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    let source = js_source::build(ctx, &SshSource::SOURCE, ())?;
    js_source::store_internals::<SshSource>(ctx, &source)?;
    exports.export("SshError", js_source::export(ctx, &source, "SshError")?)?;
    export_class::<JsSession>(ctx, exports, &SESSION_FIELDS)?;
    export_class::<JsSshStream>(ctx, exports, &["readable", "writable"])?;
    exports.export("connect", Function::new(ctx.clone(), ssh_connect)?)?;
    exports.export("connectOver", Function::new(ctx.clone(), ssh_connect_over)?)?;
    exports.export("generateKey", Function::new(ctx.clone(), generate_key)?)?;
    exports.export("parsePrivateKey", Function::new(ctx.clone(), parse_private_key)?)?;
    exports.export("quotePosix", Function::new(ctx.clone(), quote_posix)?)?;
    exports.export("defaultAlgorithms", Neutral(ssh::default_algorithms().into()))?;
    exports.export("supportedAlgorithms", Neutral(ssh::supported_algorithms().into()))?;
    Ok(())
  }
}

// The `flux:test/ssh-server` module: `startServer`, an SSH server in this
// process for the tests of flux:ssh (`forge::ssh::test_server`). Thin FFI: the
// server, what its programs do and what it records are forge's. Typed in
// flux/tests/ssh-server.d.ts and not in the published types.
//
// Behind the `ssh-test-server` feature, which flux/Makefile turns on for a
// `flux` that is not published.

use std::cell::RefCell;
use std::rc::Rc;

use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::{Ctx, Exception, Function, JsLifetime, Object, Value};

use forge::ssh::test_server::{Fault, LoginRule, Round, ServerOptions, TestServer};

use crate::forge_plugins::ssh::read_algorithms;
use crate::plugins::marshal::{define_field, JsArray, OptArg};
use crate::plugins::options::{one_or_more, Fields};
use crate::plugins::value::Neutral;

pub const MODULE_NAME: &str = "flux:test/ssh-server";

const API: &str = "startServer";
const COUNT: &str = "a whole number";

/// The objects of the array under `name`.
fn records<'js>(ctx: &Ctx<'js>, fields: &Fields<'js>, name: &str) -> rquickjs::Result<Vec<Fields<'js>>> {
  let Some(value) = fields.value(name)? else { return Ok(Vec::new()) };
  one_or_more(value)?.into_iter().map(|value| Fields::of(ctx, API, OptArg(Some(value)))).collect()
}

fn read_login<'js>(ctx: &Ctx<'js>, login: &Fields<'js>) -> rquickjs::Result<LoginRule> {
  if let Some(password) = login.text("password")? {
    return Ok(LoginRule::Password(password));
  }
  if let Some(fingerprint) = login.text("key")? {
    return Ok(LoginRule::Key(fingerprint));
  }
  let mut rounds = Vec::new();
  for round in records(ctx, login, "rounds")? {
    let mut prompts = Vec::new();
    for prompt in records(ctx, &round, "prompts")? {
      let echo = prompt.value("echo")?.and_then(|echo| echo.as_bool()).unwrap_or(false);
      prompts.push((prompt.text("text")?.unwrap_or_default(), echo));
    }
    rounds.push(Round {
      name: round.text("name")?.unwrap_or_default(),
      instructions: round.text("instructions")?.unwrap_or_default(),
      prompts,
      answers: round.texts("answers")?.unwrap_or_default(),
    });
  }
  Ok(if rounds.is_empty() { LoginRule::None } else { LoginRule::Interactive(rounds) })
}

fn read_options<'js>(ctx: &Ctx<'js>, fields: &Fields<'js>) -> rquickjs::Result<ServerOptions> {
  let mut options = ServerOptions {
    host_keys: fields.texts("hostKeys")?.unwrap_or_default(),
    algorithms: read_algorithms(fields, "algorithms")?,
    banner: fields.text("banner")?,
    env: fields.texts("env")?.unwrap_or_default(),
    ..Default::default()
  };
  for login in records(ctx, fields, "logins")? {
    options.rules.push(read_login(ctx, &login)?);
  }
  options.every_rule = fields.value("everyLogin")?.and_then(|every| every.as_bool()).unwrap_or(false);
  if let Some(window) = fields.whole("window", COUNT)? {
    options.window = window;
  }
  for subsystem in records(ctx, fields, "subsystems")? {
    let part = |name| Ok::<_, rquickjs::Error>(subsystem.text(name)?.unwrap_or_default());
    options.subsystems.push((part("name")?, part("script")?));
  }
  if let Some(shell) = fields.text("shell")? {
    options.shell = shell;
  }
  if let Some(name) = fields.text("fault")? {
    options.fault = Some(Fault::parse(&name).ok_or_else(|| fields.error(format!("no fault is named {name}")))?);
  }
  Ok(options)
}

/// The servers of this engine: one runs until `close` or the end of the
/// engine, also when the test drops its handle.
#[derive(Default, JsLifetime)]
struct Servers(RefCell<Vec<Rc<RefCell<Option<TestServer>>>>>);

fn start_server<'js>(ctx: Ctx<'js>, options: OptArg<Value<'js>>) -> rquickjs::Result<Object<'js>> {
  let options = read_options(&ctx, &Fields::of(&ctx, API, options)?)?;
  let server = TestServer::start(options).map_err(|message| Exception::throw_message(&ctx, &message))?;
  let object = Object::new(ctx.clone())?;
  define_field(&object, "host", server.address().ip().to_string())?;
  define_field(&object, "port", server.address().port())?;
  define_field(
    &object,
    "hostKeys",
    JsArray(server.host_keys().iter().map(|key| Neutral(key.clone().into())).collect()),
  )?;

  // `None` once it is closed.
  let server = Rc::new(RefCell::new(Some(server)));
  if ctx.userdata::<Servers>().is_none() {
    ctx.store_userdata(Servers::default())?;
  }
  if let Some(servers) = ctx.userdata::<Servers>() {
    servers.0.borrow_mut().push(server.clone());
  }
  let running = |ctx: &Ctx<'_>| Exception::throw_message(ctx, "The test server is closed");
  let record = Function::new(ctx.clone(), {
    let server = server.clone();
    move |ctx: Ctx<'_>| match &*server.borrow() {
      Some(server) => Ok(Neutral(server.record().into())),
      None => Err(running(&ctx)),
    }
  })?;
  define_field(&object, "record", record)?;
  let disconnect = Function::new(ctx.clone(), {
    let server = server.clone();
    move |ctx: Ctx<'_>, text: String| match &*server.borrow() {
      Some(server) => {
        server.disconnect(&text);
        Ok(())
      }
      None => Err(running(&ctx)),
    }
  })?;
  define_field(&object, "disconnect", disconnect)?;
  let close = Function::new(ctx.clone(), move || drop(server.take()))?;
  define_field(&object, "close", close)?;
  Ok(object)
}

pub struct SshServerModule;

impl ModuleDef for SshServerModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare(API)?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    exports.export(API, Function::new(ctx.clone(), start_server)?)?;
    Ok(())
  }
}

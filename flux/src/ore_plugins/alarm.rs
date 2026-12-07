//! `flux:alarm`: `setAlarm`, `clearAlarm` and `listAlarms`, a thin
//! marshalling layer over `ore::alarm`'s `Session`, the session this
//! engine keeps. ore owns the schedule, its file and the platform arm;
//! this validates the arguments, reads the project's declarations (an
//! excluded `alarm` refuses every call, an excluded `exact-alarm` never
//! asks for exact) and turns a record into a frozen object. A set holds
//! the engine as work in flight until the alarm is stored and armed, so
//! `settle` waits on that. An exact set whose permission is asked for
//! resolves later, at the user's answer (`ore::alarm::set`), without a
//! hold: the alarm is safe, stored and armed inexact, and an engine that
//! ends first (a background run going idle) leaves that promise unsettled
//! rather than wait on the user. A session
//! set to record only arms nothing and writes nothing, as a test host's
//! engine does.

use std::future::Future;
use std::sync::Arc;

use ore::alarm::{Alarm, AlarmError, Record, Session};
use ore::availability::{Availability, Facility};
use ore::permission::Permission;
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::Promised;
use rquickjs::{Ctx, Exception, Function, IntoJs, JsLifetime, Object, Value};
use tokio::sync::oneshot;

use crate::plugins::js_error::named_error;

#[derive(Clone, JsLifetime)]
struct AlarmState(#[qjs(skip_trace)] Arc<Session>);

/// Store the alarm session in userdata. Runs at engine init, before any
/// module import.
pub(crate) fn store_state(ctx: &Ctx<'_>) {
  ctx.store_userdata(AlarmState(Session::new())).expect("store alarm state");
}

/// This engine's alarm session, for the embedder's test verb and control
/// surface.
pub fn session(ctx: &Ctx<'_>) -> Option<Arc<Session>> {
  ctx.userdata::<AlarmState>().map(|s| s.0.clone())
}

/// Never reach the platform or the schedule file in this engine: the
/// alarms live in the session, armed nowhere (a test host's engine, a
/// render). Every call then works, so the engine reports the facility
/// available in this session whatever the platform has.
pub fn set_record_only(ctx: &Ctx<'_>) {
  let Some(session) = session(ctx) else {
    return;
  };
  if session.is_record_only() {
    return;
  }
  session.set_record_only();
  crate::availability::set_override(ctx, Facility::Alarm, Availability::Available);
}

/// The `flux:alarm` module.
pub struct AlarmModule;

impl ModuleDef for AlarmModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare("setAlarm")?;
    decl.declare("clearAlarm")?;
    decl.declare("listAlarms")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    exports.export("setAlarm", Function::new(ctx.clone(), set_alarm)?)?;
    exports.export("clearAlarm", Function::new(ctx.clone(), clear_alarm)?)?;
    exports.export("listAlarms", Function::new(ctx.clone(), list_alarms)?)?;
    Ok(())
  }
}

/// The session, or the refusal of `api`: the project declared it does not
/// use alarms (`NotSupportedError`, as where the platform has none), or
/// the engine keeps no session.
fn usable_session(ctx: &Ctx<'_>, api: &str) -> rquickjs::Result<Arc<Session>> {
  if crate::capability_excluded(ctx, Facility::Alarm.name()) {
    return Err(ctx.throw(named_error(ctx, "NotSupportedError", &format!("{api}: the project does not use alarm"))?));
  }
  session(ctx).ok_or_else(|| Exception::throw_message(ctx, &format!("{api}: no alarm session in this engine")))
}

/// The id argument: a non-empty string.
fn id_of(ctx: &Ctx<'_>, id: Value<'_>, api: &str) -> rquickjs::Result<String> {
  let Some(id) = id.as_string().map(|s| s.to_string()).transpose()? else {
    return Err(Exception::throw_type(ctx, &format!("{api}: pass the alarm id as a string")));
  };
  if id.is_empty() {
    return Err(Exception::throw_type(ctx, &format!("{api}: the alarm id must not be empty")));
  }
  Ok(id)
}

/// A field of `options` that is neither undefined nor null.
fn field<'js>(options: &Object<'js>, key: &str) -> rquickjs::Result<Option<Value<'js>>> {
  let value: Value = options.get(key)?;
  Ok((!value.is_undefined() && !value.is_null()).then_some(value))
}

/// Whether `value` is an integer a double holds exactly and an i64 too.
fn whole_ms(value: f64) -> Option<i64> {
  // 2^53: past it a double skips integers.
  const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
  (value.is_finite() && value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER).then_some(value as i64)
}

/// The alarm `id` and `options` name: `at` a whole number of epoch ms not
/// before the epoch, `every` a whole number of ms above zero, `data` a
/// string, `exact` a boolean.
fn alarm_of<'js>(ctx: &Ctx<'js>, id: String, options: Value<'js>) -> rquickjs::Result<Alarm> {
  const API: &str = "setAlarm";
  let Some(options) = options.as_object() else {
    return Err(Exception::throw_type(
      ctx,
      &format!("{API}: pass the options as an object, like {{ at: Date.now() + 60000 }}"),
    ));
  };
  let at = match field(options, "at")?.and_then(|at| at.as_number()).and_then(whole_ms) {
    Some(at) if at >= 0 => at,
    _ => return Err(Exception::throw_range(ctx, &format!("{API}: at must be a whole number of ms since the epoch"))),
  };
  let every = match field(options, "every")? {
    None => None,
    Some(every) => match every.as_number().and_then(whole_ms) {
      Some(every) if every > 0 => Some(every),
      _ => return Err(Exception::throw_range(ctx, &format!("{API}: every must be a whole number of ms above zero"))),
    },
  };
  let data = match field(options, "data")? {
    None => String::new(),
    Some(data) => match data.as_string() {
      Some(data) => data.to_string()?,
      None => return Err(Exception::throw_type(ctx, &format!("{API}: data must be a string"))),
    },
  };
  let exact = match field(options, "exact")? {
    None => false,
    Some(exact) => match exact.as_bool() {
      Some(exact) => exact,
      None => return Err(Exception::throw_type(ctx, &format!("{API}: exact must be true or false"))),
    },
  };
  // A project that does not declare exact-alarm has no such permission to
  // ask for: the alarm is set inexact, as the record then says.
  let exact = exact && !crate::capability_excluded(ctx, Permission::ExactAlarm.name());
  Ok(Alarm { id, at, every, data, exact })
}

/// `setAlarm(id, options)`: set (or replace) the alarm `id`; resolves with
/// its record.
fn set_alarm<'js>(
  ctx: Ctx<'js>,
  id: Value<'js>,
  options: Value<'js>,
) -> rquickjs::Result<Promised<impl Future<Output = Answered<RecordJs>>>> {
  const API: &str = "setAlarm";
  let id = id_of(&ctx, id, API)?;
  let alarm = alarm_of(&ctx, id, options)?;
  let session = usable_session(&ctx, API)?;
  let hold = crate::pending::PendingOps::of(&ctx).in_flight(API);
  let (tx, rx) = oneshot::channel();
  session.set(
    alarm,
    Box::new(move || drop(hold)),
    Box::new(move |answer| {
      tx.send(answer).ok();
    }),
  );
  Ok(Promised(async move {
    let answer = rx.await.unwrap_or_else(|_| Err(AlarmError::Failed("the platform did not answer".to_string())));
    Answered(API, answer.map(RecordJs))
  }))
}

/// `clearAlarm(id)`: remove the alarm `id`; resolves true when there was
/// one.
fn clear_alarm<'js>(ctx: Ctx<'js>, id: Value<'js>) -> rquickjs::Result<Promised<impl Future<Output = Answered<bool>>>> {
  const API: &str = "clearAlarm";
  let id = id_of(&ctx, id, API)?;
  let session = usable_session(&ctx, API)?;
  let answer = session.clear(&id);
  Ok(Promised(async move { Answered(API, answer) }))
}

/// `listAlarms()`: every alarm's record, in the order they were first set.
fn list_alarms(ctx: Ctx<'_>) -> rquickjs::Result<Promised<impl Future<Output = Answered<Vec<RecordJs>>>>> {
  const API: &str = "listAlarms";
  let session = usable_session(&ctx, API)?;
  let answer = session.list().map(|records| records.into_iter().map(RecordJs).collect());
  Ok(Promised(async move { Answered(API, answer) }))
}

/// A record as the app reads it: a frozen `{ id, at, every?, data, exact,
/// missed }`, `exact` what the platform armed.
struct RecordJs(Record);

impl<'js> IntoJs<'js> for RecordJs {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let Record { alarm, armed_exact, missed } = self.0;
    let record = Object::new(ctx.clone())?;
    record.set("id", alarm.id)?;
    // Epoch ms stay exact in a double up to 2^53.
    record.set("at", alarm.at as f64)?;
    if let Some(every) = alarm.every {
      record.set("every", every as f64)?;
    }
    record.set("data", alarm.data)?;
    record.set("exact", armed_exact)?;
    record.set("missed", missed)?;
    let object: Object = ctx.globals().get("Object")?;
    let freeze: Function = object.get("freeze")?;
    freeze.call::<_, ()>((record.clone(),))?;
    Ok(record.into_value())
  }
}

/// A settled call of `api`: its value, or a rejection named for why it
/// did not work.
struct Answered<T>(&'static str, Result<T, AlarmError>);

impl<'js, T: IntoJs<'js>> IntoJs<'js> for Answered<T> {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let Answered(api, answer) = self;
    match answer {
      Ok(value) => value.into_js(ctx),
      Err(error @ AlarmError::Unavailable) => {
        Err(ctx.throw(named_error(ctx, "NotSupportedError", &format!("{api}: {error}"))?))
      }
      Err(AlarmError::Invalid(message)) => Err(Exception::throw_type(ctx, &format!("{api}: {message}"))),
      Err(error @ (AlarmError::NotOpen | AlarmError::Failed(_))) => {
        Err(Exception::throw_message(ctx, &format!("{api}: {error}")))
      }
    }
  }
}

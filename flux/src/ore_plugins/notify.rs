//! `flux:notify`: `notify`, `cancelNotification` and `notifications`, a
//! thin marshalling layer over `ore::notify`'s `Session`, the session this
//! engine keeps. ore owns the store, its file, the permission flow and the
//! platform arm; this validates the arguments, reads the project's
//! declarations (an excluded `notify` refuses every call, an excluded
//! `alarm` or `exact-wake` never asks for the alarm's permissions) and turns a
//! record into a frozen object. A set holds the engine as work in flight
//! until the notification is posted, or stored and armed, so `settle`
//! waits on that. A set whose permission is asked for resolves later, at
//! the user's answer, without a hold: an engine that ends first (a
//! background run going idle) leaves that promise unsettled rather than
//! wait on the user. A session set to record only posts nothing, arms
//! nothing and writes nothing, as a test host's engine does.

use std::future::Future;
use std::sync::Arc;

use ore::availability::{Availability, Facility};
use ore::notify::{Action, Kind, Notification, NotifyError, Record, Session, Sound, MAX_ACTIONS};
use ore::permission::Permission;
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::Promised;
use rquickjs::{Array, Ctx, Exception, Function, IntoJs, JsLifetime, Object, Value};
use tokio::sync::oneshot;

use crate::plugins::js_error::named_error;
use crate::plugins::marshal::array_length;

#[derive(Clone, JsLifetime)]
struct NotifyState(#[qjs(skip_trace)] Arc<Session>);

/// Store the notification session in userdata. Runs at engine init, before
/// any module import.
pub(crate) fn store_state(ctx: &Ctx<'_>) {
  ctx.store_userdata(NotifyState(Session::new())).expect("store notify state");
}

/// This engine's notification session, for the embedder's test verb and
/// control surface.
pub fn session(ctx: &Ctx<'_>) -> Option<Arc<Session>> {
  ctx.userdata::<NotifyState>().map(|s| s.0.clone())
}

/// Never reach the platform or the store file in this engine: the timed
/// notifications live in the session, nothing is posted or armed (a test
/// host's engine, a render). Every call then works, so the engine reports
/// the facility available in this session whatever the platform has.
pub fn set_record_only(ctx: &Ctx<'_>) {
  let Some(session) = session(ctx) else {
    return;
  };
  if session.is_record_only() {
    return;
  }
  session.set_record_only();
  crate::availability::set_override(ctx, Facility::Notify, Availability::Available);
}

/// The `flux:notify` module.
pub struct NotifyModule;

impl ModuleDef for NotifyModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare("notify")?;
    decl.declare("cancelNotification")?;
    decl.declare("notifications")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    exports.export("notify", Function::new(ctx.clone(), notify)?)?;
    exports.export("cancelNotification", Function::new(ctx.clone(), cancel_notification)?)?;
    exports.export("notifications", Function::new(ctx.clone(), notifications)?)?;
    Ok(())
  }
}

/// The session, or the refusal of `api`: the project declared it does not
/// use notifications (`NotSupportedError`, as where the platform has
/// none), or the engine keeps no session.
fn usable_session(ctx: &Ctx<'_>, api: &str) -> rquickjs::Result<Arc<Session>> {
  if crate::capability_excluded(ctx, Facility::Notify.name()) {
    return Err(ctx.throw(named_error(ctx, "NotSupportedError", &format!("{api}: the project does not use notify"))?));
  }
  session(ctx).ok_or_else(|| Exception::throw_message(ctx, &format!("{api}: no notify session in this engine")))
}

/// The id argument: a non-empty string.
fn id_of(ctx: &Ctx<'_>, id: Value<'_>, api: &str) -> rquickjs::Result<String> {
  let Some(id) = id.as_string().map(|s| s.to_string()).transpose()? else {
    return Err(Exception::throw_type(ctx, &format!("{api}: pass the notification id as a string")));
  };
  if id.is_empty() {
    return Err(Exception::throw_type(ctx, &format!("{api}: the notification id must not be empty")));
  }
  Ok(id)
}

/// A field of `object` that is neither undefined nor null.
fn field<'js>(object: &Object<'js>, key: &str) -> rquickjs::Result<Option<Value<'js>>> {
  let value: Value = object.get(key)?;
  Ok((!value.is_undefined() && !value.is_null()).then_some(value))
}

/// Whether `value` is an integer a double holds exactly and an i64 too.
fn whole_ms(value: f64) -> Option<i64> {
  // 2^53: past it a double skips integers.
  const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
  (value.is_finite() && value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER).then_some(value as i64)
}

/// The string field `key` of `object`: absent is None, a non-string or,
/// with `non_empty`, an empty string throws a TypeError naming `what`.
fn string_field(
  ctx: &Ctx<'_>,
  object: &Object<'_>,
  key: &str,
  what: &str,
  non_empty: bool,
) -> rquickjs::Result<Option<String>> {
  const API: &str = "notify";
  let Some(value) = field(object, key)? else {
    return Ok(None);
  };
  let Some(text) = value.as_string().map(|s| s.to_string()).transpose()? else {
    return Err(Exception::throw_type(ctx, &format!("{API}: {what} must be a string")));
  };
  if non_empty && text.is_empty() {
    return Err(Exception::throw_type(ctx, &format!("{API}: {what} must not be empty")));
  }
  Ok(Some(text))
}

/// The boolean field `key` of `object`: absent is false, a non-boolean
/// throws a TypeError naming `what`.
fn bool_field(ctx: &Ctx<'_>, object: &Object<'_>, key: &str, what: &str) -> rquickjs::Result<bool> {
  match field(object, key)? {
    None => Ok(false),
    Some(value) => match value.as_bool() {
      Some(value) => Ok(value),
      None => Err(Exception::throw_type(ctx, &format!("notify: {what} must be true or false"))),
    },
  }
}

/// The vocabulary names of `names` as a sentence part: "a, b or c".
fn one_of(names: &[&str]) -> String {
  match names.split_last() {
    Some((last, [])) => last.to_string(),
    Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
    None => String::new(),
  }
}

/// The `actions` option: an array of at most `MAX_ACTIONS` objects `{ id,
/// label, opens? }`, the ids and labels non-empty strings, the ids
/// distinct.
fn actions_of(ctx: &Ctx<'_>, options: &Object<'_>) -> rquickjs::Result<Vec<Action>> {
  const API: &str = "notify";
  let Some(actions) = field(options, "actions")? else {
    return Ok(Vec::new());
  };
  let Some(actions) = actions.as_array() else {
    return Err(Exception::throw_type(ctx, &format!("{API}: actions must be an array")));
  };
  // Read the length as a number: `Array::len` aborts on a sparse array
  // longer than an int32.
  let length = array_length(actions)?;
  if length > MAX_ACTIONS {
    return Err(Exception::throw_range(ctx, &format!("{API}: a notification carries at most {MAX_ACTIONS} actions")));
  }
  let mut out: Vec<Action> = Vec::with_capacity(length);
  for index in 0..length {
    let action: Value = actions.get(index)?;
    let Some(action) = action.as_object() else {
      return Err(Exception::throw_type(ctx, &format!("{API}: an action must be an object, like {{ id, label }}")));
    };
    let Some(id) = string_field(ctx, action, "id", "an action id", true)? else {
      return Err(Exception::throw_type(ctx, &format!("{API}: an action id must be a string")));
    };
    let Some(label) = string_field(ctx, action, "label", "an action label", true)? else {
      return Err(Exception::throw_type(ctx, &format!("{API}: an action label must be a string")));
    };
    let opens = bool_field(ctx, action, "opens", "an action's opens")?;
    if out.iter().any(|earlier| earlier.id == id) {
      return Err(Exception::throw_type(ctx, &format!("{API}: the action id {id:?} is used twice")));
    }
    out.push(Action { id, label, opens });
  }
  Ok(out)
}

/// The notification `id` and `options` name: `title` a non-empty string,
/// `body` a string, `at` a whole number of epoch ms not before the epoch,
/// `every` a whole number of ms above zero with an `at`, `sound` and
/// `kind` from their vocabularies, `actions` (see `actions_of`), `quiet` a
/// boolean.
fn notification_of<'js>(ctx: &Ctx<'js>, id: String, options: Value<'js>) -> rquickjs::Result<Notification> {
  const API: &str = "notify";
  let Some(options) = options.as_object() else {
    return Err(Exception::throw_type(
      ctx,
      &format!("{API}: pass the options as an object, like {{ title: \"Hello\" }}"),
    ));
  };
  let Some(title) = string_field(ctx, options, "title", "title", true)? else {
    return Err(Exception::throw_type(ctx, &format!("{API}: title must be a string")));
  };
  let body = string_field(ctx, options, "body", "body", false)?.unwrap_or_default();
  let at = match field(options, "at")? {
    None => None,
    Some(at) => match at.as_number().and_then(whole_ms) {
      Some(at) if at >= 0 => Some(at),
      _ => return Err(Exception::throw_range(ctx, &format!("{API}: at must be a whole number of ms since the epoch"))),
    },
  };
  let every = match field(options, "every")? {
    None => None,
    Some(every) => match every.as_number().and_then(whole_ms) {
      Some(every) if every > 0 => Some(every),
      _ => return Err(Exception::throw_range(ctx, &format!("{API}: every must be a whole number of ms above zero"))),
    },
  };
  if every.is_some() && at.is_none() {
    return Err(Exception::throw_type(ctx, &format!("{API}: every needs at, the time of the first one")));
  }
  let kind = match string_field(ctx, options, "kind", "kind", false)? {
    None => Kind::Notification,
    Some(name) => match Kind::from_name(&name) {
      Some(kind) => kind,
      None => {
        let names: Vec<&str> = Kind::ALL.iter().map(|kind| kind.name()).collect();
        return Err(Exception::throw_type(ctx, &format!("{API}: unknown kind {name:?}; one of {}", one_of(&names))));
      }
    },
  };
  // An alarm sounds as one by default, degraded or not.
  let sound = match string_field(ctx, options, "sound", "sound", false)? {
    None if kind == Kind::Alarm => Sound::Alarm,
    None => Sound::Default,
    Some(name) => match Sound::from_name(&name) {
      Some(sound) => sound,
      None => {
        let names: Vec<&str> = Sound::ALL.iter().map(|sound| sound.name()).collect();
        return Err(Exception::throw_type(ctx, &format!("{API}: unknown sound {name:?}; one of {}", one_of(&names))));
      }
    },
  };
  let actions = actions_of(ctx, options)?;
  let quiet = bool_field(ctx, options, "quiet", "quiet")?;
  // A project that does not declare alarm or exact-wake has no such
  // permission to ask for: ore never asks, and presents the alarm as a
  // notification (the record then says so) on the alarm channel.
  let ask_alarm = !crate::capability_excluded(ctx, Permission::Alarm.name())
    && !crate::capability_excluded(ctx, Permission::ExactWake.name());
  Ok(Notification { id, title, body, at, every, sound, actions, kind, quiet, ask_alarm })
}

/// `notify(id, options)`: post (or replace) the notification `id`, now or
/// at `at`; resolves with its record.
fn notify<'js>(
  ctx: Ctx<'js>,
  id: Value<'js>,
  options: Value<'js>,
) -> rquickjs::Result<Promised<impl Future<Output = Answered<RecordJs>>>> {
  const API: &str = "notify";
  let id = id_of(&ctx, id, API)?;
  let notification = notification_of(&ctx, id, options)?;
  let session = usable_session(&ctx, API)?;
  let hold = crate::pending::PendingOps::of(&ctx).in_flight(API);
  let (tx, rx) = oneshot::channel();
  session.set(
    notification,
    Box::new(move || drop(hold)),
    Box::new(move |answer| {
      tx.send(answer).ok();
    }),
  );
  Ok(Promised(async move {
    let answer = rx.await.unwrap_or_else(|_| Err(NotifyError::Failed("the platform did not answer".to_string())));
    Answered(API, answer.map(RecordJs))
  }))
}

/// `cancelNotification(id)`: remove the notification `id` and take it down
/// where it shows; resolves true when a record existed.
fn cancel_notification<'js>(
  ctx: Ctx<'js>,
  id: Value<'js>,
) -> rquickjs::Result<Promised<impl Future<Output = Answered<bool>>>> {
  const API: &str = "cancelNotification";
  let id = id_of(&ctx, id, API)?;
  let session = usable_session(&ctx, API)?;
  let answer = session.clear(&id);
  Ok(Promised(async move { Answered(API, answer) }))
}

/// `notifications()`: every notification that waits for its time (and the
/// repeats), in the order they were first set.
fn notifications(ctx: Ctx<'_>) -> rquickjs::Result<Promised<impl Future<Output = Answered<Vec<RecordJs>>>>> {
  const API: &str = "notifications";
  let session = usable_session(&ctx, API)?;
  let answer = session.list().map(|records| records.into_iter().map(RecordJs).collect());
  Ok(Promised(async move { Answered(API, answer) }))
}

/// Freeze `object` in place.
fn freeze<'js>(ctx: &Ctx<'js>, object: &Object<'js>) -> rquickjs::Result<()> {
  let global: Object = ctx.globals().get("Object")?;
  let freeze: Function = global.get("freeze")?;
  freeze.call::<_, ()>((object.clone(),))
}

/// A record as the app reads it: a frozen `{ id, title, body, at?, every?,
/// sound, actions, kind, quiet }`, the actions a frozen array of frozen `{
/// id, label, opens }`, `kind` what the platform presents.
struct RecordJs(Record);

impl<'js> IntoJs<'js> for RecordJs {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let Record { notification, kind } = self.0;
    let record = Object::new(ctx.clone())?;
    record.set("id", notification.id)?;
    record.set("title", notification.title)?;
    record.set("body", notification.body)?;
    // Epoch ms stay exact in a double up to 2^53.
    if let Some(at) = notification.at {
      record.set("at", at as f64)?;
    }
    if let Some(every) = notification.every {
      record.set("every", every as f64)?;
    }
    record.set("sound", notification.sound.name())?;
    let actions = Array::new(ctx.clone())?;
    for (index, action) in notification.actions.into_iter().enumerate() {
      let object = Object::new(ctx.clone())?;
      object.set("id", action.id)?;
      object.set("label", action.label)?;
      object.set("opens", action.opens)?;
      freeze(ctx, &object)?;
      actions.set(index, object)?;
    }
    freeze(ctx, actions.as_object())?;
    record.set("actions", actions)?;
    record.set("kind", kind.name())?;
    record.set("quiet", notification.quiet)?;
    freeze(ctx, &record)?;
    Ok(record.into_value())
  }
}

/// A settled call of `api`: its value, or a rejection named for why it
/// did not work.
struct Answered<T>(&'static str, Result<T, NotifyError>);

impl<'js, T: IntoJs<'js>> IntoJs<'js> for Answered<T> {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let Answered(api, answer) = self;
    match answer {
      Ok(value) => value.into_js(ctx),
      Err(error @ NotifyError::Unavailable) => {
        Err(ctx.throw(named_error(ctx, "NotSupportedError", &format!("{api}: {error}"))?))
      }
      Err(error @ NotifyError::NotAllowed) => {
        Err(ctx.throw(named_error(ctx, "NotAllowedError", &format!("{api}: {error}"))?))
      }
      Err(NotifyError::Invalid(message)) => Err(Exception::throw_type(ctx, &format!("{api}: {message}"))),
      Err(error @ (NotifyError::NotOpen | NotifyError::Failed(_))) => {
        Err(Exception::throw_message(ctx, &format!("{api}: {error}")))
      }
    }
  }
}

//! `flux:discovery`: `advertise` and `browse`, a thin marshalling layer over
//! `ore::discovery`'s `Session`, the session this engine keeps. ore owns the
//! platform arms, the state of the services and the events made of it, and
//! the rules for a type, a name and a TXT; this reads the arguments, checks
//! the type against the ones the app's project declares, and turns a
//! service into an object.
//!
//! What holds the engine: a call until its answer and a `close` until the
//! withdrawal are work in flight; a loop over a browser, a read of `closed`
//! and an `onRename` callback are standing. An advertisement or a browser
//! that nobody watches holds nothing, as a listener in `flux:net`: when the
//! engine ends they are withdrawn.
//!
//! In a session set to stay local (a test host's engine) an advertisement
//! is seen by the browsers of this engine only.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;

use ore::availability::{Availability, Facility};
use ore::discovery::{
  Advertisement, Browser, DiscoveryError, Event, Events, Offer, Service, Session, DEFAULT_MAX_SERVICES,
  DEFAULT_START_TIMEOUT,
};
use rquickjs::atom::PredefinedAtom;
use rquickjs::class::Trace;
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::Promised;
use rquickjs::{Class, Ctx, Exception, Function, IntoJs, JsLifetime, Object, Value};

use crate::pending::PendingOps;
use crate::plugins::events::{clear_listeners, emit_event, register_listener};
use crate::plugins::js_error::{throw_dom_exception, JsResult, ThrowJs};
use crate::plugins::marshal::{define_field, iter_result, mark_observed, with_hold, Branded, JsArray, OptArg};
use crate::plugins::options::{text, Fields};

/// The key of package.json an app names its types under, for the messages.
const DECLARATION: &str = "solidrt.discovery";

#[derive(Clone, JsLifetime)]
struct DiscoveryState(#[qjs(skip_trace)] Rc<Inner>);

struct Inner {
  session: Arc<Session>,
  // The types the app's project declares; None where no project says.
  declared: RefCell<Option<Vec<String>>>,
  // Tells the listeners of one advertisement from another's.
  next_advertisement: Cell<u64>,
}

/// Store the discovery session in userdata. Runs at engine init, before any
/// module import.
pub(crate) fn store_state(ctx: &Ctx<'_>) {
  let inner = Inner { session: Session::new(), declared: RefCell::default(), next_advertisement: Cell::default() };
  ctx.store_userdata(DiscoveryState(Rc::new(inner))).expect("store discovery state");
}

fn state(ctx: &Ctx<'_>) -> Option<DiscoveryState> {
  ctx.userdata::<DiscoveryState>().map(|state| (*state).clone())
}

/// Never reach the network in this engine: its advertisements are seen by
/// its own browsers only (a test host's engine, a render). Every call then
/// works, so the engine reports the facility available whatever the
/// platform has.
pub fn set_record_only(ctx: &Ctx<'_>) {
  if let Some(state) = state(ctx) {
    state.0.session.set_local();
    crate::availability::set_override(ctx, Facility::Discovery, Availability::Available);
  }
}

/// Allow only `types` in this engine: the ones the app's project declares.
/// A call for another rejects on every platform, as it would on the ones
/// that check the declaration themselves (iOS). Without this call every
/// type is allowed (a file with no project).
pub fn set_declared_types(ctx: &Ctx<'_>, types: Vec<String>) {
  if let Some(state) = state(ctx) {
    *state.0.declared.borrow_mut() = Some(types);
  }
}

/// What an isolate takes over from `ctx`'s engine: the declared types, and
/// whether the session stays local.
pub(crate) fn inherited(ctx: &Ctx<'_>) -> impl FnOnce(&Ctx<'_>) + Send + 'static {
  let state = state(ctx);
  let local = state.as_ref().is_some_and(|state| state.0.session.is_local());
  let declared = state.and_then(|state| state.0.declared.borrow().clone());
  move |ctx| {
    if local {
      set_record_only(ctx);
    }
    if let Some(types) = declared {
      set_declared_types(ctx, types);
    }
  }
}

/// The `flux:discovery` module.
pub struct DiscoveryModule;

impl ModuleDef for DiscoveryModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare("advertise")?;
    decl.declare("browse")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    exports.export("advertise", Function::new(ctx.clone(), advertise)?)?;
    exports.export("browse", Function::new(ctx.clone(), browse)?)?;
    // The console prints these by their getters.
    crate::standards_plugins::inspect::define_class::<JsAdvertisement>(ctx, &["name"]);
    crate::standards_plugins::inspect::define_class::<JsBrowser>(ctx, &["services"]);
    Ok(())
  }
}

/// A failed call as JS sees it, named for why it did not work.
struct Refused(&'static str, DiscoveryError);

impl ThrowJs for Refused {
  fn throw(self, ctx: &Ctx<'_>) -> rquickjs::Error {
    let Refused(api, error) = self;
    let message = format!("{api}: {error}");
    match error {
      DiscoveryError::Unavailable => throw_dom_exception(ctx, "NotSupportedError", &message),
      DiscoveryError::NotAllowed => throw_dom_exception(ctx, "NotAllowedError", &message),
      DiscoveryError::TimedOut => throw_dom_exception(ctx, "TimeoutError", &message),
      DiscoveryError::Invalid(_) => Exception::throw_type(ctx, &message),
      DiscoveryError::Failed(_) => Exception::throw_message(ctx, &message),
    }
  }
}

/// A call the app's project does not allow: the message says what to do.
struct Undeclared(String);

/// Why a call has no answer of ore's.
enum CallError {
  Undeclared(Undeclared),
  Refused(Refused),
}

impl ThrowJs for CallError {
  fn throw(self, ctx: &Ctx<'_>) -> rquickjs::Error {
    match self {
      CallError::Undeclared(Undeclared(message)) => throw_dom_exception(ctx, "NotSupportedError", &message),
      CallError::Refused(refused) => refused.throw(ctx),
    }
  }
}

/// Whether the app's project allows `api` for `service_type`.
fn allowed(ctx: &Ctx<'_>, inner: &Inner, api: &str, service_type: &str) -> Result<(), Undeclared> {
  let types = inner.declared.borrow();
  // Types are DNS labels: their case does not tell them apart.
  let declared = types.as_ref().is_none_or(|types| types.iter().any(|one| one.eq_ignore_ascii_case(service_type)));
  if declared && !crate::capability_excluded(ctx, Facility::Discovery.name()) {
    return Ok(());
  }
  Err(Undeclared(format!("{api}: the project does not declare \"{service_type}\" in {DECLARATION} (package.json)")))
}

/// The state, or the throw of an engine without one.
fn usable_state(ctx: &Ctx<'_>, api: &str) -> rquickjs::Result<DiscoveryState> {
  state(ctx).ok_or_else(|| Exception::throw_message(ctx, &format!("{api}: no discovery session in this engine")))
}

/// Throw what ore says is wrong with the arguments of `api`.
fn valid(ctx: &Ctx<'_>, api: &'static str, checked: Result<(), DiscoveryError>) -> rquickjs::Result<()> {
  checked.map_err(|error| Refused(api, error).throw(ctx))
}

/// `advertise({ type, port, name?, txt?, timeoutMs? })`.
fn advertise<'js>(
  ctx: Ctx<'js>,
  options: OptArg<Value<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = JsResult<Advertised, CallError>>>> {
  const API: &str = "advertise";
  let fields = Fields::of(&ctx, API, options)?;
  let port = fields.whole::<u16>("port", "a whole number from 1 to 65535")?;
  let mut txt = Vec::new();
  if let Some(entries) = fields.within("txt", "txt.")? {
    for key in entries.names()? {
      let value = entries.required_text(&key)?;
      txt.push((key, value));
    }
  }
  let offer = Offer {
    service_type: fields.required_text("type")?,
    port: port.ok_or_else(|| fields.must_be("port", "a whole number from 1 to 65535"))?,
    name: fields.text("name")?,
    txt,
  };
  let timeout = fields.time("timeoutMs")?.unwrap_or(DEFAULT_START_TIMEOUT);
  valid(&ctx, API, ore::discovery::validate(&offer))?;
  let state = usable_state(&ctx, API)?;
  let asked = allowed(&ctx, &state.0, API, &offer.service_type).map(|()| state.0.session.advertise(offer, timeout));
  Ok(with_hold(PendingOps::of(&ctx).in_flight(API), async move {
    let advertisement = asked.map_err(CallError::Undeclared)?.await;
    advertisement.map(Advertised).map_err(|error| CallError::Refused(Refused(API, error)))
  }))
}

/// `browse(type, { maxServices?, timeoutMs? })`.
fn browse<'js>(
  ctx: Ctx<'js>,
  service_type: Value<'js>,
  options: OptArg<Value<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = JsResult<Browsed, CallError>>>> {
  const API: &str = "browse";
  let Some(service_type) = text(&service_type) else {
    return Err(Exception::throw_type(&ctx, &format!("{API}: the type must be a string, like \"_mygame._tcp\"")));
  };
  let fields = Fields::of(&ctx, API, options)?;
  let max_services = fields.size("maxServices")?.unwrap_or(DEFAULT_MAX_SERVICES);
  let timeout = fields.time("timeoutMs")?.unwrap_or(DEFAULT_START_TIMEOUT);
  valid(&ctx, API, ore::discovery::validate_type(&service_type))?;
  let state = usable_state(&ctx, API)?;
  let asked =
    allowed(&ctx, &state.0, API, &service_type).map(|()| state.0.session.browse(&service_type, max_services, timeout));
  Ok(with_hold(PendingOps::of(&ctx).in_flight(API), async move {
    let browser = asked.map_err(CallError::Undeclared)?.await;
    browser.map(Browsed).map_err(|error| CallError::Refused(Refused(API, error)))
  }))
}

// ---- Advertisement -----------------------------------------------------------

/// The `Advertisement` of a call that went through.
struct Advertised(Arc<Advertisement>);

impl<'js> IntoJs<'js> for Advertised {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let state = usable_state(ctx, "advertise")?;
    let id = state.0.next_advertisement.replace(state.0.next_advertisement.get() + 1);
    let advertisement = JsAdvertisement { inner: self.0, id, watched: Cell::new(false), closed: None, closing: None };
    Class::instance(ctx.clone(), advertisement)?.into_js(ctx)
  }
}

/// A service this app announces, over `ore::discovery::Advertisement`.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "Advertisement")]
pub struct JsAdvertisement<'js> {
  #[qjs(skip_trace)]
  inner: Arc<Advertisement>,
  #[qjs(skip_trace)]
  id: u64,
  // Whether a task passes its renames on.
  #[qjs(skip_trace)]
  watched: Cell<bool>,
  // The promises it gives out, each made at the first ask.
  closed: Option<Value<'js>>,
  closing: Option<Value<'js>>,
}

/// The bus name of the renames of advertisement `id`.
fn rename_event(id: u64) -> String {
  format!("flux:discovery:rename:{id}")
}

#[rquickjs::methods]
impl<'js> JsAdvertisement<'js> {
  /// The name it has now.
  #[qjs(get)]
  pub fn name(this: Branded<'js, Self>) -> String {
    this.borrow().inner.name()
  }

  /// `onRename(callback)`: call it with each new name; returns what removes
  /// it.
  #[qjs(rename = "onRename")]
  pub fn on_rename(this: Branded<'js, Self>, ctx: Ctx<'js>, callback: Value<'js>) -> rquickjs::Result<Function<'js>> {
    let Some(callback) = callback.as_function().cloned() else {
      return Err(Exception::throw_type(&ctx, "onRename: the callback must be a function"));
    };
    let advertisement = this.borrow();
    let event = rename_event(advertisement.id);
    let remove = register_listener(&ctx, event.clone(), callback, false)?;
    if !advertisement.watched.replace(true) {
      let inner = advertisement.inner.clone();
      let mut name = inner.name();
      let ctx_of_task = ctx.clone();
      ctx.spawn(async move {
        while let Some(renamed) = inner.renamed(name).await {
          emit_event(&ctx_of_task, &event, renamed.clone());
          name = renamed;
        }
        // No rename comes any more: nothing to hold the engine for.
        clear_listeners(&ctx_of_task, &event);
      });
    }
    Ok(remove)
  }

  /// One promise: resolved after `close`, rejected when the OS ended it.
  #[qjs(get)]
  pub fn closed(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    if let Some(closed) = &this.borrow().closed {
      return Ok(closed.clone());
    }
    let closed = this.borrow().inner.closed();
    let hold = PendingOps::of(&ctx).standing("advertisement");
    let answer = async move { closed.await.map_err(|error| Refused("advertise", error)) };
    let promise = with_hold(hold, answer).into_js(&ctx)?;
    // As `WebTransport.closed`: a rejection nobody handles is no error.
    mark_observed(&promise);
    this.0.borrow_mut().closed = Some(promise.clone());
    Ok(promise)
  }

  /// Withdraw it; the promise resolves when the OS has the withdrawal.
  pub fn close(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    if let Some(closing) = &this.borrow().closing {
      return Ok(closing.clone());
    }
    let withdrawn = this.borrow().inner.close();
    let hold = PendingOps::of(&ctx).in_flight("advertisement close");
    let answer = async move {
      withdrawn.await;
      Ok::<(), String>(())
    };
    let promise = with_hold(hold, answer).into_js(&ctx)?;
    this.0.borrow_mut().closing = Some(promise.clone());
    Ok(promise)
  }
}

// ---- Browser -------------------------------------------------------------------

/// The `Browser` of a call that went through.
struct Browsed(Arc<Browser>);

impl<'js> IntoJs<'js> for Browsed {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    Class::instance(ctx.clone(), JsBrowser { inner: self.0 })?.into_js(ctx)
  }
}

/// A live view of the services of one type, over `ore::discovery::Browser`:
/// what is there now, and an async iterable of what changes.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "Browser")]
pub struct JsBrowser {
  #[qjs(skip_trace)]
  inner: Arc<Browser>,
}

#[rquickjs::methods]
impl JsBrowser {
  /// The services there are now, by name.
  #[qjs(get)]
  pub fn services<'js>(this: Branded<'js, Self>) -> JsArray<ServiceJs> {
    JsArray(this.borrow().inner.services().into_iter().map(ServiceJs).collect())
  }

  /// Stop listening, and end every loop over it.
  pub fn close<'js>(this: Branded<'js, Self>) {
    this.borrow().inner.close();
  }

  /// A reader of its own for each loop.
  #[qjs(rename = PredefinedAtom::SymbolAsyncIterator)]
  pub fn events<'js>(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<Class<'js, ServiceEvents>> {
    let events = this.borrow().inner.events();
    Class::instance(ctx, ServiceEvents { inner: RefCell::new(Some(Rc::new(tokio::sync::Mutex::new(events)))) })
  }
}

/// The async iterator of one loop over a `Browser`.
#[derive(Trace, JsLifetime)]
#[rquickjs::class]
pub struct ServiceEvents {
  // None once the loop left.
  #[qjs(skip_trace)]
  inner: RefCell<Option<Rc<tokio::sync::Mutex<Events>>>>,
}

#[rquickjs::methods]
impl ServiceEvents {
  /// `{ value: { kind, service }, done: false }`, or `{ done: true }` once
  /// the browser is closed.
  pub fn next<'js>(
    this: Branded<'js, Self>,
    ctx: Ctx<'js>,
  ) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Object<'js>>>>> {
    let events = this.borrow().inner.borrow().clone();
    let hold = PendingOps::of(&ctx).standing("service browse");
    let ctx = ctx.clone();
    Ok(Promised(async move {
      let event = match events {
        Some(events) => events.lock().await.next().await,
        None => Ok(None),
      };
      drop(hold);
      match event {
        Ok(Some(event)) => iter_result(&ctx, Some(event_object(&ctx, event)?)),
        Ok(None) => iter_result(&ctx, None),
        Err(error) => Err(Refused("browse", error).throw(&ctx)),
      }
    }))
  }

  /// The loop left early (`break`): the browser stays open.
  #[qjs(rename = "return")]
  pub fn leave<'js>(
    this: Branded<'js, Self>,
    ctx: Ctx<'js>,
  ) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Object<'js>>>>> {
    this.borrow().inner.take();
    Ok(Promised(async move { iter_result(&ctx, None) }))
  }

  #[qjs(rename = PredefinedAtom::SymbolAsyncIterator)]
  pub fn itself<'js>(this: Branded<'js, Self>) -> Class<'js, Self> {
    this.0
  }
}

/// `{ kind, service }`.
fn event_object<'js>(ctx: &Ctx<'js>, event: Event) -> rquickjs::Result<Value<'js>> {
  let (kind, service) = match event {
    Event::Found(service) => ("found", service),
    Event::Changed(service) => ("changed", service),
    Event::Lost(service) => ("lost", service),
  };
  let object = Object::new(ctx.clone())?;
  define_field(&object, "kind", kind)?;
  define_field(&object, "service", ServiceJs(service))?;
  Ok(object.into_value())
}

/// A service as the app reads it: `{ name, type, host, port, addresses, txt
/// }`.
pub struct ServiceJs(Service);

impl<'js> IntoJs<'js> for ServiceJs {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let service = self.0;
    let object = Object::new(ctx.clone())?;
    define_field(&object, "name", service.name)?;
    define_field(&object, "type", service.service_type)?;
    match service.host {
      Some(host) => define_field(&object, "host", host)?,
      None => define_field(&object, "host", Value::new_null(ctx.clone()))?,
    }
    define_field(&object, "port", service.port)?;
    define_field(&object, "addresses", JsArray(service.addresses.iter().map(ToString::to_string).collect()))?;
    let txt = Object::new(ctx.clone())?;
    for (key, value) in service.txt {
      define_field(&txt, key, value)?;
    }
    define_field(&object, "txt", txt)?;
    Ok(object.into_value())
  }
}

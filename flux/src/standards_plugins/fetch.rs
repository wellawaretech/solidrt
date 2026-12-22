// The Fetch standard's `fetch(input, init)`: make a `Request` with the
// constructor's steps (so a `URL`, a `Request`, or anything else through
// `ToString` is the input), then send it through forge. It never throws: a
// bad argument rejects the promise, and a network error (a transport
// failure, a refused redirect) is a `TypeError`; a Blob body over a file
// that changed is a "NotReadableError" `DOMException`. An aborted signal rejects
// with its reason, and an abort after the headers errors the body with it.
// Beside the standard's init members, `slot` (take no per-host slot) and
// `client` (a `createHttpClient` client) are flux's.
//
// `fetch_through` is that whole path with the sending left to the caller:
// the `fetch` global sends through forge's client, lattice's dev-server
// proxy through the dev server, and both behave alike otherwise.

use rquickjs::function::Opt;
use rquickjs::{Class, Ctx, Exception, Function, IntoJs, JsLifetime, Promise, Value};
use std::future::Future;
use std::rc::Rc;

use crate::forge_plugins::http_client::FetchClient;
use crate::logger::CtxLogger;
use crate::pending::PendingOps;
use crate::plugins::marshal::{bool_opt, promise_or_reject, quiet};
use crate::standards_plugins::abort::AbortSignal;
use crate::standards_plugins::http::{FetchLimits, HttpClient};
use crate::standards_plugins::request::{init_dictionary, Request};
use crate::standards_plugins::response::response_from_parts;
use forge::cache::Cache;
use forge::fetch::{
  do_fetch, do_fetch_cached, CacheMode, Client, FetchError, FetchRequest, RedirectMode, RequestBody, ResponseData,
};

/// Placeholder cap until a real default is decided (plan open question).
const FETCH_CACHE_MAX_BYTES: u64 = 256 * 1024 * 1024;

/// The fetch disk cache (`FluxEngineBuilder::cache_dir`), in context
/// userdata; `None` without a cache directory.
#[derive(Clone, JsLifetime)]
struct FetchCache(#[qjs(skip_trace)] Option<Rc<Cache>>);

/// What a `Request` sends: its parts, taken apart for a native sender.
pub struct FetchParts {
  pub url: String,
  pub method: String,
  pub headers: Vec<(String, String)>,
  pub body: Option<RequestBody>,
  /// The disk-cache policy of the request's cache mode; `None` is the
  /// network.
  pub cache: Option<CacheMode>,
  pub redirect: RedirectMode,
}

/// The `Request` of `fetch(input, init)` taken apart, and its signal. A
/// `Request` input's body moves to the sent request, so it reads as used.
fn request_parts<'js>(
  ctx: &Ctx<'js>,
  input: Value<'js>,
  init: Option<Value<'js>>,
) -> rquickjs::Result<(FetchParts, Class<'js, AbortSignal<'js>>)> {
  let request = Request::from_input(ctx, input, init)?;
  let parts = FetchParts {
    url: request.url.clone(),
    method: request.method.clone(),
    headers: request.headers.borrow().pairs(),
    body: request.body.take_request_body(ctx)?,
    cache: request.cache.disk_mode(),
    redirect: request.redirect.mode(),
  };
  Ok((parts, request.signal(ctx)?))
}

/// `fetch(input, init)` with the sending left to `send`: the `Request` made
/// as the constructor makes it, its parts handed to `send`, and the promise
/// settled as `fetch` settles it (a `Response` whose body follows the
/// request's signal; a network error, `send`'s `Err`, a `TypeError`, and a
/// body that could not be read a "NotReadableError" `DOMException`; an
/// abort, before or during the send, the signal's reason). Never throws: a
/// bad argument is a rejection. What the `fetch` global and lattice's
/// dev-server proxy both run.
pub fn fetch_through<'js, F, Fut>(
  ctx: &Ctx<'js>,
  input: Option<Value<'js>>,
  init: Option<Value<'js>>,
  send: F,
) -> rquickjs::Result<Value<'js>>
where
  F: FnOnce(FetchParts) -> Fut,
  Fut: Future<Output = Result<ResponseData, FetchError>> + 'js,
{
  promise_or_reject(ctx, || {
    let Some(input) = input else {
      return Err(Exception::throw_type(ctx, "fetch: the input is required"));
    };
    let (parts, signal) = request_parts(ctx, input, init)?;
    if signal.borrow().aborted() {
      return rejected(ctx, signal.borrow().reason(ctx.clone()));
    }
    let head = parts.method == "HEAD";
    let net = send(parts);
    // Aborting rejects with the signal's own reason (a JS value), so the
    // promise is settled from a local task that holds the signal, not from
    // a `Promised` future (which cannot hold `'js` values). Abort wins the
    // race and drops the request mid-flight; after the headers the signal
    // goes on with the response's body.
    let (promise, resolve, reject) = Promise::new(ctx)?;
    let mut subscription = crate::standards_plugins::abort::subscribe(&signal);
    let hold = PendingOps::of(ctx).in_flight("fetch");
    let task_ctx = ctx.clone();
    ctx.spawn(async move {
      tokio::pin!(net);
      let sent = tokio::select! {
        biased;
        fired = &mut subscription.rx => match fired {
          Ok(()) => None,
          // The sender cannot drop while this task holds the signal; finish
          // the request if it somehow does.
          Err(_) => Some(net.await),
        },
        sent = &mut net => Some(sent),
      };
      match sent {
        Some(sent) => settle_fetch(&task_ctx, &resolve, &reject, sent, head, subscription.signal().clone()),
        None => {
          let reason = subscription.signal().borrow().reason(task_ctx.clone());
          quiet(&task_ctx, reject.call::<_, ()>((reason,)));
        }
      }
      drop(subscription);
      drop(hold);
    });
    Ok(promise.into_value())
  })
}

pub(crate) fn init_fetch(ctx: &Ctx<'_>) {
  let cache = ctx
    .userdata::<crate::engine::EngineConfig>()
    .and_then(|config| config.cache_dir.clone())
    .map(|dir| Rc::new(Cache::new(dir, FETCH_CACHE_MAX_BYTES)));
  ctx.store_userdata(FetchCache(cache)).expect("store the fetch cache");
  let fetch = Function::new(ctx.clone(), fetch_global).expect("create fetch function");
  ctx.globals().set("fetch", fetch).expect("set fetch global");
}

/// flux's own options of `fetch`, read before the `Request`: `slot: false`
/// skips the per-host slot (not a cooldown); `client` is a
/// `createHttpClient` client, else the engine's. Both send through the
/// app's per-host limits.
fn flux_options<'js>(ctx: &Ctx<'js>, init: Option<Value<'js>>) -> rquickjs::Result<(bool, Client)> {
  let options = init_dictionary(ctx, init, "fetch")?;
  let slot = match options.as_ref() {
    Some(o) => bool_opt(ctx, o, "slot", "fetch")?.unwrap_or(true),
    None => true,
  };
  let custom: Option<Class<FetchClient>> = match options.as_ref() {
    Some(o) => o
      .get::<_, Option<Class<FetchClient>>>("client")
      .map_err(|_| Exception::throw_type(ctx, "fetch: client must be an HttpClient from createHttpClient"))?,
    None => None,
  };
  let client = match custom {
    Some(custom) => match custom.borrow().client() {
      Some(client) => client,
      None => return Err(Exception::throw_type(ctx, "fetch: the HttpClient is closed")),
    },
    None => ctx.userdata::<HttpClient>().expect("http client").0.clone(),
  };
  Ok((slot, client))
}

/// `fetch(input, init)`: a promise, never a throw.
fn fetch_global<'js>(ctx: Ctx<'js>, input: Opt<Value<'js>>, init: Opt<Value<'js>>) -> rquickjs::Result<Value<'js>> {
  let (slot, client) = match flux_options(&ctx, init.0.clone()) {
    Ok(options) => options,
    Err(error) => return promise_or_reject(&ctx, || Err(error)),
  };
  let limits = ctx.userdata::<FetchLimits>().expect("fetch limits").0.clone();
  let cache = ctx.userdata::<FetchCache>().and_then(|cache| cache.0.clone());
  fetch_through(&ctx, input.0, init.0, move |parts| async move {
    let FetchParts { url, method, headers, body, cache: cache_mode, redirect } = parts;
    let request = FetchRequest { method, url, headers, body, redirect };
    match (cache, cache_mode) {
      (Some(cache), Some(mode)) => do_fetch_cached(&client, &limits, slot, request, cache, mode).await,
      _ => do_fetch(&client, &limits, slot, request).await,
    }
  })
}

/// A promise rejected with `reason`.
fn rejected<'js>(ctx: &Ctx<'js>, reason: Value<'js>) -> rquickjs::Result<Value<'js>> {
  let (promise, _, reject) = Promise::new(ctx)?;
  reject.call::<_, ()>((reason,))?;
  Ok(promise.into_value())
}

/// A `TypeError` with `message`, as a value.
fn type_error<'js>(ctx: &Ctx<'js>, message: &str) -> rquickjs::Result<Value<'js>> {
  let class: rquickjs::function::Constructor<'js> = ctx.globals().get("TypeError")?;
  class.construct((message,))
}

/// Settle a fetch's promise: a response (its body following `signal`)
/// resolves it, a network error rejects it with a `TypeError`, a body that
/// could not be read with a "NotReadableError" `DOMException`.
fn settle_fetch<'js>(
  ctx: &Ctx<'js>,
  resolve: &Function<'js>,
  reject: &Function<'js>,
  sent: Result<ResponseData, FetchError>,
  head: bool,
  signal: Class<'js, AbortSignal<'js>>,
) {
  let outcome = match sent {
    Ok(data) => response_from_parts(ctx, data, head, Some(signal)).and_then(|r| r.into_js(ctx)).map(Ok),
    Err(FetchError::Network(message)) => type_error(ctx, &message).map(Err),
    Err(FetchError::NotReadable(message)) => {
      crate::plugins::js_error::dom_exception(ctx, crate::standards_plugins::blob::NOT_READABLE, &message).map(Err)
    }
  };
  match outcome {
    Ok(Ok(v)) => {
      quiet(ctx, resolve.call::<_, ()>((v,)));
    }
    Ok(Err(e)) => {
      quiet(ctx, reject.call::<_, ()>((e,)));
    }
    // Building the result failed (the engine is out of memory): the fetch
    // rejects with what was thrown, so its promise always settles, and the
    // log says what that was.
    Err(e) => {
      let thrown = match e.is_exception() {
        true => ctx.catch(),
        false => match quiet(ctx, Exception::from_message(ctx.clone(), &e.to_string())) {
          Some(error) => error.into_value(),
          None => Value::new_undefined(ctx.clone()),
        },
      };
      let text = crate::logger::thrown_text(ctx, &thrown);
      ctx.logger().warn(&format!("[flux] fetch: could not build the result: {text}"));
      quiet(ctx, reject.call::<_, ()>((thrown,)));
    }
  }
}

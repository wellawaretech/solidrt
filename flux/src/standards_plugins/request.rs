// The Fetch standard's `Request`, which `fetch` is built on ("make a
// `Request`, send it"): the constructor's steps (a `Request` or anything
// else through `ToString` as the input, so a `URL` works; the init's
// method, headers, body, signal, cache and redirect), `clone()`, `bodyUsed`
// and the body readers. `signal` is the request's own, a dependent of the
// one given. A request the `flux:http` server builds carries its matched
// route `params`, its peer and its upgrade beside the standard members.
// Left out, as there is no origin or document: the members `mode`,
// `credentials`, `referrer`, `referrerPolicy`, `integrity`, `keepalive`,
// `destination`, `priority` and `duplex`. Their init members (and
// `window`) are converted and checked as the standard does, an invalid one
// a `TypeError`, and then have no effect, but for `integrity`: flux does
// not check it, so a non-empty one throws. A request keeps its mode and
// keepalive flag, for the throws the constructor derives from them.

#[cfg(feature = "http")]
use forge::http::UpgradeHandle;
use rquickjs::class::{Trace, Tracer};
use rquickjs::function::Opt;
use rquickjs::{Class, Coerced, Ctx, Exception, FromJs, JsLifetime, Object, Value};
use std::cell::RefCell;

#[cfg(feature = "http")]
use crate::forge_plugins::websocket::ServeUpgrade;
use crate::plugins::marshal::{define_field, usv_string, Branded, BrandedOrReject, Constructing};
use crate::standards_plugins::abort::{self, AbortSignal};
use crate::standards_plugins::blob::{JsBlob, JsFormData};
#[cfg(feature = "http")]
use crate::standards_plugins::body::ByteStream;
use crate::standards_plugins::body::{
  collect_array_buffer, collect_bytes, collect_json, collect_text, extract_body, failed, read_blob, read_form_data,
  read_limits, Body, BodyFuture, BodyRead, JsArrayBuffer, JsBytes, JsonValue,
};
#[cfg(feature = "http")]
use crate::standards_plugins::headers::headers_from_pairs;
use crate::standards_plugins::headers::{header_pairs_from_init, headers_copy, Headers};

/// The request's cache mode, the standard's `RequestCache`. `force-cache`
/// and `reload` use the fetch disk cache; the rest go to the network, as
/// this runtime keeps no HTTP cache of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestCache {
  Default,
  NoStore,
  Reload,
  NoCache,
  ForceCache,
}

impl RequestCache {
  fn parse(value: &str) -> Option<RequestCache> {
    Some(match value {
      "default" => RequestCache::Default,
      "no-store" => RequestCache::NoStore,
      "reload" => RequestCache::Reload,
      "no-cache" => RequestCache::NoCache,
      "force-cache" => RequestCache::ForceCache,
      _ => return None,
    })
  }

  fn as_str(self) -> &'static str {
    match self {
      RequestCache::Default => "default",
      RequestCache::NoStore => "no-store",
      RequestCache::Reload => "reload",
      RequestCache::NoCache => "no-cache",
      RequestCache::ForceCache => "force-cache",
    }
  }

  /// The disk-cache policy `fetch` sends with; `None` is the network.
  #[cfg(feature = "http")]
  pub(crate) fn disk_mode(self) -> Option<forge::fetch::CacheMode> {
    match self {
      RequestCache::ForceCache => Some(forge::fetch::CacheMode::ForceCache),
      RequestCache::Reload => Some(forge::fetch::CacheMode::Reload),
      _ => None,
    }
  }
}

/// The request's redirect mode, the standard's `RequestRedirect`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestRedirect {
  Follow,
  Error,
  Manual,
}

impl RequestRedirect {
  fn parse(value: &str) -> Option<RequestRedirect> {
    Some(match value {
      "follow" => RequestRedirect::Follow,
      "error" => RequestRedirect::Error,
      "manual" => RequestRedirect::Manual,
      _ => return None,
    })
  }

  fn as_str(self) -> &'static str {
    match self {
      RequestRedirect::Follow => "follow",
      RequestRedirect::Error => "error",
      RequestRedirect::Manual => "manual",
    }
  }

  #[cfg(feature = "http")]
  pub(crate) fn mode(self) -> forge::fetch::RedirectMode {
    match self {
      RequestRedirect::Follow => forge::fetch::RedirectMode::Follow,
      RequestRedirect::Error => forge::fetch::RedirectMode::Error,
      RequestRedirect::Manual => forge::fetch::RedirectMode::Manual,
    }
  }
}

/// The standard's `RequestMode` values.
const REQUEST_MODES: &[&str] = &["navigate", "same-origin", "no-cors", "cors"];
/// The standard's `RequestCredentials` values.
const REQUEST_CREDENTIALS: &[&str] = &["omit", "same-origin", "include"];
/// The standard's `ReferrerPolicy` values ("" is one of them).
const REFERRER_POLICIES: &[&str] = &[
  "",
  "no-referrer",
  "no-referrer-when-downgrade",
  "same-origin",
  "origin",
  "strict-origin",
  "origin-when-cross-origin",
  "strict-origin-when-cross-origin",
  "unsafe-url",
];
/// The standard's `RequestPriority` values.
const REQUEST_PRIORITIES: &[&str] = &["high", "low", "auto"];

/// The init member `key` converted to one of `values`, as Web IDL converts
/// an enum: `ToString`, then a `TypeError` for a string that is none of
/// them. `None` when the member is absent.
fn enum_member<'js>(
  ctx: &Ctx<'js>,
  init: Option<&Object<'js>>,
  key: &str,
  values: &[&str],
  api: &str,
) -> rquickjs::Result<Option<String>> {
  let Some(value) = member(init, key)? else { return Ok(None) };
  let text = to_string(ctx, value)?;
  match values.contains(&text.as_str()) {
    true => Ok(Some(text)),
    false => Err(Exception::throw_type(ctx, &format!("{api}: {text:?} is not a valid {key}"))),
  }
}

#[derive(JsLifetime)]
#[rquickjs::class(rename = "Request")]
pub struct Request<'js> {
  pub(crate) body: Body<'js>,
  #[qjs(skip_trace)]
  pub(crate) method: String,
  #[qjs(skip_trace)]
  pub(crate) url: String,
  pub(crate) headers: Class<'js, Headers>,
  // Matched path parameters, populated by the router (empty object otherwise).
  pub(crate) params: Object<'js>,
  /// The request's own signal: a dependent of the init's (or the input
  /// request's), made when the request is; a server's request makes a
  /// signal of its own on the first read.
  signal: RefCell<Option<Class<'js, AbortSignal<'js>>>>,
  #[qjs(skip_trace)]
  pub(crate) cache: RequestCache,
  #[qjs(skip_trace)]
  pub(crate) redirect: RequestRedirect,
  /// The mode is "no-cors" (given in the init, or the input request's):
  /// its method must be GET, HEAD or POST and its body no stream. The
  /// mode has no other effect.
  #[qjs(skip_trace)]
  no_cors: bool,
  /// The keepalive flag (the init's, or the input request's): a stream
  /// body throws. No other effect.
  #[qjs(skip_trace)]
  keepalive: bool,
  /// WebSocket upgrade capability, set only on requests built by the flux:http
  /// server (None for JS-constructed Requests). Consumed by `server.upgrade(req)`.
  #[cfg(feature = "http")]
  #[qjs(skip_trace)]
  pub(crate) upgrade: RefCell<Option<ServeUpgrade<'js>>>,
  /// The connection's peer (a TCP address or a p2p endpoint id), set only on
  /// requests built by the flux:http server. Read by `server.requestIP(req)`
  /// and carried onto an upgraded socket's `remoteAddress`.
  #[cfg(feature = "http")]
  #[qjs(skip_trace)]
  pub(crate) remote: Option<forge::http::Remote>,
  /// The client certificate's key (the `peerKey` form) of the HTTPS
  /// connection, set only on requests built by the flux:http server. Read
  /// by `server.peerKey(req)`.
  #[cfg(feature = "http")]
  #[qjs(skip_trace)]
  pub(crate) peer_key: Option<String>,
}

impl<'js> Trace<'js> for Request<'js> {
  fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
    self.body.trace(tracer);
    self.headers.trace(tracer);
    self.params.trace(tracer);
    if let Some(signal) = &*self.signal.borrow() {
      signal.trace(tracer);
    }
    #[cfg(feature = "http")]
    if let Some(upgrade) = &*self.upgrade.borrow() {
      upgrade.trace(tracer);
    }
  }
}

/// A dictionary argument (`RequestInit`, `ResponseInit`): `undefined` and
/// `null` are an empty one, another primitive a `TypeError`.
pub(crate) fn init_dictionary<'js>(
  ctx: &Ctx<'js>,
  init: Option<Value<'js>>,
  api: &str,
) -> rquickjs::Result<Option<Object<'js>>> {
  match init {
    None => Ok(None),
    Some(value) if value.is_undefined() || value.is_null() => Ok(None),
    Some(value) => match value.into_object() {
      Some(object) => Ok(Some(object)),
      None => Err(Exception::throw_type(ctx, &format!("{api}: the init must be an object"))),
    },
  }
}

/// The member `key` of a dictionary: `None` when it is absent (undefined).
pub(crate) fn member<'js>(init: Option<&Object<'js>>, key: &str) -> rquickjs::Result<Option<Value<'js>>> {
  let Some(init) = init else { return Ok(None) };
  let value: Value<'js> = init.get(key)?;
  Ok((!value.is_undefined()).then_some(value))
}

/// `value` through `ToString`, as Web IDL converts a `USVString` (and,
/// for what is checked afterwards, a `ByteString`): a lone surrogate as
/// U+FFFD, never a failed conversion.
pub(crate) fn to_string<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<String> {
  usv_string(ctx, value)
}

impl<'js> Request<'js> {
  /// The standard's `new Request(input, init)`: what the constructor and
  /// `fetch` both run.
  pub(crate) fn from_input(ctx: &Ctx<'js>, input: Value<'js>, init: Option<Value<'js>>) -> rquickjs::Result<Self> {
    const API: &str = "Request";
    let type_error = |message: &str| Exception::throw_type(ctx, &format!("{API}: {message}"));
    let init = init_dictionary(ctx, init, API)?;
    let init = init.as_ref();
    let source = Class::<Request>::from_value(&input).ok();

    let (mut no_cors, mut keepalive) = (false, false);
    let (url, mut method, mut headers, mut cache, mut redirect, mut signal, params) = match &source {
      Some(source) => {
        let source = source.borrow();
        let headers = source.headers.borrow().pairs();
        (no_cors, keepalive) = (source.no_cors, source.keepalive);
        (
          source.url.clone(),
          source.method.clone(),
          headers,
          source.cache,
          source.redirect,
          Some(source.signal(ctx)?),
          Some(source.params.clone()),
        )
      }
      None => {
        let text = to_string(ctx, input)?;
        let Some(record) = forge::url::parse(&text, None) else {
          return Err(type_error(&format!("invalid URL: {text}")));
        };
        if record.has_credentials() {
          return Err(type_error(&format!("a request URL may not carry credentials: {text}")));
        }
        (record.href, "GET".to_string(), Vec::new(), RequestCache::Default, RequestRedirect::Follow, None, None)
      }
    };

    if let Some(value) = member(init, "method")? {
      method = forge::header::normalize_method(&to_string(ctx, value)?).map_err(|e| type_error(&e))?;
    }
    if let Some(value) = member(init, "headers")? {
      headers = header_pairs_from_init(ctx, &value, API)?;
    }
    if let Some(value) = member(init, "signal")? {
      signal = match value.is_null() {
        true => None,
        false => {
          Some(Class::<AbortSignal>::from_value(&value).map_err(|_| type_error("signal must be an AbortSignal"))?)
        }
      };
    }
    if let Some(value) = member(init, "cache")? {
      let text = to_string(ctx, value)?;
      cache = RequestCache::parse(&text).ok_or_else(|| match text.as_str() {
        "only-if-cached" => type_error("the cache mode only-if-cached needs a same-origin request"),
        _ => type_error(&format!("{text:?} is not a cache mode")),
      })?;
    }
    if let Some(value) = member(init, "redirect")? {
      let text = to_string(ctx, value)?;
      redirect =
        RequestRedirect::parse(&text).ok_or_else(|| type_error(&format!("{text:?} is not a redirect mode")))?;
    }
    if let Some(value) = member(init, "duplex")? {
      if to_string(ctx, value)? != "half" {
        return Err(type_error("duplex must be \"half\""));
      }
    }
    // Taken and checked as the standard does, then without effect: there
    // is no origin, no document and no credential store (fetch.d.ts).
    if let Some(value) = member(init, "referrer")? {
      let text = to_string(ctx, value)?;
      if !text.is_empty() && forge::url::parse(&text, None).is_none() {
        return Err(type_error(&format!("the referrer {text:?} is not an absolute URL")));
      }
    }
    enum_member(ctx, init, "referrerPolicy", REFERRER_POLICIES, API)?;
    match enum_member(ctx, init, "mode", REQUEST_MODES, API)?.as_deref() {
      Some("navigate") => return Err(type_error("the mode navigate cannot be given to a request")),
      Some(mode) => no_cors = mode == "no-cors",
      None => {}
    }
    enum_member(ctx, init, "credentials", REQUEST_CREDENTIALS, API)?;
    if let Some(value) = member(init, "integrity")? {
      if !to_string(ctx, value)?.is_empty() {
        return Err(type_error("integrity is not checked by flux: hash the body with crypto.subtle.digest"));
      }
    }
    if let Some(value) = member(init, "keepalive")? {
      keepalive = Coerced::<bool>::from_js(ctx, value)?.0;
    }
    enum_member(ctx, init, "priority", REQUEST_PRIORITIES, API)?;
    if member(init, "window")?.is_some_and(|window| !window.is_null()) {
      return Err(type_error("window must be null"));
    }

    if no_cors && !matches!(method.as_str(), "GET" | "HEAD" | "POST") {
      return Err(type_error(&format!("a no-cors request's method must be GET, HEAD or POST, not {method}")));
    }

    let init_body = member(init, "body")?.filter(|body| !body.is_null());
    let source_has_body = source.as_ref().is_some_and(|source| !source.borrow().body.is_null());
    if (init_body.is_some() || source_has_body) && forge::header::forbids_body(&method) {
      return Err(type_error(&format!("a {method} request cannot have a body")));
    }
    let headers = Class::instance(ctx.clone(), Headers::from_pairs(headers))?;
    let body = match (init_body, &source) {
      (Some(value), _) => {
        let extracted = extract_body(ctx, &value, API)?;
        if keepalive && extracted.body.is_stream() {
          return Err(type_error("a keepalive request cannot have a stream body"));
        }
        if no_cors && extracted.body.is_stream() {
          return Err(type_error("a no-cors request cannot have a stream body"));
        }
        if let Some(content_type) = extracted.content_type {
          let headers = headers.borrow();
          if !headers.contains("content-type") {
            headers.push("content-type", &content_type);
          }
        }
        extracted.body
      }
      (None, Some(source)) => {
        if no_cors && source.borrow().body.is_stream() {
          return Err(type_error("a no-cors request cannot have a stream body"));
        }
        source.borrow().body.transfer(ctx, API)?
      }
      (None, None) => Body::null(),
    };
    let signal = match signal {
      Some(given) => abort::any_of(ctx, &[given])?,
      None => abort::new_signal(ctx)?,
    };
    let params = match params {
      Some(params) => params,
      None => Object::new(ctx.clone())?,
    };
    Ok(Request {
      body,
      method,
      url,
      headers,
      params,
      signal: RefCell::new(Some(signal)),
      cache,
      redirect,
      no_cors,
      keepalive,
      #[cfg(feature = "http")]
      upgrade: RefCell::new(None),
      #[cfg(feature = "http")]
      remote: None,
      #[cfg(feature = "http")]
      peer_key: None,
    })
  }

  /// The request's signal; a server's request makes its own on first read.
  pub(crate) fn signal(&self, ctx: &Ctx<'js>) -> rquickjs::Result<Class<'js, AbortSignal<'js>>> {
    if let Some(signal) = &*self.signal.borrow() {
      return Ok(signal.clone());
    }
    let signal = abort::new_signal(ctx)?;
    *self.signal.borrow_mut() = Some(signal.clone());
    Ok(signal)
  }

  fn read(&self, ctx: &Ctx<'js>, options: Opt<Value<'js>>, api: &'static str) -> BodyRead<'js> {
    match read_limits(ctx, options.0.as_ref(), api) {
      Ok(limits) => self.body.read_all(ctx, &limits, api),
      Err(message) => crate::standards_plugins::body::ready(Err(message)),
    }
  }
}

#[rquickjs::methods]
impl<'js> Request<'js> {
  #[qjs(constructor)]
  pub fn new(
    ctx: Ctx<'js>,
    _new: Constructing<Request<'js>>,
    input: Value<'js>,
    init: Opt<Value<'js>>,
  ) -> rquickjs::Result<Self> {
    Request::from_input(&ctx, input, init.0)
  }

  #[qjs(get, enumerable, configurable)]
  pub fn method(this: Branded<'js, Self>) -> String {
    let this = this.borrow();
    this.method.clone()
  }

  #[qjs(get, enumerable, configurable)]
  pub fn url(this: Branded<'js, Self>) -> String {
    let this = this.borrow();
    this.url.clone()
  }

  #[qjs(get, enumerable, configurable)]
  pub fn headers(this: Branded<'js, Self>) -> Class<'js, Headers> {
    let this = this.borrow();
    this.headers.clone()
  }

  #[qjs(get, enumerable, configurable)]
  pub fn params(this: Branded<'js, Self>) -> Object<'js> {
    let this = this.borrow();
    this.params.clone()
  }

  #[qjs(get, enumerable, configurable, rename = "signal")]
  pub(crate) fn signal_getter(
    this: Branded<'js, Self>,
    ctx: Ctx<'js>,
  ) -> rquickjs::Result<Class<'js, AbortSignal<'js>>> {
    let this = this.borrow();
    this.signal(&ctx)
  }

  #[qjs(get, enumerable, configurable)]
  pub fn cache(this: Branded<'js, Self>) -> &'static str {
    let this = this.borrow();
    this.cache.as_str()
  }

  #[qjs(get, enumerable, configurable)]
  pub fn redirect(this: Branded<'js, Self>) -> &'static str {
    let this = this.borrow();
    this.redirect.as_str()
  }

  /// The body as a `ReadableStream` of `Uint8Array` chunks, the same object
  /// on every read; `null` without a body. An incoming request reads its
  /// network stream (incrementally, constant-memory for large uploads).
  #[qjs(get, enumerable, configurable)]
  pub fn body(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let this = this.borrow();
    match this.body.stream(&ctx)? {
      Some(stream) => Ok(stream.into_value()),
      None => Ok(Value::new_null(ctx)),
    }
  }

  #[qjs(get, enumerable, configurable, rename = "bodyUsed")]
  pub fn body_used(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<bool> {
    let this = this.borrow();
    this.body.used(&ctx)
  }

  /// A copy whose body is a branch of this one's (`tee`) and whose signal
  /// follows this one's. A `TypeError` once the body is used.
  #[qjs(rename = "clone")]
  pub fn clone_request(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<Self> {
    let this = this.borrow();
    let body = this.body.tee(&ctx, "Request.clone")?;
    let signal = abort::any_of(&ctx, &[this.signal(&ctx)?])?;
    let headers = headers_copy(&ctx, &this.headers.borrow())?;
    Ok(Request {
      body,
      method: this.method.clone(),
      url: this.url.clone(),
      headers,
      params: this.params.clone(),
      signal: RefCell::new(Some(signal)),
      cache: this.cache,
      redirect: this.redirect,
      no_cors: this.no_cors,
      keepalive: this.keepalive,
      #[cfg(feature = "http")]
      upgrade: RefCell::new(None),
      #[cfg(feature = "http")]
      remote: this.remote.clone(),
      #[cfg(feature = "http")]
      peer_key: this.peer_key.clone(),
    })
  }

  /// The body decoded as UTF-8; `options.maxBytes` caps the read (see
  /// `read_limits`).
  pub(crate) fn text(
    this: BrandedOrReject<'js, Self>,
    ctx: Ctx<'js>,
    options: Opt<Value<'js>>,
  ) -> BodyFuture<'js, String> {
    let this = match this.0 {
      Ok(this) => this,
      Err(message) => return failed(message),
    };
    let this = this.borrow();
    collect_text(this.read(&ctx, options, "Request.text"))
  }

  pub(crate) fn bytes(
    this: BrandedOrReject<'js, Self>,
    ctx: Ctx<'js>,
    options: Opt<Value<'js>>,
  ) -> BodyFuture<'js, JsBytes> {
    let this = match this.0 {
      Ok(this) => this,
      Err(message) => return failed(message),
    };
    let this = this.borrow();
    collect_bytes(this.read(&ctx, options, "Request.bytes"))
  }

  #[qjs(rename = "arrayBuffer")]
  pub(crate) fn array_buffer(
    this: BrandedOrReject<'js, Self>,
    ctx: Ctx<'js>,
    options: Opt<Value<'js>>,
  ) -> BodyFuture<'js, JsArrayBuffer> {
    let this = match this.0 {
      Ok(this) => this,
      Err(message) => return failed(message),
    };
    let this = this.borrow();
    collect_array_buffer(this.read(&ctx, options, "Request.arrayBuffer"))
  }

  pub(crate) fn json(
    this: BrandedOrReject<'js, Self>,
    ctx: Ctx<'js>,
    options: Opt<Value<'js>>,
  ) -> BodyFuture<'js, JsonValue> {
    let this = match this.0 {
      Ok(this) => this,
      Err(message) => return failed(message),
    };
    let this = this.borrow();
    collect_json(this.read(&ctx, options, "Request.json"))
  }

  /// The body as a `Blob` of the `Content-Type`'s MIME type; bytes and a
  /// blob body are shared, not copied. `options.maxBytes` caps the read.
  pub(crate) fn blob(
    this: BrandedOrReject<'js, Self>,
    ctx: Ctx<'js>,
    options: Opt<Value<'js>>,
  ) -> BodyFuture<'js, JsBlob> {
    let this = match this.0 {
      Ok(this) => this,
      Err(message) => return failed(message),
    };
    let this = this.borrow();
    let content_type = this.headers.borrow().combined("content-type");
    read_blob(&ctx, &this.body, content_type, options.0.as_ref(), "Request.blob")
  }

  /// The body as a `FormData`, by the `Content-Type`: `multipart/form-data`
  /// or `application/x-www-form-urlencoded`. `options.maxBytes` caps the
  /// read and `options.maxParts` the entries.
  #[qjs(rename = "formData")]
  pub(crate) fn form_data(
    this: BrandedOrReject<'js, Self>,
    ctx: Ctx<'js>,
    options: Opt<Value<'js>>,
  ) -> BodyFuture<'js, JsFormData> {
    let this = match this.0 {
      Ok(this) => this,
      Err(message) => return failed(message),
    };
    let this = this.borrow();
    let content_type = this.headers.borrow().combined("content-type");
    read_form_data(&ctx, &this.body, content_type, options.0.as_ref(), "Request.formData")
  }
}

/// Build a Request directly from Rust state (used by serve.rs). `body` is the
/// incoming request body stream, read incrementally by the handler rather than
/// buffered up front; `body_length` is the length the request states, and a
/// stated 0 is no body. `params` are matched route path parameters; pass an
/// empty Vec when there is no route match.
#[cfg(feature = "http")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn request_from_parts<'js>(
  ctx: &Ctx<'js>,
  method: String,
  url: String,
  body: ByteStream,
  body_length: Option<u64>,
  headers: Vec<(String, String)>,
  params: Vec<(String, String)>,
  upgrade: Option<UpgradeHandle>,
  remote: Option<forge::http::Remote>,
  peer_key: Option<String>,
) -> rquickjs::Result<Class<'js, Request<'js>>> {
  let headers = headers_from_pairs(ctx, headers)?;
  let params_obj = Object::new(ctx.clone())?;
  for (k, v) in params {
    define_field(&params_obj, k, v)?;
  }
  let body = match body_length {
    Some(0) => Body::null(),
    length => Body::incoming(body, length, None),
  };
  Class::instance(
    ctx.clone(),
    Request {
      body,
      method,
      url,
      headers,
      params: params_obj,
      signal: RefCell::new(None),
      cache: RequestCache::Default,
      redirect: RequestRedirect::Follow,
      no_cors: false,
      keepalive: false,
      upgrade: RefCell::new(upgrade.map(ServeUpgrade::Ready)),
      remote,
      peer_key,
    },
  )
}

pub(crate) fn init_request(ctx: &Ctx<'_>) {
  crate::plugins::js_source::define_class::<Request>(ctx).expect("define Request class");
  crate::plugins::marshal::to_string_tag::<Request>(ctx, "Request");
  crate::standards_plugins::inspect::define_class::<Request>(
    ctx,
    &["method", "url", "headers", "signal", "cache", "redirect", "bodyUsed"],
  );
}

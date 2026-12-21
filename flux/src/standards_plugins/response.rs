// The Fetch standard's `Response`: the constructor's validation (a status
// in 200 to 599, a `RangeError` otherwise; a `statusText` that is a reason
// phrase; no body for a null body status), `Response.error()`,
// `Response.redirect()`, `Response.json()`, `clone()`, `bodyUsed`, `type`,
// `redirected` and the body readers. A fetched response is of type
// "basic"; `type` is never "cors", "opaque" or "opaqueredirect", as there
// is no origin model.

use rquickjs::class::{Trace, Tracer};
use rquickjs::function::Opt;
use rquickjs::{Class, Coerced, Ctx, Exception, FromJs, JsLifetime, Value};

use crate::plugins::marshal::{Branded, BrandedOrReject, Constructing};
use crate::standards_plugins::blob::{JsBlob, JsFormData};
use crate::standards_plugins::body::{
  collect_array_buffer, collect_bytes, collect_json, collect_text, extract_body, failed, read_blob, read_form_data,
  read_limits, Body, BodyFuture, BodyRead, JsArrayBuffer, JsBytes, JsonValue,
};
#[cfg(feature = "http")]
use crate::standards_plugins::headers::headers_from_pairs;
use crate::standards_plugins::headers::{header_pairs_from_init, headers_copy, Headers};
use crate::standards_plugins::request::{init_dictionary, member, to_string};

/// Web IDL's `unsigned short` wraps a number modulo 2^16.
const UNSIGNED_SHORT_RANGE: f64 = 65536.0;

/// The response's type, the standard's `ResponseType` this runtime has.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ResponseType {
  /// A constructed response.
  Default,
  /// A fetched response (the `http` feature).
  #[cfg_attr(not(feature = "http"), allow(dead_code))]
  Basic,
  /// `Response.error()`, a network error.
  Error,
}

impl ResponseType {
  fn as_str(self) -> &'static str {
    match self {
      ResponseType::Default => "default",
      ResponseType::Basic => "basic",
      ResponseType::Error => "error",
    }
  }
}

#[derive(JsLifetime)]
#[rquickjs::class(rename = "Response")]
pub struct Response<'js> {
  pub(crate) body: Body<'js>,
  pub(crate) status: u16,
  #[qjs(skip_trace)]
  pub(crate) status_text: String,
  pub(crate) headers: Class<'js, Headers>,
  #[qjs(skip_trace)]
  pub(crate) url: String,
  #[qjs(skip_trace)]
  kind: ResponseType,
  #[qjs(skip_trace)]
  redirected: bool,
}

impl<'js> Trace<'js> for Response<'js> {
  fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
    self.body.trace(tracer);
    self.headers.trace(tracer);
  }
}

/// A status argument as Web IDL converts an `unsigned short`: through
/// `ToNumber`, NaN and the infinities as 0, truncated, wrapped modulo 2^16.
fn unsigned_short<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<u16> {
  let n = Coerced::<f64>::from_js(ctx, value)?.0;
  let n = if n.is_finite() { n.trunc().rem_euclid(UNSIGNED_SHORT_RANGE) } else { 0.0 };
  Ok(n as u16)
}

/// A `ResponseInit`: status (default 200, in 200 to 599), status text and
/// headers, validated as the constructor's "initialize a response".
fn parse_init<'js>(
  ctx: &Ctx<'js>,
  init: Option<Value<'js>>,
  api: &str,
) -> rquickjs::Result<(u16, String, Class<'js, Headers>)> {
  let init = init_dictionary(ctx, init, api)?;
  let init = init.as_ref();
  let status = match member(init, "status")? {
    Some(value) => unsigned_short(ctx, value)?,
    None => 200,
  };
  if !forge::status::CONSTRUCTIBLE.contains(&status) {
    let (low, high) = (forge::status::CONSTRUCTIBLE.start(), forge::status::CONSTRUCTIBLE.end());
    return Err(Exception::throw_range(ctx, &format!("{api}: the status {status} is not in {low} to {high}")));
  }
  let status_text = match member(init, "statusText")? {
    Some(value) => to_string(ctx, value)?,
    None => String::new(),
  };
  if !forge::status::is_reason_phrase(&status_text) {
    return Err(Exception::throw_type(ctx, &format!("{api}: {status_text:?} is not a status text")));
  }
  let pairs = match member(init, "headers")? {
    Some(value) => header_pairs_from_init(ctx, &value, api)?,
    None => Vec::new(),
  };
  Ok((status, status_text, Class::instance(ctx.clone(), Headers::from_pairs(pairs))?))
}

impl<'js> Response<'js> {
  fn constructed(status: u16, status_text: String, headers: Class<'js, Headers>, body: Body<'js>) -> Self {
    Response { body, status, status_text, headers, url: String::new(), kind: ResponseType::Default, redirected: false }
  }

  /// A response with `body` (already extracted) and the type it implies,
  /// as "initialize a response" does: no body for a null body status.
  fn with_body(
    ctx: &Ctx<'js>,
    init: Option<Value<'js>>,
    body: Option<(Body<'js>, Option<String>)>,
    api: &str,
  ) -> rquickjs::Result<Self> {
    let (status, status_text, headers) = parse_init(ctx, init, api)?;
    let Some((body, content_type)) = body else {
      return Ok(Response::constructed(status, status_text, headers, Body::null()));
    };
    if forge::status::is_null_body(status) {
      return Err(Exception::throw_type(ctx, &format!("{api}: a response with status {status} has no body")));
    }
    if let Some(content_type) = content_type {
      let headers = headers.borrow();
      if !headers.contains("content-type") {
        headers.push("content-type", &content_type);
      }
    }
    Ok(Response::constructed(status, status_text, headers, body))
  }

  fn read(&self, ctx: &Ctx<'js>, options: Opt<Value<'js>>, api: &'static str) -> BodyRead<'js> {
    match read_limits(ctx, options.0.as_ref(), api) {
      Ok(limits) => self.body.read_all(ctx, &limits, api),
      Err(message) => crate::standards_plugins::body::ready(Err(message)),
    }
  }
}

#[rquickjs::methods]
impl<'js> Response<'js> {
  #[qjs(constructor)]
  pub fn new(
    ctx: Ctx<'js>,
    _new: Constructing<Response<'js>>,
    body: Opt<Value<'js>>,
    init: Opt<Value<'js>>,
  ) -> rquickjs::Result<Self> {
    const API: &str = "Response";
    let body = match body.0.filter(|value| !value.is_null() && !value.is_undefined()) {
      Some(value) => {
        let extracted = extract_body(&ctx, &value, API)?;
        Some((extracted.body, extracted.content_type))
      }
      None => None,
    };
    Response::with_body(&ctx, init.0, body, API)
  }

  /// A response of `data` as JSON (`application/json`); a `TypeError` when
  /// it has no JSON form.
  #[qjs(static, rename = "json")]
  pub fn json_static(ctx: Ctx<'js>, data: Value<'js>, init: Opt<Value<'js>>) -> rquickjs::Result<Self> {
    const API: &str = "Response.json";
    let Some(json) = ctx.json_stringify(data)? else {
      return Err(Exception::throw_type(&ctx, &format!("{API}: the data has no JSON form")));
    };
    let body = Body::bytes(json.to_string()?.into_bytes());
    Response::with_body(&ctx, init.0, Some((body, Some(forge::mime::APPLICATION_JSON.to_string()))), API)
  }

  /// A network error: type "error", status 0, no body.
  #[qjs(static)]
  pub fn error(ctx: Ctx<'js>) -> rquickjs::Result<Self> {
    let headers = Class::instance(ctx.clone(), Headers::from_pairs(Vec::new()))?;
    let mut response = Response::constructed(0, String::new(), headers, Body::null());
    response.kind = ResponseType::Error;
    Ok(response)
  }

  /// A redirect to `url` (absolute: there is no base URL) with `status`, a
  /// redirect status (default 302).
  #[qjs(static)]
  pub fn redirect(ctx: Ctx<'js>, url: Value<'js>, status: Opt<Value<'js>>) -> rquickjs::Result<Self> {
    const API: &str = "Response.redirect";
    let text = to_string(&ctx, url)?;
    let Some(record) = forge::url::parse(&text, None) else {
      return Err(Exception::throw_type(&ctx, &format!("{API}: invalid URL: {text}")));
    };
    let status = match status.0.filter(|value| !value.is_undefined()) {
      Some(value) => unsigned_short(&ctx, value)?,
      None => forge::status::DEFAULT_REDIRECT,
    };
    if !forge::status::is_redirect(status) {
      return Err(Exception::throw_range(&ctx, &format!("{API}: {status} is not a redirect status")));
    }
    let headers = Class::instance(ctx.clone(), Headers::from_pairs(vec![("location".to_string(), record.href)]))?;
    Ok(Response::constructed(status, String::new(), headers, Body::null()))
  }

  #[qjs(get, enumerable, configurable, rename = "type")]
  pub fn response_type(this: Branded<'js, Self>) -> &'static str {
    let this = this.borrow();
    this.kind.as_str()
  }

  #[qjs(get, enumerable, configurable)]
  pub fn url(this: Branded<'js, Self>) -> String {
    let this = this.borrow();
    this.url.clone()
  }

  /// At least one redirect was followed to fetch this response.
  #[qjs(get, enumerable, configurable)]
  pub fn redirected(this: Branded<'js, Self>) -> bool {
    let this = this.borrow();
    this.redirected
  }

  #[qjs(get, enumerable, configurable)]
  pub fn status(this: Branded<'js, Self>) -> u16 {
    let this = this.borrow();
    this.status
  }

  #[qjs(get, enumerable, configurable)]
  pub fn ok(this: Branded<'js, Self>) -> bool {
    let this = this.borrow();
    forge::status::is_ok(this.status)
  }

  #[qjs(get, enumerable, configurable, rename = "statusText")]
  pub fn status_text(this: Branded<'js, Self>) -> String {
    let this = this.borrow();
    this.status_text.clone()
  }

  #[qjs(get, enumerable, configurable)]
  pub fn headers(this: Branded<'js, Self>) -> Class<'js, Headers> {
    let this = this.borrow();
    this.headers.clone()
  }

  /// The body as a `ReadableStream` of `Uint8Array` chunks, the same object
  /// on every read; `null` without a body. A fetched response reads the
  /// network stream; a stream given to the constructor is returned as-is.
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

  /// A copy whose body is a branch of this one's (`tee`), so both can be
  /// read. A `TypeError` once the body is used.
  #[qjs(rename = "clone")]
  pub fn clone_response(this: Branded<'js, Self>, ctx: Ctx<'js>) -> rquickjs::Result<Self> {
    let this = this.borrow();
    let headers = headers_copy(&ctx, &this.headers.borrow())?;
    Ok(Response {
      body: this.body.tee(&ctx, "Response.clone")?,
      status: this.status,
      status_text: this.status_text.clone(),
      headers,
      url: this.url.clone(),
      kind: this.kind,
      redirected: this.redirected,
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
    collect_text(this.read(&ctx, options, "Response.text"))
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
    collect_bytes(this.read(&ctx, options, "Response.bytes"))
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
    collect_array_buffer(this.read(&ctx, options, "Response.arrayBuffer"))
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
    collect_json(this.read(&ctx, options, "Response.json"))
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
    read_blob(&ctx, &this.body, content_type, options.0.as_ref(), "Response.blob")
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
    read_form_data(&ctx, &this.body, content_type, options.0.as_ref(), "Response.formData")
  }
}

/// A fetched response (type "basic"), from what forge read: the body is the
/// network stream, drained on demand, or none for a null body status or a
/// `HEAD` request (`head`), whose stream is dropped then. `signal` is the
/// request's: its abort after the headers errors the body.
#[cfg(feature = "http")]
pub(crate) fn response_from_parts<'js>(
  ctx: &Ctx<'js>,
  data: forge::fetch::ResponseData,
  head: bool,
  signal: Option<Class<'js, crate::standards_plugins::abort::AbortSignal<'js>>>,
) -> rquickjs::Result<Class<'js, Response<'js>>> {
  let headers = headers_from_pairs(ctx, data.headers)?;
  let body = match head || forge::status::is_null_body(data.status) {
    true => Body::null(),
    false => Body::incoming(data.body, data.body_length, signal),
  };
  let response = Response {
    body,
    status: data.status,
    status_text: data.status_text,
    headers,
    url: data.url,
    kind: ResponseType::Basic,
    redirected: data.redirected,
  };
  Class::instance(ctx.clone(), response)
}

pub(crate) fn init_response(ctx: &Ctx<'_>) {
  crate::plugins::js_source::define_class::<Response>(ctx).expect("define Response class");
  crate::plugins::marshal::to_string_tag::<Response>(ctx, "Response");
  crate::standards_plugins::inspect::define_class::<Response>(
    ctx,
    &["type", "url", "redirected", "status", "ok", "statusText", "headers", "bodyUsed"],
  );
}

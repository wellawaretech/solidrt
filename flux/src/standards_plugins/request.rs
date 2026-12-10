#[cfg(feature = "http")]
use forge::http::UpgradeHandle;
use rquickjs::class::Trace;
use rquickjs::promise::Promised;
use rquickjs::{Class, Ctx, JsLifetime, Object, Value};
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;

#[cfg(feature = "http")]
use crate::forge_plugins::websocket::ServeUpgrade;
use crate::plugins::js_error::JsResult;
use crate::plugins::marshal::OptArg;
#[cfg(feature = "http")]
use crate::standards_plugins::body::ByteStream;
use crate::standards_plugins::body::{
  body_read_all, body_stream, collect_array_buffer, collect_bytes, collect_json, collect_text, extract_body_value,
  BodyRead, JsArrayBuffer, JsBytes, JsonValue, MessageBody,
};
#[cfg(feature = "http")]
use crate::standards_plugins::headers::headers_from_pairs;
use crate::standards_plugins::headers::{headers_from_init, Headers};

type BodyFuture<'js, T> = Promised<Pin<Box<dyn Future<Output = JsResult<T>> + 'js>>>;

#[derive(JsLifetime)]
#[rquickjs::class(rename = "Request")]
pub struct Request<'js> {
  /// The readable body: buffered (a JS-constructed Request) or a streamed network
  /// body (an incoming server request, read incrementally). Shared with Response.
  #[qjs(skip_trace)]
  pub(crate) body: MessageBody,
  /// The body's `ReadableStream` once `.body` handed it out, kept so every
  /// read sees the same stream; taken by a reader (`text()`), which drains it.
  pub(crate) stream: RefCell<Option<Object<'js>>>,
  #[qjs(skip_trace)]
  pub(crate) method: String,
  #[qjs(skip_trace)]
  pub(crate) url: String,
  pub(crate) headers: Class<'js, Headers>,
  // Matched path parameters, populated by the router (empty object otherwise).
  pub(crate) params: Object<'js>,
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
  fn trace<'a>(&self, tracer: rquickjs::class::Tracer<'a, 'js>) {
    self.headers.trace(tracer);
    self.params.trace(tracer);
    if let Some(stream) = &*self.stream.borrow() {
      stream.trace(tracer);
    }
    #[cfg(feature = "http")]
    if let Some(upgrade) = &*self.upgrade.borrow() {
      upgrade.trace(tracer);
    }
  }
}

#[rquickjs::methods]
impl<'js> Request<'js> {
  #[qjs(constructor)]
  pub fn new(ctx: Ctx<'js>, url: String, init: OptArg<Object<'js>>) -> rquickjs::Result<Self> {
    let method: String = init
      .0
      .as_ref()
      .and_then(|o| o.get::<_, String>("method").ok())
      .unwrap_or_else(|| "GET".to_string())
      .to_uppercase();
    let body_bytes = match init.0.as_ref().and_then(|o| o.get::<_, Value>("body").ok()) {
      Some(v) => extract_body_value(&v, "Request")?,
      None => Vec::new(),
    };
    let headers_val = init.0.as_ref().and_then(|o| o.get::<_, Value>("headers").ok());
    let headers = headers_from_init(&ctx, headers_val.as_ref())?;
    let params = Object::new(ctx.clone())?;
    Ok(Request {
      body: MessageBody::buffered(body_bytes),
      stream: RefCell::new(None),
      method,
      url,
      headers,
      params,
      #[cfg(feature = "http")]
      upgrade: RefCell::new(None),
      #[cfg(feature = "http")]
      remote: None,
      #[cfg(feature = "http")]
      peer_key: None,
    })
  }

  #[qjs(get)]
  pub fn method(&self) -> String {
    self.method.clone()
  }

  #[qjs(get)]
  pub fn url(&self) -> String {
    self.url.clone()
  }

  #[qjs(get)]
  pub fn headers(&self) -> Class<'js, Headers> {
    self.headers.clone()
  }

  #[qjs(get)]
  pub fn params(&self) -> Object<'js> {
    self.params.clone()
  }

  /// The body as a `ReadableStream` of `Uint8Array` chunks, the same object
  /// on every read. An incoming request reads its network stream
  /// (incrementally, constant-memory for large uploads); a buffered one
  /// yields its bytes as one chunk. `for await` ready.
  #[qjs(get)]
  pub fn body(&self, ctx: Ctx<'js>) -> rquickjs::Result<Object<'js>> {
    body_stream(&ctx, &self.body, &self.stream)
  }

  pub fn text(&self, ctx: Ctx<'js>) -> rquickjs::Result<BodyFuture<'js, String>> {
    Ok(Promised(Box::pin(collect_text(self.read_all(&ctx)?))))
  }

  pub fn bytes(&self, ctx: Ctx<'js>) -> rquickjs::Result<BodyFuture<'js, JsBytes>> {
    Ok(Promised(Box::pin(collect_bytes(self.read_all(&ctx)?))))
  }

  #[qjs(rename = "arrayBuffer")]
  pub fn array_buffer(&self, ctx: Ctx<'js>) -> rquickjs::Result<BodyFuture<'js, JsArrayBuffer>> {
    Ok(Promised(Box::pin(collect_array_buffer(self.read_all(&ctx)?))))
  }

  pub fn json(&self, ctx: Ctx<'js>) -> rquickjs::Result<BodyFuture<'js, JsonValue>> {
    Ok(Promised(Box::pin(collect_json(self.read_all(&ctx)?))))
  }
}

impl<'js> Request<'js> {
  fn read_all(&self, ctx: &Ctx<'js>) -> rquickjs::Result<BodyRead<'js>> {
    body_read_all(ctx, &self.body, &self.stream)
  }
}

/// Build a Request directly from Rust state (used by serve.rs). `body` is the
/// incoming request body stream, read incrementally by the handler rather than
/// buffered up front. `params` are matched route path parameters; pass an empty
/// Vec when there is no route match.
#[cfg(feature = "http")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn request_from_parts<'js>(
  ctx: &Ctx<'js>,
  method: String,
  url: String,
  body: ByteStream,
  headers: Vec<(String, String)>,
  params: Vec<(String, String)>,
  upgrade: Option<UpgradeHandle>,
  remote: Option<forge::http::Remote>,
  peer_key: Option<String>,
) -> rquickjs::Result<Class<'js, Request<'js>>> {
  let headers = headers_from_pairs(ctx, headers)?;
  let params_obj = Object::new(ctx.clone())?;
  for (k, v) in params {
    params_obj.set(k, v)?;
  }
  Class::instance(
    ctx.clone(),
    Request {
      body: MessageBody::incoming(body),
      stream: RefCell::new(None),
      method,
      url,
      headers,
      params: params_obj,
      upgrade: RefCell::new(upgrade.map(ServeUpgrade::Ready)),
      remote,
      peer_key,
    },
  )
}

pub(crate) fn init_request(ctx: &Ctx<'_>) {
  Class::<Request>::define(&ctx.globals()).expect("define Request class");
}

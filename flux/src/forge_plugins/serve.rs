use rquickjs::class::Trace;
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::MaybePromise;
use rquickjs::{Class, Ctx, Exception, Function, IntoJs, JsLifetime, Object, Value};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use crate::forge_plugins::net::{certificate_arg, tls_server_options};
#[cfg(feature = "p2p")]
use crate::forge_plugins::p2p::P2pEndpoint;
use crate::forge_plugins::websocket::{message_payload, parse_ws_handlers, spawn_socket, ServeUpgrade, WsHandlers};
use crate::logger::{format_js_error, CtxLogger, Logger};
use crate::pending::PendingOps;
use crate::plugins::marshal::{define_field, mark_observed, quiet, timeout_option, usv_string, OptArg};
use crate::standards_plugins::body::{pump_async_iterable, ByteStream, ReplyBody};
use crate::standards_plugins::headers::header_pairs_from_init;
use crate::standards_plugins::request::{request_from_parts, Request};
use crate::standards_plugins::response::Response;
use forge::http::{
  accept_loop, bind_listener, serve_connection, serve_tls_connection, LocalExecutor, Remote, Reply, RequestParts,
  Route, RouteTable, ServeLimits, ServerShared, CLOSE_DRAIN_TIMEOUT,
};
#[cfg(feature = "p2p")]
use forge::http::{accept_loop_p2p, serve_p2p_connection};
use forge::websocket::{accept_upgrade, Topics};

// Marshalling only: the listener, connection lifecycle, request parts, reply
// bodies, and routing table live in `forge::http`; this layer parses the serve
// options, builds the JS Request, calls the JS handlers, and turns what they
// return into a `Reply`.

/// The protocols an HTTPS `serve` accepts by ALPN, in preference order:
/// HTTP/2 first, as `Deno.serve` does, then HTTP/1.1 (the WebSocket upgrade).
const SERVE_TLS_ALPN: [&str; 2] = ["h2", "http/1.1"];

/// What `serve` throws after `p2p protocol "<protocol>"` for a protocol the
/// endpoint was not created with.
#[cfg(feature = "p2p")]
const NOT_A_PROTOCOL: &str = "is not in the endpoint's protocols";

/// Take a Response's bytes or blob as a blob; a body that is a stream (or
/// none) gives an empty one.
fn buffered_blob(r: &Response<'_>) -> forge::blob::Blob {
  match r.body.take_for_reply() {
    ReplyBody::Bytes(bytes) => forge::blob::Blob::from_bytes(bytes),
    ReplyBody::Blob(blob) => blob,
    _ => forge::blob::Blob::default(),
  }
}

/// Build a streamed reply: spawn a task that drives the JS stream body
/// (`resp.stream`), feeding its chunks into the reply over chunked transfer
/// encoding (no Content-Length). The handler has already returned, so production
/// continues on the executor while hyper flushes frames as they arrive.
fn stream_response<'js>(ctx: &Ctx<'js>, resp: &Response<'js>, iterable: Object<'js>, logger: &Logger) -> Reply {
  let (tx, reply) = match Reply::streamed(resp.status, &resp.headers.borrow().pairs()) {
    Ok(streamed) => streamed,
    Err(e) => {
      // The body goes nowhere: its stream is cancelled, so its source stops.
      cancel_stream(&iterable);
      return refused(&e, logger);
    }
  };

  let pump_ctx = ctx.clone();
  let logger = ctx.logger();
  ctx.spawn(async move {
    pump_async_iterable(pump_ctx, iterable, tx, logger).await;
  });

  reply
}

/// Build a streamed reply over a native byte stream: the handler returned a
/// fetched Response (`return fetch(upstream)`), whose body is the network
/// stream itself, relayed chunk by chunk without a pass through JS. The relay
/// ends with the stream, its first error, or the client going away.
fn stream_incoming(resp: &Response<'_>, mut stream: ByteStream, logger: &Logger) -> Reply {
  let (tx, reply) = match Reply::streamed(resp.status, &resp.headers.borrow().pairs()) {
    Ok(streamed) => streamed,
    Err(e) => return refused(&e, logger),
  };
  tokio::spawn(async move {
    while let Some(Ok(chunk)) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
      if tx.send(chunk.to_vec()).await.is_err() {
        break;
      }
    }
  });
  reply
}

fn response_from_value<'js>(val: Value<'js>, logger: &Logger) -> Reply {
  if val.is_string() {
    // The string's USVString (a lone surrogate as U+FFFD), as a string body
    // of a Response is sent.
    return match usv_string(val.ctx(), val.clone()) {
      Ok(text) => Reply::text(200, &text),
      Err(e) => {
        logger.warn(&format!("[flux] serve: the response text cannot be read: {e}"));
        internal_error()
      }
    };
  }
  if let Ok(class) = Class::<Response>::from_value(&val) {
    let resp = class.borrow();
    return match resp.body.take_for_reply() {
      ReplyBody::Js(stream) => stream_response(val.ctx(), &resp, stream, logger),
      ReplyBody::Native(stream) => stream_incoming(&resp, stream, logger),
      ReplyBody::Bytes(bytes) => full_or_refused(resp.status, &resp.headers.borrow().pairs(), bytes.to_vec(), logger),
      ReplyBody::Blob(blob) => blob_or_refused(resp.status, &resp.headers.borrow().pairs(), &blob, logger),
      ReplyBody::Empty => full_or_refused(resp.status, &resp.headers.borrow().pairs(), Vec::new(), logger),
    };
  }
  logger.warn("[flux] serve fetch must return a string or a Response");
  internal_error()
}

fn internal_error() -> Reply {
  Reply::text(500, "Internal Server Error")
}

/// The 500 of a Response whose status or headers no reply may carry, said
/// in the log.
fn refused(error: &str, logger: &Logger) -> Reply {
  logger.warn(&format!("[flux] serve: the response cannot be sent: {error}"));
  internal_error()
}

/// Cancel a JS body stream that will not be sent: `stream.cancel()`, its
/// outcome nobody's to observe.
fn cancel_stream(stream: &Object<'_>) {
  let ctx = stream.ctx();
  let Some(Some(cancel)) = quiet(ctx, stream.get::<_, Option<Function>>("cancel")) else {
    return;
  };
  if let Some(outcome) = quiet(ctx, cancel.call::<_, Value>((rquickjs::function::This(stream.clone()),))) {
    mark_observed(&outcome);
  }
}

/// `Reply::full`, or the 500 of `refused`.
fn full_or_refused(status: u16, headers: &[(String, String)], body: Vec<u8>, logger: &Logger) -> Reply {
  Reply::full(status, headers, body).unwrap_or_else(|e| refused(&e, logger))
}

/// A blob's reply, with a `Content-Length` (`Reply::blob`), or the 500 of
/// `refused`.
fn blob_or_refused(status: u16, headers: &[(String, String)], blob: &forge::blob::Blob, logger: &Logger) -> Reply {
  Reply::blob(status, headers, blob).unwrap_or_else(|e| refused(&e, logger))
}

/// A `routes` value that is a plain `Response`, captured once at registration so
/// the same bytes can be served on every request. A held JS `Response` would have
/// its body consumed (`take`) after the first serve, so we snapshot it instead:
/// its bytes, or its blob, whose file parts are read anew for each request.
struct StaticResponse {
  status: u16,
  headers: Vec<(String, String)>,
  body: forge::blob::Blob,
}

fn snapshot_response<'js>(r: &Response<'js>) -> StaticResponse {
  StaticResponse { status: r.status, headers: r.headers.borrow().pairs(), body: buffered_blob(r) }
}

enum RouteHandler<'js> {
  Fn(Function<'js>),
  Static(StaticResponse),
  /// Per-method object, e.g. `{ GET, POST }`. Keys are uppercased HTTP methods.
  Methods(Vec<(String, Function<'js>)>),
}

/// Parse the `routes` option into a compiled table. A value may be a handler
/// function `(req, server) => Response` or a static `Response`; anything else is
/// warned about and skipped.
fn parse_routes<'js>(
  opts: &Object<'js>,
  logger: &Logger,
) -> rquickjs::Result<Option<Rc<RouteTable<RouteHandler<'js>>>>> {
  let Some(routes_obj): Option<Object<'js>> = opts.get("routes")? else {
    return Ok(None);
  };

  let mut routes = Vec::new();
  // The keys as JS strings, converted by length and validated: a key read
  // as a Rust string straight from its atom is cut at a NUL and not checked
  // for UTF-8. The value is read with the JS key itself.
  for js_key in routes_obj.keys::<rquickjs::String<'js>>() {
    let js_key = js_key?;
    let Ok(key) = js_key.to_string() else {
      logger.warn("[flux] serve route ignored: its path must be valid text");
      continue;
    };
    let value: Value<'js> = routes_obj.get(js_key)?;
    // Order matters: a Function is also an object, so check it first; a Response
    // class instance is also an object, so check it before the per-method object.
    let handler = if let Some(f) = value.as_function() {
      RouteHandler::Fn(f.clone())
    } else if let Ok(resp) = Class::<Response>::from_value(&value) {
      RouteHandler::Static(snapshot_response(&resp.borrow()))
    } else if let Some(obj) = value.as_object() {
      let mut methods = Vec::new();
      for js_method in obj.keys::<rquickjs::String<'js>>() {
        let js_method = js_method?;
        let Ok(method) = js_method.to_string() else {
          logger.warn(&format!("[flux] serve route {key} method ignored: its name must be valid text"));
          continue;
        };
        let mv: Value<'js> = obj.get(js_method)?;
        match mv.as_function() {
          Some(f) => methods.push((method.to_uppercase(), f.clone())),
          None => logger.warn(&format!("[flux] serve route {key} method {method} ignored: value must be a function")),
        }
      }
      RouteHandler::Methods(methods)
    } else {
      logger.warn(&format!("[flux] serve route {key} ignored: value must be a function, Response, or method object"));
      continue;
    };
    routes.push(Route::new(&key, handler));
  }
  Ok(Some(Rc::new(RouteTable::from_routes(routes))))
}

/// The JS handler set a running server dispatches to. Cloned per connection and
/// per request; every field is a cheap GC-handle or `Rc` clone.
#[derive(Clone)]
struct Handlers<'js> {
  fetch_fn: Option<Function<'js>>,
  error_fn: Option<Function<'js>>,
  routes: Option<Rc<RouteTable<RouteHandler<'js>>>>,
  websocket: Option<Rc<WsHandlers<'js>>>,
  server: Class<'js, Server<'js>>,
}

/// Invoke a JS request handler `(req, server)`, await a promise result, and turn
/// the value into a reply. A throw or rejection routes through the `error`
/// handler. A request upgraded to a websocket during the call gets its held 101
/// reply instead.
async fn call_handler<'js>(
  f: &Function<'js>,
  req_class: Class<'js, Request<'js>>,
  handlers: &Handlers<'js>,
  logger: &Logger,
) -> Reply {
  let ctx = f.ctx().clone();
  let error_fn = handlers.error_fn.as_ref();
  let val = match f
    .call::<(Class<'_, Request<'_>>, Class<'_, Server<'_>>), Value<'_>>((req_class.clone(), handlers.server.clone()))
  {
    Ok(v) => v,
    Err(e) => return error_response(&ctx, e, error_fn, logger).await,
  };
  mark_observed(&val);
  let resolved = match MaybePromise::from_value(val).into_future::<Value<'_>>().await {
    Ok(v) => v,
    Err(e) => return error_response(&ctx, e, error_fn, logger).await,
  };
  if let Some(reply) = take_upgrade(&ctx, &req_class, handlers, &resolved, logger) {
    return reply;
  }
  response_from_value(resolved, logger)
}

/// If `server.upgrade(req)` accepted a websocket handshake during this handler
/// call, spawn the socket tasks and return the held 101 reply. Taking the slot
/// also drops an unused `Ready` capability: once the handler has returned a
/// normal response, the request can no longer upgrade.
fn take_upgrade<'js>(
  ctx: &Ctx<'js>,
  req_class: &Class<'js, Request<'js>>,
  handlers: &Handlers<'js>,
  resolved: &Value<'js>,
  logger: &Logger,
) -> Option<Reply> {
  let slot = req_class.borrow().upgrade.borrow_mut().take();
  let Some(ServeUpgrade::Accepted { handshake, data, remote }) = slot else {
    return None;
  };
  if !resolved.is_undefined() {
    logger.warn("[flux] serve: handler returned a value after upgrade(); it is ignored");
  }
  let Some(ws_handlers) = handlers.websocket.clone() else {
    // upgrade() refuses without a websocket option, so this should not happen.
    logger.warn("[flux] serve: upgraded request without websocket handlers");
    return Some(internal_error());
  };
  let server = handlers.server.borrow();
  let phase = server.shared.subscribe();
  let (reply, socket) = handshake.into_parts();
  spawn_socket(ctx, socket, ws_handlers, phase, logger.clone(), data, remote, server.topics.clone());
  Some(reply)
}

/// Build the reply for a failed `fetch`: either the callback threw or its
/// returned promise rejected. In both cases rquickjs re-throws the value into
/// the context, so `ctx.catch()` yields the JS error to hand to the user's
/// `error(err)` handler. With no handler (or if the handler itself throws or
/// rejects) we fall back to a plaintext 500. The handler is never re-entered on
/// its own failure, so there is no error loop.
async fn error_response<'js>(
  ctx: &Ctx<'js>,
  _err: rquickjs::Error,
  error_fn: Option<&Function<'js>>,
  logger: &Logger,
) -> Reply {
  let exception = ctx.catch();
  logger.warn(&format!("[flux] serve fetch error: {}", crate::logger::format_thrown(ctx, &exception)));

  let ef = match error_fn {
    Some(f) => f,
    None => return internal_error(),
  };

  let val = match ef.call::<(Value<'_>,), Value<'_>>((exception,)) {
    Ok(v) => v,
    Err(e) => {
      logger.warn(&format!("[flux] serve error handler threw: {}", format_js_error(ctx, e)));
      return internal_error();
    }
  };
  mark_observed(&val);

  let resolved = match MaybePromise::from_value(val).into_future::<Value<'_>>().await {
    Ok(v) => v,
    Err(e) => {
      logger.warn(&format!("[flux] serve error handler rejected: {}", format_js_error(ctx, e)));
      return internal_error();
    }
  };

  response_from_value(resolved, logger)
}

/// Build the JS `Request` from `parts` (plus any captured path `params`) and run
/// it through the handler function. Shared by route fns, per-method fns, and the
/// `fetch` fallback.
async fn dispatch_fn<'js>(
  f: &Function<'js>,
  parts: RequestParts,
  params: Vec<(String, String)>,
  handlers: &Handlers<'js>,
  logger: &Logger,
) -> Reply {
  let ctx = f.ctx().clone();
  let req_class = match request_from_parts(
    &ctx,
    parts.method,
    parts.url,
    parts.body,
    parts.body_length,
    parts.headers,
    params,
    parts.upgrade,
    parts.remote,
    parts.peer_key,
  ) {
    Ok(c) => c,
    Err(e) => {
      logger.warn(&format!("[flux] serve build Request error: {e}"));
      return internal_error();
    }
  };
  call_handler(f, req_class, handlers, logger).await
}

/// One request's dispatch: the route table first (a static route serves its
/// snapshot without building a Request; a per-method route answers 405 with
/// `Allow` for an unlisted method), then the `fetch` fallback, then 404.
async fn handle_request<'js>(parts: RequestParts, handlers: &Handlers<'js>, logger: &Logger) -> Reply {
  let fetch_fn = handlers.fetch_fn.as_ref();
  let routes = handlers.routes.as_deref();

  if let Some(table) = routes {
    let path = parts.url.split('?').next().unwrap_or(parts.url.as_str());
    if let Some((handler, params)) = table.lookup(path) {
      match handler {
        RouteHandler::Static(s) => return blob_or_refused(s.status, &s.headers, &s.body, logger),
        RouteHandler::Fn(f) => return dispatch_fn(f, parts, params, handlers, logger).await,
        RouteHandler::Methods(methods) => {
          return match methods.iter().find(|(m, _)| *m == parts.method) {
            Some((_, f)) => dispatch_fn(f, parts, params, handlers, logger).await,
            None => {
              let allow = methods.iter().map(|(m, _)| m.clone()).collect::<Vec<_>>().join(", ");
              full_or_refused(405, &[("Allow".to_string(), allow)], b"Method Not Allowed".to_vec(), logger)
            }
          };
        }
      }
    }
  }

  // No route matched: fall through to the `fetch` handler, or 404 without one.
  match fetch_fn {
    Some(f) => dispatch_fn(f, parts, Vec::new(), handlers, logger).await,
    None => Reply::text(404, "Not Found"),
  }
}

/// Handle returned by `serve` (`flux:http`). Loosely models Bun's `Server`:
/// `close()` plus `port`/`host`/`url` introspection. `close()` returns the
/// drain (`forge::http::ServerShared::close`): it stops accepting, asks each
/// open connection to end, and drops what is still open at its bound.
#[derive(JsLifetime)]
#[rquickjs::class(rename = "Server")]
pub struct Server<'js> {
  shared: Arc<ServerShared>,
  /// The promise of the first `close()`, which every later call returns.
  closed: std::cell::RefCell<Option<rquickjs::Promise<'js>>>,
  port: u16,
  host: String,
  /// Whether `serve` got a `websocket` option; without one `upgrade()` refuses.
  has_websocket: bool,
  /// The pub/sub topic registry shared with every socket of this server.
  topics: Topics,
  /// The certificate the TCP listener presents when `serve` got a `tls`
  /// option (it serves HTTPS); `None` for plain HTTP.
  cert: Option<forge::tls::ServerCert>,
}

impl<'js> Trace<'js> for Server<'js> {
  fn trace<'a>(&self, tracer: rquickjs::class::Tracer<'a, 'js>) {
    if let Some(closed) = self.closed.borrow().as_ref() {
      closed.trace(tracer);
    }
  }
}

#[rquickjs::methods]
impl<'js> Server<'js> {
  /// Accept a websocket handshake for `req`. On true the handler must return
  /// nothing: the held 101 reply is sent when it returns, and the `websocket`
  /// callbacks take over the connection. False means the request cannot upgrade
  /// (not a websocket request, already upgraded, or no `websocket` option), so
  /// the handler can serve a normal response instead. Options: `data` becomes
  /// `ws.data` on the socket handle; `headers` (object or Headers) are added to
  /// the 101 response (e.g. Set-Cookie). A getter of the options that
  /// throws throws out of the call.
  pub fn upgrade(
    &self,
    ctx: Ctx<'js>,
    req: Class<'js, Request<'js>>,
    opts: OptArg<Object<'js>>,
  ) -> rquickjs::Result<bool> {
    let logger = ctx.logger();
    if !self.has_websocket {
      logger.warn("[flux] serve: upgrade() requires a websocket option on serve()");
      return Ok(false);
    }

    let mut data: Option<Value<'js>> = None;
    let mut extra_headers = Vec::new();
    if let Some(o) = opts.0 {
      data = Some(o.get::<_, Value>("data")?).filter(|v| !v.is_undefined() && !v.is_null());
      let headers_val: Value<'js> = o.get("headers")?;
      if !headers_val.is_undefined() && !headers_val.is_null() {
        match header_pairs_from_init(&ctx, &headers_val, "upgrade") {
          Ok(pairs) => extra_headers = pairs,
          Err(e) => {
            let message = crate::logger::format_js_error(&ctx, e);
            logger.warn(&format!("[flux] serve: upgrade failed: invalid headers option: {message}"));
            return Ok(false);
          }
        }
      }
    }

    let req = req.borrow();
    let headers = req.headers.borrow().pairs();
    let mut slot = req.upgrade.borrow_mut();
    let Some(ServeUpgrade::Ready(handle)) = slot.take() else {
      return Ok(false);
    };
    match accept_upgrade(&headers, handle, &extra_headers) {
      Ok(handshake) => {
        *slot = Some(ServeUpgrade::Accepted { handshake, data, remote: req.remote.clone() });
        Ok(true)
      }
      Err(e) => {
        logger.warn(&format!("[flux] serve: upgrade failed: {e}"));
        Ok(false)
      }
    }
  }

  /// Publish a message (string or Uint8Array) to every socket subscribed to
  /// `topic`. Returns the number of sockets the message was queued to.
  pub fn publish(&self, topic: String, data: Value<'js>) -> rquickjs::Result<i32> {
    let (kind, payload) = message_payload(&data)?;
    Ok(self.topics.publish(&topic, kind, payload, None))
  }

  /// How many sockets are currently subscribed to `topic`.
  #[qjs(rename = "subscriberCount")]
  pub fn subscriber_count(&self, topic: String) -> usize {
    self.topics.subscriber_count(&topic)
  }

  /// The peer of the connection `req` arrived on, as `{ address, port,
  /// family }`, or null when unknown (e.g. a JS-constructed Request). Models
  /// Bun's `server.requestIP`. A p2p peer has no IP: `address` is its endpoint
  /// id, `port` is 0, and `family` is `"p2p"`.
  #[qjs(rename = "requestIP")]
  pub fn request_ip(&self, ctx: Ctx<'js>, req: Class<'js, Request<'js>>) -> rquickjs::Result<Value<'js>> {
    match &req.borrow().remote {
      Some(Remote::Ip(addr)) => {
        let obj = Object::new(ctx)?;
        define_field(&obj, "address", addr.ip().to_string())?;
        define_field(&obj, "port", addr.port())?;
        define_field(&obj, "family", if addr.is_ipv4() { "IPv4" } else { "IPv6" })?;
        Ok(obj.into_value())
      }
      Some(Remote::Peer(id)) => {
        let obj = Object::new(ctx)?;
        define_field(&obj, "address", id.as_str())?;
        define_field(&obj, "port", 0)?;
        define_field(&obj, "family", "p2p")?;
        Ok(obj.into_value())
      }
      None => Ok(Value::new_null(ctx)),
    }
  }

  /// The client certificate's key of the connection `req` arrived on, in the
  /// `peerKey` form of a flux:net `Conn` (the SHA-256 of its
  /// SubjectPublicKeyInfo as lowercase hex), or null: no client certificate,
  /// plain HTTP, p2p, or a JS-constructed Request.
  #[qjs(rename = "peerKey")]
  pub fn peer_key(&self, ctx: Ctx<'js>, req: Class<'js, Request<'js>>) -> rquickjs::Result<Value<'js>> {
    match req.borrow().peer_key.clone() {
      Some(key) => key.into_js(&ctx),
      None => Ok(Value::new_null(ctx)),
    }
  }

  /// `close({ timeoutMs? })`: stop accepting, ask every open connection to
  /// end, and drop what is still open after `timeoutMs` (`CLOSE_DRAIN_TIMEOUT`
  /// by default, `Infinity` for no bound, 0 at once). The promise resolves
  /// with `{ dropped }`, the connections the bound cut, once nothing is
  /// open. A later call returns the same promise and only pulls the
  /// deadline in.
  pub fn close(&self, ctx: Ctx<'js>, opts: OptArg<Value<'js>>) -> rquickjs::Result<rquickjs::Promise<'js>> {
    // The options as Web IDL takes an options dictionary: undefined or null
    // is none given.
    let opts = match opts.0.filter(|value| !value.is_undefined() && !value.is_null()) {
      None => None,
      Some(value) => match value.into_object() {
        Some(object) => Some(object),
        None => return Err(Exception::throw_type(&ctx, "close: the options must be an object")),
      },
    };
    let timeout = timeout_option(&ctx, opts.as_ref(), true, "close", "timeoutMs", CLOSE_DRAIN_TIMEOUT)?;
    let Some(drain) = self.shared.close(timeout) else {
      return Ok(self.closed.borrow().clone().expect("a closed server holds its close promise"));
    };
    let (promise, resolve, _) = rquickjs::Promise::new(&ctx)?;
    *self.closed.borrow_mut() = Some(promise.clone());
    let resolve_ctx = ctx.clone();
    ctx.spawn(async move {
      let dropped = drain.await;
      let settle = || -> rquickjs::Result<()> {
        let outcome = Object::new(resolve_ctx.clone())?;
        define_field(&outcome, "dropped", dropped)?;
        resolve.call::<_, ()>((outcome,))
      };
      if let Err(e) = settle() {
        resolve_ctx.logger().warn(&format!("[flux] serve: close: {}", format_js_error(&resolve_ctx, e)));
      }
    });
    Ok(promise)
  }

  #[qjs(get)]
  pub fn port(&self) -> u16 {
    self.port
  }

  #[qjs(get)]
  pub fn host(&self) -> String {
    self.host.clone()
  }

  #[qjs(get)]
  pub fn url(&self) -> String {
    let scheme = if self.cert.is_some() { "https" } else { "http" };
    format!("{scheme}://{}:{}/", self.host, self.port)
  }

  /// `setCertificate({ cert, key })`: the certificate the TCP listener
  /// presents from the next handshake on (`forge::tls::ServerCert::set`);
  /// the connections made before keep theirs. Throws for a bad pair, which
  /// leaves the current one in place, and on a server without `tls`.
  #[qjs(rename = "setCertificate")]
  pub fn set_certificate(&self, ctx: Ctx<'js>, tls: OptArg<Value<'js>>) -> rquickjs::Result<()> {
    let throw = |m: &str| Exception::throw_message(&ctx, &format!("setCertificate: {m}"));
    let (cert, key) = certificate_arg(&ctx, tls)?;
    match &self.cert {
      Some(served) => served.set(&cert, &key).map_err(|m| throw(&m)),
      None => Err(throw("a plain HTTP server has no certificate (serve it with tls)")),
    }
  }
}

/// The per-connection request handler forge's connection loop calls: each
/// request dispatches into the JS handlers. Shared by the TCP and p2p accept
/// loops. Boxed because a closure cannot name its own async block's type.
fn request_handler<'js>(
  handlers: Handlers<'js>,
  logger: Logger,
) -> impl Fn(RequestParts) -> Pin<Box<dyn Future<Output = Reply> + 'js>> + 'js {
  move |parts| {
    let handlers = handlers.clone();
    let logger = logger.clone();
    Box::pin(async move { handle_request(parts, &handlers, &logger).await })
  }
}

/// `serve(opts)`: bind a listener, spawn the accept loop, return a `Server`.
/// A free function (not a closure) so its `'js` is properly higher-ranked, which
/// the invariant `Class<'js, Server<'js>>` return type requires.
fn serve_impl<'js>(ctx: Ctx<'js>, opts: Object<'js>) -> rquickjs::Result<Class<'js, Server<'js>>> {
  // `port` 0 (or omitted) asks the OS for a free port; the bound one is
  // read back from the listener below, so `server.port` is always real.
  let port: u16 = opts.get::<_, Option<u16>>("port")?.unwrap_or(0);
  // A handler that is no function reads as absent; a getter that throws
  // throws out of serve().
  let fetch_fn = opts.get::<_, Value<'js>>("fetch")?.into_function();
  let error_fn = opts.get::<_, Value<'js>>("error")?.into_function();
  let pending = PendingOps::of(&ctx);
  let logger = ctx.logger();
  let routes = parse_routes(&opts, &logger)?;
  let websocket = parse_ws_handlers(&opts)?;

  // The `p2p: { endpoint, protocol }` option: a flux:p2p Endpoint to accept
  // connections on next to the TCP listener, and the protocol (ALPN) to accept,
  // one of the endpoint's protocols. Taking its acceptor out here keeps the
  // accept loop free of JS types.
  // A build without the p2p feature has no Endpoint to accept on: the option
  // throws rather than serving TCP alone.
  #[cfg(not(feature = "p2p"))]
  if opts.contains_key("p2p")? {
    return Err(Exception::throw_message(&ctx, "serve: p2p needs a runtime built with the p2p feature"));
  }
  #[cfg(feature = "p2p")]
  let p2p = match opts.get::<_, Option<Object<'js>>>("p2p")? {
    Some(o) => {
      let endpoint: Option<Class<'js, P2pEndpoint>> = o.get("endpoint")?;
      match (endpoint, o.get::<_, Option<String>>("protocol")?) {
        (Some(ep), Some(protocol)) => match ep.borrow().core().acceptor(protocol.as_bytes()) {
          Some(acceptor) => Some(acceptor),
          None => {
            return Err(Exception::throw_message(&ctx, &format!("serve: p2p protocol \"{protocol}\" {NOT_A_PROTOCOL}")))
          }
        },
        _ => return Err(Exception::throw_message(&ctx, "serve: p2p requires an endpoint and a protocol")),
      }
    }
    None => None,
  };

  // The `tls` option: the TCP listener serves HTTPS, `h2` or `http/1.1` by
  // ALPN. Parsed before anything binds, so a bad option throws first.
  let tls_server = match opts.get::<_, Option<Object<'js>>>("tls")? {
    Some(o) => {
      let alpn = SERVE_TLS_ALPN.iter().map(|p| p.to_string()).collect();
      let options = tls_server_options(&ctx, "serve: tls", &o, alpn)?;
      let server =
        forge::tls::server_config(&options).map_err(|m| Exception::throw_message(&ctx, &format!("serve: tls: {m}")))?;
      Some(server)
    }
    None => None,
  };

  // The connection bounds, read before anything binds, so a bad one throws
  // first.
  let limits = ServeLimits {
    headers_timeout: timeout_option(
      &ctx,
      Some(&opts),
      false,
      "serve",
      "headersTimeoutMs",
      forge::http::HEADERS_TIMEOUT,
    )?,
    keep_alive_timeout: timeout_option(
      &ctx,
      Some(&opts),
      false,
      "serve",
      "keepAliveTimeoutMs",
      forge::http::KEEP_ALIVE_TIMEOUT,
    )?,
  };
  let host: Option<String> = opts.get("host")?;
  let host = host.unwrap_or_else(|| "0.0.0.0".to_string());
  let listener = bind_listener(&host, port).map_err(|e| Exception::throw_message(&ctx, &e))?;
  let port = listener
    .local_addr()
    .map_err(|e| Exception::throw_message(&ctx, &format!("serve: failed to read the bound address: {e}")))?
    .port();

  let shared = ServerShared::new(limits);

  // Build the handle up front so the same `Server` is both returned to the
  // caller and passed as the second `fetch(req, server)` argument.
  let server = Class::instance(
    ctx.clone(),
    Server {
      shared: shared.clone(),
      closed: std::cell::RefCell::new(None),
      port,
      host,
      has_websocket: websocket.is_some(),
      topics: Topics::default(),
      cert: tls_server.as_ref().map(|server| server.cert.clone()),
    },
  )?;
  let handlers = Handlers { fetch_fn, error_fn, routes, websocket, server: server.clone() };

  let loop_hold = pending.standing("server");
  let loop_ctx = ctx.clone();
  let loop_logger = logger.clone();
  let loop_handlers = handlers.clone();
  // With `tls`, one executor per server spawns the HTTP/2 streams of its
  // connections on the JS executor, as their request futures are not `Send`.
  let tls = tls_server.map(|server| {
    let exec_ctx = ctx.clone();
    (server.config, LocalExecutor::new(move |fut| exec_ctx.spawn(fut)))
  });
  // Each accepted socket spawns its own connection task. Spawning stays here in
  // the marshalling layer (the engine-free core hands sockets back through this
  // closure) so the core never touches `ctx.spawn`.
  let on_conn = move |remote, sock, life| {
    let handler = request_handler(loop_handlers.clone(), loop_logger.clone());
    match &tls {
      Some((config, exec)) => loop_ctx.spawn(serve_tls_connection(
        sock,
        config.clone(),
        remote,
        handler,
        loop_logger.clone(),
        life,
        exec.clone(),
      )),
      None => loop_ctx.spawn(serve_connection(sock, remote, handler, loop_logger.clone(), life)),
    }
  };
  // Called here, not in the task: the listener counts as open from now on,
  // so a `close()` right after `serve` waits for it.
  let accepting = accept_loop(listener, logger.clone(), shared.clone(), on_conn);
  ctx.spawn(async move {
    accepting.await;
    // Connection tasks end on the same close, within its bound, so the
    // runtime drains and the engine can exit.
    drop(loop_hold);
  });

  // The p2p twin of the TCP loop: a connection's io is its first bi-stream, its
  // peer identity the remote endpoint id. `tls` does not apply: iroh encrypts a
  // p2p connection already, so it is served as plain HTTP/1.1. `close()` stops both loops through the
  // shared shutdown signal; the endpoint itself stays open for its owner.
  #[cfg(feature = "p2p")]
  if let Some(acceptor) = p2p {
    let loop_hold = pending.standing("server");
    let loop_ctx = ctx.clone();
    let loop_logger = logger.clone();
    let on_conn = move |remote, io: forge::p2p::ConnIo, life| {
      let handler = request_handler(handlers.clone(), loop_logger.clone());
      loop_ctx.spawn(serve_p2p_connection(io, remote, handler, loop_logger.clone(), life));
    };
    let accepting = accept_loop_p2p(acceptor, shared.clone(), on_conn);
    ctx.spawn(async move {
      accepting.await;
      drop(loop_hold);
    });
  }

  Ok(server)
}

/// The `flux:http` module. Exports `serve`, the HTTP server entry point,
/// `createHttpClient`, a `fetch` client with TLS options (`http_client.rs`),
/// and `getHostLimit`/`setHostLimit`, the per-host cap of `fetch`
/// (`host_limit.rs`).
pub struct HttpModule;

impl ModuleDef for HttpModule {
  fn declare<'js>(decl: &Declarations<'js>) -> rquickjs::Result<()> {
    decl.declare("serve")?;
    decl.declare("createHttpClient")?;
    decl.declare("getHostLimit")?;
    decl.declare("setHostLimit")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    use crate::forge_plugins::host_limit::{get_host_limit, set_host_limit};
    // The console prints these by their getters.
    crate::standards_plugins::inspect::define_class::<Server>(ctx, &["port", "host", "url"]);
    crate::standards_plugins::inspect::define_class::<crate::forge_plugins::websocket::ServerWebSocket>(
      ctx,
      &["readyState", "remoteAddress", "data"],
    );
    let serve_fn = Function::new(ctx.clone(), serve_impl)?;
    exports.export("serve", serve_fn)?;
    exports
      .export("createHttpClient", Function::new(ctx.clone(), crate::forge_plugins::http_client::create_http_client)?)?;
    exports.export("getHostLimit", Function::new(ctx.clone(), get_host_limit)?)?;
    exports.export("setHostLimit", Function::new(ctx.clone(), set_host_limit)?)?;
    Ok(())
  }
}

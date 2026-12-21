// The WebSockets Standard's `WebSocket` client. The class is plain JS
// (websocket.js: `WebSocket extends EventTarget`, the argument conversions,
// the events and the handler attributes), a per-engine source
// (plugins/js_source.rs) built here over one native, `connect`, which starts
// a connection and returns its `WebSocketHandle`. The handle is no global.
//
// Marshalling only: the URL steps, connect, handshake, frame loop, send queue
// and writer live in `forge::websocket` (the client half). The connection
// task calls the source's `deliver` function once per event, with the event's
// kind and plain values; JS builds the event and dispatches it.

use std::cell::Cell;
use std::rc::Rc;

use rquickjs::function::IntoArgs;
use rquickjs::{CatchResultExt, Class, Ctx, Exception, Function, IntoJs, JsLifetime, Object, Value};

use crate::forge_plugins::http_client::FetchClient;
use crate::logger::{format_js_error, CtxLogger, Logger};
use crate::pending::PendingOps;
use crate::plugins::js_error::throw_dom_exception;
use crate::plugins::js_source::{self, include_source, JsSource};
use crate::plugins::marshal::{buffer_source_bytes, define_field, usv_string, BufferType, OptArg};
use crate::standards_plugins::blob::{blob_of, new_blob};
use crate::standards_plugins::body::JsArrayBuffer;
use forge::websocket::{
  check_protocols, parse_ws_url, run_client, ClientDispatch, ClientLimits, ClientSocket, ClientWriter, CloseError,
  Kind, CONNECTING,
};

/// Stack frames inside the implementation cite `flux:websocket`.
const SOURCE: JsSource = include_source!("websocket");

/// The `binaryType` values: a binary message as a `Blob`, or as an
/// `ArrayBuffer`.
const BINARY_BLOB: &str = "blob";
const BINARY_ARRAY_BUFFER: &str = "arraybuffer";

/// One connection, as the JS `WebSocket` holds it: the forge socket and what
/// the getters read. Rust state only; the `deliver` function lives in the
/// connection task, not here.
#[derive(rquickjs::class::Trace, JsLifetime)]
#[rquickjs::class(rename = "WebSocketHandle")]
pub(crate) struct WebSocketHandle {
  #[qjs(skip_trace)]
  socket: Rc<ClientSocket>,
  /// `binaryType` is "arraybuffer"; shared with the connection task, which
  /// reads it when a binary message arrives.
  #[qjs(skip_trace)]
  array_buffer: Rc<Cell<bool>>,
  /// The URL, serialized.
  url: String,
  /// The serialization of the URL's origin, a message's `origin`.
  origin: String,
}

#[rquickjs::methods]
impl WebSocketHandle {
  /// Queue a message: a `Blob`, a `BufferSource` (a binary frame; a view of
  /// a `SharedArrayBuffer` and a resizable buffer are a `TypeError`), or
  /// anything else as a `USVString` (a text frame), in that order, as Web
  /// IDL converts the union. Throws an "InvalidStateError" `DOMException`
  /// while CONNECTING.
  pub fn send<'js>(&self, ctx: Ctx<'js>, data: Value<'js>) -> rquickjs::Result<()> {
    enum Message {
      Blob(forge::blob::Blob),
      Bytes(Kind, Vec<u8>),
    }
    let message = if let Some((blob, _)) = blob_of(&ctx, &data)? {
      Message::Blob(blob)
    } else if let Some(bytes) = buffer_source_bytes(&ctx, &data, BufferType::BufferSource, "WebSocket.send")? {
      Message::Bytes(Kind::Binary, bytes)
    } else {
      Message::Bytes(Kind::Text, usv_string(&ctx, data)?.into_bytes())
    };
    if self.socket.state() == CONNECTING {
      return Err(throw_dom_exception(&ctx, "InvalidStateError", "WebSocket.send: the socket is still connecting"));
    }
    match message {
      Message::Blob(blob) => self.socket.send_blob(blob),
      Message::Bytes(kind, bytes) => self.socket.send(kind, bytes),
    }
    Ok(())
  }

  /// Start the closing handshake. `code` is already a Web IDL `unsigned
  /// short`, `reason` a `USVString`; a code the standard refuses is an
  /// "InvalidAccessError", a reason too long a "SyntaxError".
  pub fn close<'js>(&self, ctx: Ctx<'js>, code: OptArg<u16>, reason: OptArg<String>) -> rquickjs::Result<()> {
    let Err(error) = self.socket.close(code.0, reason.0) else {
      return Ok(());
    };
    let name = match error {
      CloseError::Code => "InvalidAccessError",
      CloseError::Reason => "SyntaxError",
    };
    Err(throw_dom_exception(&ctx, name, &format!("WebSocket.close: {error}")))
  }

  #[qjs(get, rename = "readyState")]
  pub fn ready_state(&self) -> u8 {
    self.socket.state()
  }

  /// The subprotocol the server picked: `""` until open, and for none.
  #[qjs(get)]
  pub fn protocol(&self) -> String {
    self.socket.protocol()
  }

  #[qjs(get, rename = "bufferedAmount")]
  pub fn buffered_amount(&self) -> f64 {
    self.socket.buffered_amount() as f64
  }

  #[qjs(get)]
  pub fn url(&self) -> String {
    self.url.clone()
  }

  #[qjs(get)]
  pub fn origin(&self) -> String {
    self.origin.clone()
  }

  #[qjs(get, rename = "binaryType")]
  pub fn binary_type(&self) -> &'static str {
    if self.array_buffer.get() {
      BINARY_ARRAY_BUFFER
    } else {
      BINARY_BLOB
    }
  }

  /// Set from a value websocket.js converted to a string; any value that is
  /// not one of the two is ignored, as Web IDL's enumeration attribute says.
  #[qjs(set, rename = "binaryType")]
  pub fn set_binary_type(&self, value: String) {
    match value.as_str() {
      BINARY_BLOB => self.array_buffer.set(false),
      BINARY_ARRAY_BUFFER => self.array_buffer.set(true),
      _ => {}
    }
  }
}

/// `connect(url, protocols, client, deliver)` for the source: parse `url`,
/// check `protocols` (each a "SyntaxError" when it fails), and start the
/// connection, which calls `deliver(kind, ...)` per event. `client` is
/// undefined or an `HttpClient` whose TLS a `wss://` connection uses.
fn connect<'js>(
  ctx: Ctx<'js>,
  url: String,
  protocols: Vec<String>,
  client: Value<'js>,
  deliver: Function<'js>,
) -> rquickjs::Result<Class<'js, WebSocketHandle>> {
  let (mut target, record) =
    parse_ws_url(&url).map_err(|msg| throw_dom_exception(&ctx, "SyntaxError", &format!("WebSocket: {msg}")))?;
  check_protocols(&protocols).map_err(|msg| throw_dom_exception(&ctx, "SyntaxError", &format!("WebSocket: {msg}")))?;
  target.protocols = protocols;
  let client = match client.is_undefined() {
    true => None,
    false => Some(
      Class::<FetchClient>::from_value(&client)
        .map_err(|_| Exception::throw_type(&ctx, "WebSocket: client must be an HttpClient from createHttpClient"))?,
    ),
  };
  let socket = ClientSocket::new(ClientLimits::default());
  let array_buffer = Rc::new(Cell::new(false));
  let pending = PendingOps::of(&ctx);
  let hold = pending.standing("websocket");
  let logger = ctx.logger();
  let dispatch =
    JsClientDispatch { ctx: ctx.clone(), deliver, array_buffer: array_buffer.clone(), logger: logger.clone() };
  // The writer is its own task, spawned here (spawning is host-specific)
  // with its own standing hold.
  let writer_ctx = ctx.clone();
  let writer_pending = pending.clone();
  let writer_logger = logger.clone();
  let spawn_writer = move |writer: ClientWriter| {
    let hold = writer_pending.standing("websocket");
    writer_ctx.spawn(async move {
      writer.run(&writer_logger).await;
      drop(hold);
    });
  };
  // wss:// verifies the server as the client's fetches do, or without a
  // client as fetch does, against the webpki roots. `Err` is a closed
  // client, reported as a failed handshake is. ws:// takes no config.
  let tls = match (target.tls, client) {
    (false, _) => Ok(None),
    (true, Some(client)) => client.borrow().tls().map(Some).ok_or("WebSocket: the client is closed"),
    (true, None) => Ok(Some(
      forge::tls::client_config(&forge::tls::ClientOptions::default())
        .map_err(|msg| Exception::throw_message(&ctx, &msg))?,
    )),
  };
  // A WebSocket takes no per-host slot of fetch's limits, as in browsers:
  // the connection is its own, outside the fetch clients' pools.
  let task_socket = socket.clone();
  ctx.spawn(async move {
    match tls {
      Ok(tls) => run_client(task_socket, target, tls, &dispatch, spawn_writer, &logger).await,
      Err(msg) => {
        logger.warn(&format!("[flux] websocket connect failed: {msg}"));
        task_socket.fail(&dispatch, msg.to_string())
      }
    }
    drop(hold);
  });
  Class::instance(ctx, WebSocketHandle { socket, array_buffer, url: record.href, origin: record.origin })
}

/// The marshalling `ClientDispatch`: hands each event to the source's
/// `deliver` with plain values. A binary message becomes a `Blob` or an
/// `ArrayBuffer` here, by `binaryType` at the moment it arrives.
struct JsClientDispatch<'js> {
  ctx: Ctx<'js>,
  deliver: Function<'js>,
  array_buffer: Rc<Cell<bool>>,
  logger: Logger,
}

impl<'js> JsClientDispatch<'js> {
  /// Call `deliver` with `args`. The dispatch inside catches every
  /// listener's throw, so a failure here is the engine refusing to run JS
  /// (an interrupt, the memory limit): logged, there is no JS caller.
  fn deliver<A: IntoArgs<'js>>(&self, args: A, what: &str) {
    if let Err(e) = self.deliver.call::<A, ()>(args) {
      self.logger.warn(&format!("[flux] websocket {what} event: {}", format_js_error(&self.ctx, e)));
    }
  }
}

impl<'js> ClientDispatch for JsClientDispatch<'js> {
  fn on_open(&self) {
    self.deliver(("open",), "open");
  }

  fn on_text(&self, text: String) {
    self.deliver(("message", text), "message");
  }

  fn on_binary(&self, bytes: Vec<u8>) {
    let data = match self.array_buffer.get() {
      true => JsArrayBuffer(bytes).into_js(&self.ctx),
      false => new_blob(&self.ctx, forge::blob::Blob::from_bytes(bytes), "").map(Object::into_value),
    };
    match data {
      Ok(data) => self.deliver(("message", data), "message"),
      Err(e) => self.logger.warn(&format!("[flux] websocket message event: {}", format_js_error(&self.ctx, e))),
    }
  }

  fn on_error(&self, message: String) {
    self.deliver(("error", message), "error");
  }

  fn on_close(&self, code: u16, reason: String, was_clean: bool) {
    self.deliver(("close", code, reason, was_clean), "close");
  }
}

/// After the event classes and the Blob: the class is built over both.
pub(crate) fn init_websocket(ctx: &Ctx<'_>) {
  let deps = Object::new(ctx.clone()).expect("websocket deps");
  define_field(&deps, "connect", Function::new(ctx.clone(), connect).expect("websocket connect"))
    .expect("websocket deps connect");
  deps
    .set("events", crate::standards_plugins::event_target::exports(ctx).expect("the event exports"))
    .expect("websocket deps events");
  deps
    .set("webidl", crate::standards_plugins::webidl::exports(ctx).expect("the webidl exports"))
    .expect("websocket deps");
  deps
    .set(
      "DOMException",
      crate::plugins::js_error::dom_exception_constructor(ctx).expect("the DOMException constructor"),
    )
    .expect("websocket deps DOMException");
  let exports = js_source::build(ctx, &SOURCE, (deps,)).catch(ctx).expect("build websocket.js");
  js_source::install_globals(ctx, &exports, &["WebSocket"]).catch(ctx).expect("install WebSocket");
}

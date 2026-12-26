//! `Endpoint` and `P2pStream`: the endpoint half of `flux:p2p` (the `p2p`
//! feature), marshalled over `forge::p2p::Endpoint` and `Stream`.
//!
//! The stream-building paths (`connect`, the `accept` iterator's `next`) keep a
//! hand-rolled `Promised` rather than `with_in_flight`: they must build a JS
//! class, so the future captures `Ctx`. They report errors
//! with `Exception::throw_message` (a clean `Error`, no `IO Error:` prefix), the
//! same clean rejection `with_in_flight`/`JsResult` give the other methods.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::time::Duration;

use rquickjs::class::Trace;
use rquickjs::function::Opt;
use rquickjs::promise::Promised;
use rquickjs::{Class, Ctx, Exception, Function, IntoJs, JsLifetime, Object, Value};

use crate::pending::PendingOps;
use crate::plugins::js_error::JsResult;
use crate::plugins::marshal::{attach_async_iterator, define_field, iter_result, with_in_flight, OptArg};
use crate::plugins::value::Neutral;
use crate::standards_plugins::body::byte_stream_readable;
use crate::standards_plugins::streams::writable_to;
use forge::p2p::{
  decode_hex32, parse_ticket as parse_ticket_core, BindOptions, ConnectOptions, Endpoint, Stream, TicketAddresses,
  TicketOptions,
};

/// What `create` throws for a `firstStreamTimeoutMs` that is not a finite
/// number of milliseconds, 0 or more.
const FIRST_STREAM_TIMEOUT_INVALID: &str = "firstStreamTimeoutMs must be a finite number of milliseconds, 0 or more";

/// What `create` throws for a `firstStreamTimeoutMs` longer than a duration
/// can hold.
const FIRST_STREAM_TIMEOUT_TOO_LARGE: &str = "firstStreamTimeoutMs is too large";

/// What `accept` throws after `Protocol "<protocol>"` for a protocol the
/// endpoint was not created with.
const NOT_A_PROTOCOL: &str = "is not in this endpoint's protocols";

/// What `setRelayUrl` throws for an argument that is neither a string nor
/// `null`.
const SET_RELAY_URL_TAKES_A_URL: &str = "setRelayUrl: takes a relay URL, or null to drop the relay";

/// `next()` of the `accept` async-iterable: a promise resolving to an iterator
/// result object (boxed so the closure has a nameable return type).
type AcceptStep<'js> = Promised<Pin<Box<dyn Future<Output = rquickjs::Result<Object<'js>>> + 'js>>>;

/// The `flux:p2p` `Endpoint`: a thin JS wrapper over the forge endpoint core.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "Endpoint")]
pub struct P2pEndpoint {
  #[qjs(skip_trace)]
  inner: Endpoint,
}

impl P2pEndpoint {
  /// The engine-free forge endpoint, cloned out for native consumers (the
  /// flux:http serve `endpoint` option accepts connections on it).
  #[cfg(feature = "http")]
  pub(crate) fn core(&self) -> Endpoint {
    self.inner.clone()
  }
}

#[rquickjs::methods]
impl P2pEndpoint {
  #[qjs(constructor)]
  pub fn new(ctx: Ctx<'_>) -> rquickjs::Result<P2pEndpoint> {
    Err(Exception::throw_message(&ctx, "use Endpoint.create() to bind a p2p endpoint"))
  }

  /// Bind an endpoint. `opts`: `{ secretKey?, relayUrl?, relayCaCerts?, protocols?, port?, paths?,
  /// firstStreamTimeoutMs? }`.
  /// `secretKey` is 64 hex chars (omit for an ephemeral key); `relayUrl`
  /// selects a self-hosted relay (omit for none of its own: direct paths,
  /// plus the relays `connect` adopts from tickets);
  /// `protocols` lists the protocols this endpoint will `accept`. `port` pins
  /// the UDP bind port (IPv4-only) so the ticket stays stable across restarts;
  /// omit for an ephemeral port. `paths` is `"any"` (the default) or
  /// `"relay"` (no UDP socket; every packet through the relay).
  /// `relayCaCerts` are extra PEM roots for the relays' certificates (a
  /// `relayUrl` with `?pin=` is checked by the pin instead).
  /// `firstStreamTimeoutMs` closes an incoming connection that opens no
  /// stream in time (default 10 s, 0 for no limit). See
  /// `forge::p2p::Endpoint::bind`.
  #[qjs(static)]
  pub fn create<'js>(
    ctx: Ctx<'js>,
    opts: OptArg<Object<'js>>,
  ) -> rquickjs::Result<Promised<impl Future<Output = JsResult<P2pEndpoint>>>> {
    let options = parse_create_opts(&ctx, opts.0)?;
    Ok(with_in_flight(&ctx, "p2p", async move { Endpoint::bind(options).await.map(|inner| P2pEndpoint { inner }) }))
  }

  /// This endpoint's dial address: the string peers pass to `connect`.
  #[qjs(get)]
  pub fn id(&self) -> String {
    self.inner.id()
  }

  /// The secret key as 64 hex chars, for the caller to persist and feed back to
  /// `create` to keep a stable identity across restarts.
  #[qjs(get, rename = "secretKey")]
  pub fn secret_key(&self) -> String {
    self.inner.secret_key_hex()
  }

  /// `ticket(opts?: { relay?, addresses? })`: a self-contained dial token
  /// carrying this endpoint's id, configured relay, and direct addresses, so
  /// a peer can `connect` without relying on discovery. Rejects when the
  /// configured relay is not connected after the wait; `relay: false` writes
  /// no relay (and rejects on a `paths: "relay"` endpoint); `addresses` is
  /// `"auto"` (the default) or `"all"`, any other value throws.
  /// See `forge::p2p::Endpoint::ticket`.
  pub fn ticket<'js>(
    &self,
    ctx: Ctx<'js>,
    opts: OptArg<Object<'js>>,
  ) -> rquickjs::Result<Promised<impl Future<Output = JsResult<String>>>> {
    let mut options = TicketOptions::default();
    if let Some(opts) = opts.0 {
      if let Some(relay) = opts.get::<_, Option<bool>>("relay")? {
        options.relay = relay;
      }
      if let Some(addresses) = opts.get::<_, Option<String>>("addresses")? {
        options.addresses = TicketAddresses::parse(&addresses).map_err(|m| Exception::throw_message(&ctx, &m))?;
      }
    }
    let inner = self.inner.clone();
    Ok(with_in_flight(&ctx, "p2p", async move { inner.ticket(options).await }))
  }

  /// The configured relay's state, `{ url, connected, error? }`, or `null`
  /// without a `relayUrl`. See `forge::p2p::Endpoint::relay_status`.
  #[qjs(rename = "relayStatus")]
  pub fn relay_status(&self) -> Neutral {
    Neutral(self.inner.relay_status().into())
  }

  /// The relays this endpoint knows, `[{ url, pin?, configured, home }]`. See
  /// `forge::p2p::Endpoint::relays`.
  pub fn relays(&self) -> Neutral {
    Neutral(forge::Value::list(self.inner.relays()))
  }

  /// `setRelayUrl(url)`: make `url` the endpoint's relay, or with `null`
  /// drop it, resolving once the switch is made. Anything but a string or
  /// `null` throws. See `forge::p2p::Endpoint::set_relay_url`.
  #[qjs(rename = "setRelayUrl")]
  pub fn set_relay_url<'js>(
    &self,
    ctx: Ctx<'js>,
    url: Opt<Value<'js>>,
  ) -> rquickjs::Result<Promised<impl Future<Output = JsResult<()>>>> {
    let url = match url.0 {
      Some(url) if url.is_null() => None,
      Some(url) if url.is_string() => Some(url.get::<String>()?),
      _ => return Err(Exception::throw_message(&ctx, SET_RELAY_URL_TAKES_A_URL)),
    };
    let inner = self.inner.clone();
    Ok(with_in_flight(&ctx, "p2p", async move { inner.set_relay_url(url).await }))
  }

  /// Dial a peer and open one bidirectional stream over `protocol`. `peer` is
  /// either a `ticket` (preferred: connects directly, no discovery) or a bare
  /// endpoint `id` (needs discovery to resolve the peer's address). A
  /// ticket's relay unknown to this endpoint is adopted for the dial unless
  /// `opts.adoptRelay` is false; see `forge::p2p::Endpoint::connect`.
  pub fn connect<'js>(
    &self,
    ctx: Ctx<'js>,
    peer: String,
    protocol: String,
    opts: OptArg<Object<'js>>,
  ) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Class<'js, P2pStream>>>>> {
    let mut options = ConnectOptions::default();
    if let Some(opts) = opts.0 {
      if let Some(adopt) = opts.get::<_, Option<bool>>("adoptRelay")? {
        options.adopt_relay = adopt;
      }
    }
    let inner = self.inner.clone();
    let hold = PendingOps::of(&ctx).in_flight("p2p connect");
    let ctx2 = ctx.clone();
    Ok(Promised(async move {
      let r = inner.connect(peer, protocol, options).await;
      drop(hold);
      match r {
        Ok(stream) => P2pStream::create(&ctx2, stream),
        Err(msg) => Err(Exception::throw_message(&ctx2, &msg)),
      }
    }))
  }

  /// An async-iterable of incoming streams whose protocol matches `protocol`.
  /// Iterating ends (`done`) when the endpoint is closed. Throws for a
  /// protocol the endpoint was not created with.
  pub fn accept<'js>(&self, ctx: Ctx<'js>, protocol: String) -> rquickjs::Result<Object<'js>> {
    let Some(acceptor) = self.inner.acceptor(protocol.as_bytes()) else {
      return Err(Exception::throw_message(&ctx, &format!("Protocol \"{protocol}\" {NOT_A_PROTOCOL}")));
    };
    let iter = Object::new(ctx.clone())?;

    let next_fn = Function::new(ctx.clone(), move |ctx: Ctx<'js>| -> rquickjs::Result<AcceptStep<'js>> {
      let acceptor = acceptor.clone();
      // A pending accept waits on a peer: standing, like the endpoint.
      let hold = PendingOps::of(&ctx).standing("p2p accept");
      let ctx2 = ctx.clone();
      Ok(Promised(Box::pin(async move {
        let next = acceptor.next().await;
        drop(hold);
        match next {
          Some(stream) => {
            let stream = P2pStream::create(&ctx2, stream)?;
            iter_result(&ctx2, Some(stream.into_js(&ctx2)?))
          }
          None => iter_result(&ctx2, None),
        }
      })))
    })?;
    define_field(&iter, "next", next_fn)?;
    attach_async_iterator(&ctx, &iter)?;
    Ok(iter)
  }

  /// Snapshot of how the connection to `id` is currently carried. Resolves to
  /// `{ path, addresses }`; see `forge::p2p::ConnInfo`. iroh starts on the relay and
  /// upgrades to direct after hole-punching, so poll this to watch it settle.
  #[qjs(rename = "connInfo")]
  pub fn conn_info<'js>(
    &self,
    ctx: Ctx<'js>,
    id: String,
  ) -> rquickjs::Result<Promised<impl Future<Output = JsResult<Neutral>>>> {
    let inner = self.inner.clone();
    Ok(with_in_flight(&ctx, "p2p", async move { inner.conn_info(id).await.map(|c| Neutral(c.into())) }))
  }

  /// Close the endpoint, ending any `accept` iteration.
  pub fn close<'js>(&self, ctx: Ctx<'js>) -> rquickjs::Result<Promised<impl Future<Output = JsResult<()>>>> {
    let inner = self.inner.clone();
    Ok(with_in_flight(&ctx, "p2p", async move {
      inner.close().await;
      Ok::<(), String>(())
    }))
  }
}

/// A single bidirectional p2p stream: a byte duplex as a `readable`/`writable`
/// pair of web streams over the forge `Stream`, plus `close()` and `remoteId`.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "P2pStream")]
pub struct P2pStream {
  #[qjs(skip_trace)]
  inner: Rc<Stream>,
}

impl P2pStream {
  /// The stream under it, for a protocol that takes it (flux:ssh).
  #[cfg(feature = "ssh")]
  pub(crate) fn core(&self) -> Rc<Stream> {
    self.inner.clone()
  }

  /// Build the JS stream object over the forge `Stream`: the class instance
  /// with its `readable` (the recv half, a read waiting on the peer held as
  /// standing) and `writable` (the send half; a write is work in flight) as
  /// own properties. The streams capture only the shared `Rc` of the core.
  fn create<'js>(ctx: &Ctx<'js>, stream: Stream) -> rquickjs::Result<Class<'js, P2pStream>> {
    let inner = Rc::new(stream);
    let pending = PendingOps::of(ctx);
    let readable = byte_stream_readable(ctx, inner.readable(), move || pending.standing("p2p stream read"))?;
    let writable = writable_to(
      ctx,
      "P2pStream.writable",
      "p2p write",
      {
        let stream = inner.clone();
        move |bytes| {
          let stream = stream.clone();
          Box::pin(async move { stream.write(bytes).await })
        }
      },
      {
        let stream = inner.clone();
        move || {
          let stream = stream.clone();
          Box::pin(async move { stream.finish().await })
        }
      },
      {
        let stream = inner.clone();
        move |reason| {
          stream.abort(reason);
          Box::pin(std::future::ready(Ok(())))
        }
      },
    )?;
    let instance = Class::instance(ctx.clone(), P2pStream { inner })?;
    define_field(&instance, "readable", readable)?;
    define_field(&instance, "writable", writable)?;
    Ok(instance)
  }
}

#[rquickjs::methods]
impl P2pStream {
  /// Tear the stream down: a pending read ends, the recv half is released and
  /// the send half finished.
  pub fn close(&self) -> rquickjs::Result<()> {
    self.inner.close();
    Ok(())
  }

  /// The remote peer's endpoint id.
  #[qjs(get, rename = "remoteId")]
  pub fn remote_id(&self) -> String {
    self.inner.remote_id()
  }
}

/// `parseTicket(ticket)` -> `{ id, relayUrl, addresses }`; throws on a ticket
/// that does not parse. See `forge::p2p::parse_ticket`.
pub fn parse_ticket(ctx: Ctx<'_>, ticket: String) -> rquickjs::Result<Neutral> {
  parse_ticket_core(&ticket).map(|t| Neutral(t.into())).map_err(|m| Exception::throw_message(&ctx, &m))
}

/// Parse the `create` options object into the `BindOptions` of
/// `Endpoint::bind`. `opts` may be absent.
fn parse_create_opts<'js>(ctx: &Ctx<'js>, opts: Option<Object<'js>>) -> rquickjs::Result<BindOptions> {
  let Some(opts) = opts else {
    return Ok(BindOptions::default());
  };
  let secret = match opts.get::<_, Option<String>>("secretKey")? {
    Some(s) => Some(decode_hex32(&s).map_err(|m| Exception::throw_message(ctx, &m))?),
    None => None,
  };
  let relay_url = opts.get::<_, Option<String>>("relayUrl")?;
  let alpns =
    opts.get::<_, Option<Vec<String>>>("protocols")?.unwrap_or_default().into_iter().map(String::into_bytes).collect();
  let port = opts.get::<_, Option<u16>>("port")?;
  let relay_only = match opts.get::<_, Option<String>>("paths")?.as_deref() {
    None | Some("any") => false,
    Some("relay") => true,
    Some(other) => {
      return Err(Exception::throw_message(ctx, &format!("paths must be \"any\" or \"relay\", not \"{other}\"")))
    }
  };
  // PEM blobs as `caCerts` of `tls_client_options` (flux:net) reads them;
  // forge parses and validates them at bind.
  let relay_ca_certs = opts
    .get::<_, Option<Vec<String>>>("relayCaCerts")?
    .unwrap_or_default()
    .into_iter()
    .map(String::into_bytes)
    .collect();
  let mut options =
    BindOptions { secret, relay_url, alpns, bind_port: port, relay_only, relay_ca_certs, ..BindOptions::default() };
  let timeout: Value<'js> = opts.get("firstStreamTimeoutMs")?;
  if !timeout.is_undefined() && !timeout.is_null() {
    // 0 is no limit.
    let ms = match timeout.as_number() {
      Some(ms) if ms.is_finite() && ms >= 0.0 => ms,
      Some(ms) => return Err(Exception::throw_message(ctx, &format!("{FIRST_STREAM_TIMEOUT_INVALID}, not {ms}"))),
      None => {
        return Err(Exception::throw_message(
          ctx,
          &format!("{FIRST_STREAM_TIMEOUT_INVALID} ({} given)", timeout.type_name()),
        ))
      }
    };
    options.first_stream_timeout = if ms == 0.0 {
      None
    } else {
      let too_large = |_| Exception::throw_message(ctx, &format!("{FIRST_STREAM_TIMEOUT_TOO_LARGE}, not {ms}"));
      Some(Duration::try_from_secs_f64(ms / 1000.0).map_err(too_large)?)
    };
  }
  Ok(options)
}

//! The `flux:net` module: unprivileged TCP/UDP sockets and interface listing.
//!
//! Marshalling only: decode JS args into the engine-free `forge::net` core, drive
//! its calls, and encode the results back to JS. The socket mechanics live in
//! `forge::net`; this layer adds the JS surface, the `readable`/`writable`
//! stream pair of a `Conn`, the async-iterable `Listener`, and the byte
//! (`Uint8Array`) conversions.
//!
//! Surface:
//! - `probe(host, port, opts?)` -> `"open" | "closed" | "filtered"`. The connect-
//!   scan primitive: `closed` (a refusal) still means the host is up.
//! - `connect(host, port, opts?)` -> `Conn`, a byte duplex as the web shapes
//!   it: `conn.readable` (a `ReadableStream<Uint8Array>`) reads,
//!   `conn.writable` (a `WritableStream`) writes, `writable.close()`
//!   half-closes (end-of-writes, reads continue), `writable.abort(reason)`
//!   tears the connection down with an error, `conn.close()` tears it down
//!   cleanly. `a.readable.pipeTo(b.writable)` is a proxy half.
//! - `listen(port, opts?)` -> `Listener`, an async-iterable of incoming `Conn`s;
//!   `close()` releases the port and ends the iteration.
//! - `connectTls(host, port, opts?)`, `startTls(conn, opts)` and
//!   `listenTls(port, opts)`: the same `Conn` and `Listener` over TLS, with
//!   `conn.alpnProtocol`, `conn.peerKey` and `conn.resumed`. `startTls`
//!   upgrades as the client, or as the server with `isServer: true`.
//! - `generateCertificate(opts)` -> `{ cert, key, pin }`: an ECDSA P-256 key
//!   and its certificate (PEM), self-signed or signed by an `issuer`, and the
//!   key's pin in the `peerKey` form. Synchronous.
//!
//!   These four are behind the `tls` feature; without it they throw and
//!   name it.
//! - `udp(opts?)` -> `Udp`: `send` / `recv` plus the broadcast / multicast knobs
//!   the peer beacon needs; `close()` releases the socket and resolves a pending
//!   `recv` with `null`.
//! - `icmpEcho(host, payload?, opts?)` -> `{ status, rttMs?, payload? }`, a
//!   one-shot unprivileged ping.
//! - `interfaces()` -> the local interfaces (name / mac / flags / addresses), the
//!   no-subprocess replacement for parsing `ip addr` to find the subnet to scan.
//!
//! Names follow flux idioms (factory functions, `timeoutMs`, web streams,
//! `Uint8Array`); the socket-option setters borrow Node/BSD vocabulary
//! (`setBroadcast`, `setMulticastTtl`, ...) where that is the expected term.
//!
//! The `connect` / `listen` / `udp` factories keep a hand-rolled `Promised`
//! rather than `with_in_flight`: they must build a JS class, so the future captures
//! `Ctx`. They reject with `Exception::throw_message` (a clean `Error`, no
//! `IO Error:` prefix), the same clean rejection `with_in_flight` gives the rest.

use std::future::Future;
use std::net::Ipv4Addr;
use std::rc::Rc;
#[cfg(feature = "tls")]
use std::sync::Arc;

use rquickjs::class::Trace;
use rquickjs::module::{Declarations, Exports, ModuleDef};
use rquickjs::promise::Promised;
use rquickjs::{Array, Class, Ctx, Exception, FromJs, Function, IntoJs, JsLifetime, Object, TypedArray, Value};

use crate::pending::PendingOps;
use crate::plugins::js_error::JsResult;
use crate::plugins::marshal::{
  attach_async_iterator, define_element, define_field, iter_result, with_in_flight, with_standing, OptArg,
};
use crate::standards_plugins::body::{byte_stream_readable, chunk_bytes};
use crate::standards_plugins::streams::writable_to;

// ---- free functions ---------------------------------------------------------

/// `probe(host, port, { timeoutMs? })` -> `"open" | "closed" | "filtered"`.
/// Infallible (every failure maps to a string), so a sweep never has to catch.
fn net_probe<'js>(
  ctx: Ctx<'js>,
  host: String,
  port: u16,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = JsResult<String>>>> {
  let timeout_ms = opt_u64(&opts, "timeoutMs", 1000)?;
  Ok(with_in_flight(&ctx, "probe", async move {
    Ok::<String, String>(forge::net::probe(&host, port, timeout_ms).await.as_str().to_string())
  }))
}

/// `connect(host, port, { timeoutMs? })` -> `Promise<Conn>`. Default timeout 10s.
fn net_connect<'js>(
  ctx: Ctx<'js>,
  host: String,
  port: u16,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Class<'js, NetConn>>> + 'js>> {
  let timeout_ms = opt_u64(&opts, "timeoutMs", 10_000)?;
  let hold = PendingOps::of(&ctx).in_flight("connect");
  let ctx2 = ctx.clone();
  Ok(Promised(async move {
    let r = forge::net::connect(&host, port, timeout_ms).await;
    drop(hold);
    match r {
      Ok(conn) => NetConn::create(&ctx2, conn),
      Err(msg) => Err(Exception::throw_message(&ctx2, &msg)),
    }
  }))
}

/// `listen(port, { host? })` -> `Promise<Listener>`. `host` defaults to `0.0.0.0`.
fn net_listen<'js>(
  ctx: Ctx<'js>,
  port: u16,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Class<'js, NetListener>>> + 'js>> {
  let host = opt_string(&opts, "host")?.unwrap_or_else(|| "0.0.0.0".to_string());
  let hold = PendingOps::of(&ctx).in_flight("listen");
  let ctx2 = ctx.clone();
  Ok(Promised(async move {
    let r = forge::net::listen(&host, port).await;
    drop(hold);
    match r {
      Ok(listener) => NetListener::create(&ctx2, listener),
      Err(msg) => Err(Exception::throw_message(&ctx2, &msg)),
    }
  }))
}

/// The default bound of `connectTls` (connect and handshake) and of the
/// `startTls` handshake, as `connect`'s.
#[cfg(feature = "tls")]
const TLS_TIMEOUT_MS: u64 = 10_000;

/// `connectTls(host, port, { timeoutMs?, caCerts?, cert?, key?, pin?, alpn?, resume? })`
/// -> `Promise<Conn>`. `host` is the name verified and sent as SNI.
#[cfg(feature = "tls")]
fn net_connect_tls<'js>(
  ctx: Ctx<'js>,
  host: String,
  port: u16,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Class<'js, NetConn>>> + 'js>> {
  let timeout_ms = opt_u64(&opts, "timeoutMs", TLS_TIMEOUT_MS)?;
  let (config, identity) = tls_client_config(&ctx, "connectTls", &opts)?;
  let name = forge::tls::server_name(&host).map_err(|m| Exception::throw_message(&ctx, &format!("connectTls: {m}")))?;
  let hold = PendingOps::of(&ctx).in_flight("connect");
  let ctx2 = ctx.clone();
  Ok(Promised(async move {
    let r = forge::net::connect_tls(&host, port, timeout_ms, config, name, Some(identity)).await;
    drop(hold);
    match r {
      Ok(conn) => NetConn::create(&ctx2, conn),
      Err(msg) => Err(Exception::throw_message(&ctx2, &msg)),
    }
  }))
}

/// `startTls(conn, { hostname?, timeoutMs?, caCerts?, cert?, key?, pin?, alpn?, resume? })`
/// -> `Promise<Conn>`: upgrade a plain `Conn` as the client. `hostname` is
/// required unless `pin` is given; without it the peer's IP is verified.
/// With `isServer: true`, as the server: the options are `listenTls`'s
/// without `host` (`cert`, `key`, `alpn?`, `caCerts?`, `anyClientCert?`),
/// plus `timeoutMs`.
#[cfg(feature = "tls")]
fn net_start_tls<'js>(
  ctx: Ctx<'js>,
  conn: Class<'js, NetConn>,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Class<'js, NetConn>>> + 'js>> {
  let timeout_ms = opt_u64(&opts, "timeoutMs", TLS_TIMEOUT_MS)?;
  let role = match &opts.0 {
    Some(o) if opt_bool(&opts, "isServer")?.unwrap_or(false) => start_tls_server_role(&ctx, o)?,
    _ => start_tls_client_role(&ctx, &opts)?,
  };
  let inner = conn.borrow().inner.clone();
  let hold = PendingOps::of(&ctx).in_flight("tls handshake");
  let ctx2 = ctx.clone();
  Ok(Promised(async move {
    let r = forge::net::start_tls(&inner, timeout_ms, role).await;
    drop(hold);
    match r {
      Ok(conn) => NetConn::create(&ctx2, conn),
      Err(msg) => Err(Exception::throw_message(&ctx2, &msg)),
    }
  }))
}

/// The client role of `startTls`: the client options and the server name
/// (`hostname`, required without a pin).
#[cfg(feature = "tls")]
fn start_tls_client_role<'js>(ctx: &Ctx<'js>, opts: &OptArg<Object<'js>>) -> rquickjs::Result<forge::net::TlsRole> {
  let throw = |m: String| Exception::throw_message(ctx, &format!("startTls: {m}"));
  let hostname = opt_string(opts, "hostname")?;
  if hostname.is_none() && opt_string(opts, "pin")?.is_none() {
    return Err(throw("hostname is required without a pin".to_string()));
  }
  let server_name = match hostname {
    Some(host) => Some(forge::tls::server_name(&host).map_err(throw)?),
    None => None,
  };
  let (config, identity) = tls_client_config(ctx, "startTls", opts)?;
  Ok(forge::net::TlsRole::Client { config, server_name, identity: Some(identity) })
}

/// The server role of `startTls` (`isServer: true`): the server options of
/// `listenTls`, in a config of its own per call (a server identity serves
/// one listener or a few upgrades, and its sessions are its own). The
/// client-only options throw.
#[cfg(feature = "tls")]
fn start_tls_server_role<'js>(ctx: &Ctx<'js>, opts: &Object<'js>) -> rquickjs::Result<forge::net::TlsRole> {
  let throw = |m: &str| Exception::throw_message(ctx, &format!("startTls: {m}"));
  for client_only in ["hostname", "pin", "resume"] {
    if opts.get::<_, Option<Value>>(client_only)?.is_some() {
      return Err(throw(&format!("{client_only} is a client option, not one with isServer")));
    }
  }
  if opts.get::<_, Option<String>>("cert")?.is_none() || opts.get::<_, Option<String>>("key")?.is_none() {
    return Err(throw("cert and key are required with isServer"));
  }
  let alpn = opts.get::<_, Option<Vec<String>>>("alpn")?.unwrap_or_default();
  let options = tls_server_options(ctx, "startTls", opts, alpn)?;
  let server = forge::tls::server_config(&options).map_err(|m| throw(&m))?;
  Ok(forge::net::TlsRole::Server(server.config))
}

/// `listenTls(port, { cert, key, host?, alpn?, caCerts?, anyClientCert? })`
/// -> `Promise<Listener>`, whose connections arrive with the handshake done.
#[cfg(feature = "tls")]
fn net_listen_tls<'js>(
  ctx: Ctx<'js>,
  port: u16,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Class<'js, NetListener>>> + 'js>> {
  let throw = |m: &str| Exception::throw_message(&ctx, &format!("listenTls: {m}"));
  let host = opt_string(&opts, "host")?.unwrap_or_else(|| "0.0.0.0".to_string());
  let alpn = opt_get::<Vec<String>>(&opts, "alpn")?.unwrap_or_default();
  let options = match &opts.0 {
    Some(o) => tls_server_options(&ctx, "listenTls", o, alpn)?,
    None => return Err(throw("cert and key are required")),
  };
  let server = forge::tls::server_config(&options).map_err(|m| throw(&m))?;
  let hold = PendingOps::of(&ctx).in_flight("listen");
  let ctx2 = ctx.clone();
  Ok(Promised(async move {
    let r = forge::net::listen_tls(&host, port, server).await;
    drop(hold);
    match r {
      Ok(listener) => NetListener::create(&ctx2, listener),
      Err(msg) => Err(Exception::throw_message(&ctx2, &msg)),
    }
  }))
}

/// The TLS server options (`cert`, `key`, `caCerts`, `anyClientCert`) of
/// an options object, accepting `alpn`; a missing `cert` or `key`, or both
/// `caCerts` and `anyClientCert`, throws, prefixed with `api`. `serve` of
/// flux:http reads the same from its `tls` option.
#[cfg(feature = "tls")]
pub(crate) fn tls_server_options<'js>(
  ctx: &Ctx<'js>,
  api: &str,
  opts: &Object<'js>,
  alpn: Vec<String>,
) -> rquickjs::Result<forge::tls::ServerOptions> {
  let throw = |m: &str| Exception::throw_message(ctx, &format!("{api}: {m}"));
  let (Some(cert), Some(key)) = (opts.get::<_, Option<String>>("cert")?, opts.get::<_, Option<String>>("key")?) else {
    return Err(throw("cert and key are required"));
  };
  let ca_certs = opts.get::<_, Option<Vec<String>>>("caCerts")?;
  let client_auth = match (ca_certs, opts.get::<_, Option<bool>>("anyClientCert")?.unwrap_or(false)) {
    (Some(_), true) => return Err(throw("caCerts and anyClientCert exclude each other")),
    (Some(certs), false) => forge::tls::ClientAuth::Chain(certs.into_iter().map(String::into_bytes).collect()),
    (None, true) => forge::tls::ClientAuth::AnyKey,
    (None, false) => forge::tls::ClientAuth::None,
  };
  Ok(forge::tls::ServerOptions { cert: cert.into_bytes(), key: key.into_bytes(), alpn, client_auth })
}

/// What a TLS server keeps from its start and `setCertificate` does not
/// change: the client policy, the ALPN list, a relay's `pinned`.
const KEPT_FROM_START: [&str; 4] = ["caCerts", "anyClientCert", "alpn", "pinned"];

/// The argument of `setCertificate` (of a `listenTls` listener, an HTTPS
/// `serve`, an HTTPS relay): `{ cert, key }`, PEM, as bytes. A
/// `generateCertificate` result passes as it is (its `pin` is not read);
/// an option the server keeps from its start throws, so a call that means
/// to change it does not pass silently.
pub(crate) fn certificate_arg<'js>(ctx: &Ctx<'js>, tls: OptArg<Value<'js>>) -> rquickjs::Result<(Vec<u8>, Vec<u8>)> {
  let throw = |m: &str| Exception::throw_message(ctx, &format!("setCertificate: {m}"));
  let Some(tls) = tls.0.and_then(|v| v.into_object()) else {
    return Err(throw("takes { cert, key }"));
  };
  for kept in KEPT_FROM_START {
    if tls.get::<_, Option<Value<'js>>>(kept)?.is_some() {
      return Err(throw(&format!("{kept} stays as the server started; only cert and key change")));
    }
  }
  let (Some(cert), Some(key)) = (tls.get::<_, Option<String>>("cert")?, tls.get::<_, Option<String>>("key")?) else {
    return Err(throw("cert and key are required"));
  };
  Ok((cert.into_bytes(), key.into_bytes()))
}

/// The app's TLS client configs (`EngineConfig::tls_client_configs`),
/// stored per context, so every `connectTls` and `startTls` of the app
/// shares sessions with the calls of equal options. Isolates share the
/// parent's: the cache travels in `EngineConfig` with the per-host limits.
#[cfg(feature = "tls")]
#[derive(Clone, JsLifetime)]
pub(crate) struct TlsClientConfigs(#[qjs(skip_trace)] pub Arc<forge::tls::ClientConfigs>);

/// The client config of `connectTls` and `startTls` for their options, and
/// the options' identity the new `Conn` records. By `resume`: absent or
/// `true`, the engine's cached config for equal options, so that sessions
/// resume; `false`, a one-off config that neither offers nor stores one; a
/// `Conn`, the cached config once that connection's options identity
/// equals this call's (it throws otherwise).
#[cfg(feature = "tls")]
fn tls_client_config<'js>(
  ctx: &Ctx<'js>,
  api: &str,
  opts: &OptArg<Object<'js>>,
) -> rquickjs::Result<(Arc<forge::tls::ClientConfig>, forge::tls::ClientIdentity)> {
  let throw = |m: &str| Exception::throw_message(ctx, &format!("{api}: {m}"));
  let options = tls_client_options(ctx, api, opts)?;
  let identity = forge::tls::client_identity(&options);
  let resume = match opt_get::<Value>(opts, "resume")? {
    None => true,
    Some(v) => match (v.as_bool(), Class::<NetConn>::from_value(&v)) {
      (Some(resume), _) => resume,
      (None, Ok(conn)) => match conn.borrow().inner.client_identity() {
        Some(theirs) if theirs == identity => true,
        Some(_) => return Err(throw("resume: the connection's TLS options differ")),
        None => return Err(throw("resume: not a TLS client connection")),
      },
      (None, Err(_)) => return Err(throw("resume must be a boolean or a Conn")),
    },
  };
  let config = if resume {
    let configs = ctx.userdata::<TlsClientConfigs>().expect("TLS client configs userdata").0.clone();
    configs.config_for(&options)
  } else {
    forge::tls::client_config_without_resumption(&options)
  };
  Ok((config.map_err(|m| throw(&m))?, identity))
}

/// The TLS client options (`caCerts`, `cert`, `key`, `pin`, `alpn`) of a
/// call's options object; a malformed pin throws, prefixed with `api`.
/// `createHttpClient` of flux:http reads the same.
#[cfg(feature = "tls")]
pub(crate) fn tls_client_options<'js>(
  ctx: &Ctx<'js>,
  api: &str,
  opts: &OptArg<Object<'js>>,
) -> rquickjs::Result<forge::tls::ClientOptions> {
  let pin = match opt_string(opts, "pin")? {
    Some(hex) => Some(forge::tls::parse_pin(&hex).map_err(|m| Exception::throw_message(ctx, &format!("{api}: {m}")))?),
    None => None,
  };
  Ok(forge::tls::ClientOptions {
    ca_certs: opt_get::<Vec<String>>(opts, "caCerts")?
      .unwrap_or_default()
      .into_iter()
      .map(String::into_bytes)
      .collect(),
    cert: opt_string(opts, "cert")?.map(String::into_bytes),
    key: opt_string(opts, "key")?.map(String::into_bytes),
    pin,
    alpn: opt_get::<Vec<String>>(opts, "alpn")?.unwrap_or_default(),
  })
}

/// `generateCertificate({ names, validDays?, isCa?, issuer? })` ->
/// `{ cert, key, pin }`: a fresh ECDSA P-256 key and its certificate, PEM.
/// Synchronous, as `forge::tls::generate_certificate`.
#[cfg(feature = "tls")]
fn net_generate_certificate<'js>(ctx: Ctx<'js>, opts: OptArg<Object<'js>>) -> rquickjs::Result<Object<'js>> {
  let throw = |m: &str| Exception::throw_message(&ctx, &format!("generateCertificate: {m}"));
  let names_error = "names must be an array of strings";
  let Some(names) = opt_get::<Value>(&opts, "names")? else {
    return Err(throw(names_error));
  };
  let Some(names) = names.as_array() else {
    return Err(throw(names_error));
  };
  let mut name_list = Vec::with_capacity(names.len());
  for name in names.iter::<Value>() {
    match name?.as_string() {
      Some(s) => name_list.push(s.to_string()?),
      None => return Err(throw(names_error)),
    }
  }
  let valid_days = match opt_get::<Value>(&opts, "validDays")? {
    None => forge::tls::DEFAULT_CERT_VALID_DAYS,
    Some(v) => match v.as_number() {
      Some(n) if n.fract() == 0.0 && n >= 1.0 && n <= f64::from(u32::MAX) => n as u32,
      _ => return Err(throw("validDays must be a positive integer")),
    },
  };
  let is_ca = match opt_get::<Value>(&opts, "isCa")? {
    None => false,
    Some(v) => v.as_bool().ok_or_else(|| throw("isCa must be a boolean"))?,
  };
  let issuer = match opt_get::<Value>(&opts, "issuer")? {
    None => None,
    Some(v) => {
      let pem_of = |key: &str| -> rquickjs::Result<String> {
        let field = v.as_object().map(|o| o.get::<_, Value>(key)).transpose()?;
        match field.as_ref().and_then(|f| f.as_string()) {
          Some(s) => s.to_string(),
          None => Err(throw("issuer must be { cert, key } with PEM strings")),
        }
      };
      Some((pem_of("cert")?, pem_of("key")?))
    }
  };
  let request = forge::tls::CertificateRequest {
    names: &name_list,
    valid_days,
    is_ca,
    issuer: issuer.as_ref().map(|(cert, key)| (cert.as_bytes(), key.as_bytes())),
  };
  let made = forge::tls::generate_certificate(&request).map_err(|m| throw(&m))?;
  let result = Object::new(ctx.clone())?;
  define_field(&result, "cert", made.cert)?;
  define_field(&result, "key", made.key)?;
  define_field(&result, "pin", made.pin)?;
  Ok(result)
}

/// Without the `tls` feature the TLS functions exist and throw, naming it.
#[cfg(not(feature = "tls"))]
fn no_tls(ctx: Ctx<'_>, api: &str) -> rquickjs::Error {
  Exception::throw_message(&ctx, &format!("{api}: this runtime was built without the \"tls\" feature"))
}

#[cfg(not(feature = "tls"))]
fn net_connect_tls(ctx: Ctx<'_>) -> rquickjs::Result<()> {
  Err(no_tls(ctx, "connectTls"))
}

#[cfg(not(feature = "tls"))]
fn net_start_tls(ctx: Ctx<'_>) -> rquickjs::Result<()> {
  Err(no_tls(ctx, "startTls"))
}

#[cfg(not(feature = "tls"))]
fn net_listen_tls(ctx: Ctx<'_>) -> rquickjs::Result<()> {
  Err(no_tls(ctx, "listenTls"))
}

#[cfg(not(feature = "tls"))]
fn net_generate_certificate(ctx: Ctx<'_>) -> rquickjs::Result<()> {
  Err(no_tls(ctx, "generateCertificate"))
}

/// `udp({ port?, reuse? })` -> `Promise<Udp>`. `port` 0 (default) = OS-assigned;
/// `reuse` sets `SO_REUSEADDR`/`REUSEPORT` so several sockets can share the port.
fn net_udp<'js>(
  ctx: Ctx<'js>,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Class<'js, NetUdp>>> + 'js>> {
  let port = opt_u64(&opts, "port", 0)? as u16;
  let reuse = opt_bool(&opts, "reuse")?.unwrap_or(false);
  let hold = PendingOps::of(&ctx).in_flight("udp bind");
  let ctx2 = ctx.clone();
  Ok(Promised(async move {
    let r = forge::net::udp_bind(port, reuse).await;
    drop(hold);
    match r {
      Ok(udp) => NetUdp::create(&ctx2, udp),
      Err(msg) => Err(Exception::throw_message(&ctx2, &msg)),
    }
  }))
}

/// `icmpEcho(host, payload?, { timeoutMs? })` -> `{ status, rttMs?, payload? }`.
/// Ping once over an unprivileged ICMP socket. Infallible like `probe`: every
/// outcome maps to a status (`"reply"` / `"timeout"` / `"unsupported"`).
fn net_icmp_echo<'js>(
  ctx: Ctx<'js>,
  host: String,
  payload: OptArg<Value<'js>>,
  opts: OptArg<Object<'js>>,
) -> rquickjs::Result<Promised<impl Future<Output = JsResult<IcmpMsg>>>> {
  let bytes = match payload.0 {
    Some(v) => chunk_bytes(&v, "icmpEcho")?,
    None => Vec::new(),
  };
  let timeout_ms = opt_u64(&opts, "timeoutMs", 1000)?;
  Ok(with_in_flight(&ctx, "probe", async move {
    Ok::<IcmpMsg, String>(IcmpMsg(forge::net::icmp_echo(&host, bytes, timeout_ms).await))
  }))
}

/// `interfaces()` -> array of `{ name, mac, up, default, loopback, multicast, addresses }`.
/// Synchronous: `netdev` reads the OS directly and returns quickly.
fn net_interfaces<'js>(ctx: Ctx<'js>) -> rquickjs::Result<Array<'js>> {
  let arr = Array::new(ctx.clone())?;
  for (i, iface) in forge::net::interfaces().into_iter().enumerate() {
    define_element(&arr, i, iface_to_js(&ctx, iface)?)?;
  }
  Ok(arr)
}

// ---- Conn -------------------------------------------------------------------

/// A connected TCP stream: a byte duplex as a `readable`/`writable` pair of web
/// streams over `forge::net::Conn`, plus `close()`, `remoteAddress` and `remotePort`.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "Conn")]
pub struct NetConn {
  #[qjs(skip_trace)]
  inner: Rc<forge::net::Conn>,
}

impl NetConn {
  /// The connection under it, for a protocol that takes it (flux:ssh).
  #[cfg(feature = "ssh")]
  pub(crate) fn core(&self) -> Rc<forge::net::Conn> {
    self.inner.clone()
  }

  /// Build the JS `Conn`: the class instance with its `readable` (the read
  /// half, a read waiting on the peer held as standing) and `writable` (the
  /// write half; a write is work in flight) as own properties, like a child's
  /// `stdout`. The streams capture only the shared `Rc` of the core.
  fn create<'js>(ctx: &Ctx<'js>, conn: forge::net::Conn) -> rquickjs::Result<Class<'js, NetConn>> {
    let inner = Rc::new(conn);
    let pending = PendingOps::of(ctx);
    let readable = byte_stream_readable(ctx, inner.readable(), move || pending.standing("socket read"))?;
    let writable = writable_to(
      ctx,
      "Conn.writable",
      "socket write",
      {
        let conn = inner.clone();
        move |bytes| {
          let conn = conn.clone();
          Box::pin(async move { conn.write(bytes).await })
        }
      },
      {
        let conn = inner.clone();
        move || {
          let conn = conn.clone();
          Box::pin(async move { conn.close_write().await })
        }
      },
      {
        let conn = inner.clone();
        move |reason| {
          conn.abort(reason);
          Box::pin(std::future::ready(Ok(())))
        }
      },
    )?;
    let instance = Class::instance(ctx.clone(), NetConn { inner })?;
    define_field(&instance, "readable", readable)?;
    define_field(&instance, "writable", writable)?;
    Ok(instance)
  }
}

#[rquickjs::methods]
impl NetConn {
  /// Close the connection now: a pending read ends, the peer sees FIN at once.
  pub fn close(&self) -> rquickjs::Result<()> {
    self.inner.close();
    Ok(())
  }

  /// The remote peer's IP, e.g. `192.168.2.37` (an IPv6 without brackets).
  #[qjs(get, rename = "remoteAddress")]
  pub fn remote_address(&self) -> String {
    self.inner.remote_addr().ip().to_string()
  }

  /// The remote peer's port.
  #[qjs(get, rename = "remotePort")]
  pub fn remote_port(&self) -> u16 {
    self.inner.remote_addr().port()
  }

  /// The protocol agreed by ALPN, or `null` (plain TCP, or none agreed).
  #[qjs(get, rename = "alpnProtocol")]
  pub fn alpn_protocol<'js>(&self, ctx: Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    string_or_null(ctx, self.inner.alpn_protocol())
  }

  /// The SHA-256 of the peer's SubjectPublicKeyInfo as lowercase hex, or
  /// `null` (plain TCP, or no peer certificate).
  #[qjs(get, rename = "peerKey")]
  pub fn peer_key<'js>(&self, ctx: Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    string_or_null(ctx, self.inner.peer_key())
  }

  /// Whether the handshake resumed an earlier session; `false` on plain
  /// TCP and after a full handshake.
  #[qjs(get)]
  pub fn resumed(&self) -> bool {
    self.inner.resumed()
  }
}

/// `None` as `null` (an `Option` marshals to `undefined`).
fn string_or_null<'js>(ctx: Ctx<'js>, value: Option<String>) -> rquickjs::Result<Value<'js>> {
  match value {
    Some(s) => s.into_js(&ctx),
    None => Ok(Value::new_null(ctx)),
  }
}

// ---- Listener ---------------------------------------------------------------

/// A bound TCP listener: an async-iterable of incoming `Conn`s
/// (`for await (conn of listener)`). A thin wrapper over `forge::net::Listener`.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "Listener")]
pub struct NetListener {
  #[qjs(skip_trace)]
  inner: Rc<forge::net::Listener>,
}

impl NetListener {
  fn create<'js>(ctx: &Ctx<'js>, listener: forge::net::Listener) -> rquickjs::Result<Class<'js, NetListener>> {
    let instance = Class::instance(ctx.clone(), NetListener { inner: Rc::new(listener) })?;
    attach_async_iterator(ctx, &instance)?;
    Ok(instance)
  }
}

#[rquickjs::methods]
impl NetListener {
  /// Async-iterator step: resolve `{ value: Conn, done: false }` for the next
  /// accepted connection, `{ done: true }` once the listener is closed.
  pub fn next<'js>(
    &self,
    ctx: Ctx<'js>,
  ) -> rquickjs::Result<Promised<impl Future<Output = rquickjs::Result<Object<'js>>>>> {
    let inner = self.inner.clone();
    // A pending accept waits on a peer: standing, like the listener.
    let hold = PendingOps::of(&ctx).standing("accept");
    let ctx2 = ctx.clone();
    Ok(Promised(async move {
      let r = inner.accept().await;
      drop(hold);
      match r {
        Ok(Some(conn)) => {
          let conn = NetConn::create(&ctx2, conn)?;
          iter_result(&ctx2, Some(conn.into_js(&ctx2)?))
        }
        Ok(None) => iter_result(&ctx2, None),
        Err(msg) => Err(Exception::throw_message(&ctx2, &msg)),
      }
    }))
  }

  /// Close the listener: release the port and end the iteration.
  pub fn close(&self) -> rquickjs::Result<()> {
    self.inner.close();
    Ok(())
  }

  /// `setCertificate({ cert, key })`: the certificate a `listenTls`
  /// listener presents from the next handshake on; see
  /// `forge::net::Listener::set_certificate`.
  #[qjs(rename = "setCertificate")]
  pub fn set_certificate<'js>(&self, ctx: Ctx<'js>, tls: OptArg<Value<'js>>) -> rquickjs::Result<()> {
    let (cert, key) = certificate_arg(&ctx, tls)?;
    let set = self.inner.set_certificate(&cert, &key);
    set.map_err(|m| Exception::throw_message(&ctx, &format!("setCertificate: {m}")))
  }

  /// The bound local IP (an IPv6 without brackets); `""` once closed.
  #[qjs(get, rename = "localAddress")]
  pub fn local_address(&self) -> String {
    self.inner.local_addr().map(|a| a.ip().to_string()).unwrap_or_default()
  }

  /// The bound local port (the OS-assigned one when `0` was requested); `0` once closed.
  #[qjs(get, rename = "localPort")]
  pub fn local_port(&self) -> u16 {
    self.inner.local_addr().map_or(0, |a| a.port())
  }
}

// ---- Udp --------------------------------------------------------------------

/// A bound UDP socket with the broadcast / multicast knobs the peer beacon needs.
/// A thin wrapper over `forge::net::Udp`.
#[derive(Trace, JsLifetime)]
#[rquickjs::class(rename = "Udp")]
pub struct NetUdp {
  #[qjs(skip_trace)]
  inner: Rc<forge::net::Udp>,
}

impl NetUdp {
  fn create<'js>(ctx: &Ctx<'js>, udp: forge::net::Udp) -> rquickjs::Result<Class<'js, NetUdp>> {
    Class::instance(ctx.clone(), NetUdp { inner: Rc::new(udp) })
  }
}

#[rquickjs::methods]
impl NetUdp {
  /// Send a datagram (string or Uint8Array) to `host:port` — a multicast group, a
  /// broadcast address, or a unicast peer.
  pub fn send<'js>(
    &self,
    ctx: Ctx<'js>,
    data: Value<'js>,
    host: String,
    port: u16,
  ) -> rquickjs::Result<Promised<impl Future<Output = JsResult<()>>>> {
    let bytes = chunk_bytes(&data, "Udp.send")?;
    let inner = self.inner.clone();
    Ok(with_in_flight(&ctx, "socket write", async move { inner.send(&bytes, &host, port).await.map(|_| ()) }))
  }

  /// Receive one datagram, resolving `{ data: Uint8Array, host, port }`, or
  /// `null` once the socket is closed.
  pub fn recv<'js>(&self, ctx: Ctx<'js>) -> rquickjs::Result<Promised<impl Future<Output = JsResult<RecvMsg>>>> {
    let inner = self.inner.clone();
    Ok(with_standing(&ctx, "socket read", async move { inner.recv().await.map(RecvMsg) }))
  }

  /// Close the socket: release it (and its bound port) and resolve a pending
  /// `recv` with `null`.
  pub fn close(&self) -> rquickjs::Result<()> {
    self.inner.close();
    Ok(())
  }

  /// Allow sending to the broadcast address (`SO_BROADCAST`).
  #[qjs(rename = "setBroadcast")]
  pub fn set_broadcast(&self, ctx: Ctx<'_>, on: bool) -> rquickjs::Result<()> {
    self.inner.set_broadcast(on).map_err(|m| Exception::throw_message(&ctx, &m))
  }

  /// TTL for outgoing multicast (`1` keeps it on the local link).
  #[qjs(rename = "setMulticastTtl")]
  pub fn set_multicast_ttl(&self, ctx: Ctx<'_>, ttl: u32) -> rquickjs::Result<()> {
    self.inner.set_multicast_ttl(ttl).map_err(|m| Exception::throw_message(&ctx, &m))
  }

  /// Whether multicast this socket sends loops back to sockets on this host.
  #[qjs(rename = "setMulticastLoop")]
  pub fn set_multicast_loop(&self, ctx: Ctx<'_>, on: bool) -> rquickjs::Result<()> {
    self.inner.set_multicast_loop(on).map_err(|m| Exception::throw_message(&ctx, &m))
  }

  /// Join multicast `group` on the interface with address `iface` (default
  /// `0.0.0.0`, OS-chosen). Required to receive that group's datagrams.
  #[qjs(rename = "joinMulticast")]
  pub fn join_multicast(&self, ctx: Ctx<'_>, group: String, iface: OptArg<String>) -> rquickjs::Result<()> {
    let (group, iface) = parse_group_iface(&ctx, &group, &iface)?;
    self.inner.join_multicast(group, iface).map_err(|m| Exception::throw_message(&ctx, &m))
  }

  /// Leave a multicast group previously joined with `joinMulticast`.
  #[qjs(rename = "leaveMulticast")]
  pub fn leave_multicast(&self, ctx: Ctx<'_>, group: String, iface: OptArg<String>) -> rquickjs::Result<()> {
    let (group, iface) = parse_group_iface(&ctx, &group, &iface)?;
    self.inner.leave_multicast(group, iface).map_err(|m| Exception::throw_message(&ctx, &m))
  }

  /// The bound local IP (an IPv6 without brackets); `""` once closed.
  #[qjs(get, rename = "localAddress")]
  pub fn local_address(&self) -> String {
    self.inner.local_addr().map(|a| a.ip().to_string()).unwrap_or_default()
  }

  /// The bound local port (the OS-assigned one when `0` was requested); `0` once closed.
  #[qjs(get, rename = "localPort")]
  pub fn local_port(&self) -> u16 {
    self.inner.local_addr().map_or(0, |a| a.port())
  }
}

// ---- result encodings -------------------------------------------------------

/// An `icmpEcho` outcome, encoded to `{ status: "reply", rttMs, payload }` /
/// `{ status: "timeout" }` / `{ status: "unsupported" }`. `pub` for the same
/// `private_interfaces` reason as `RecvMsg`.
pub struct IcmpMsg(forge::net::IcmpEcho);

impl<'js> IntoJs<'js> for IcmpMsg {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let obj = Object::new(ctx.clone())?;
    match self.0 {
      forge::net::IcmpEcho::Reply { payload, rtt_ms } => {
        define_field(&obj, "status", "reply")?;
        define_field(&obj, "rttMs", rtt_ms)?;
        define_field(&obj, "payload", TypedArray::<u8>::new(ctx.clone(), payload)?)?;
      }
      forge::net::IcmpEcho::Timeout => define_field(&obj, "status", "timeout")?,
      forge::net::IcmpEcho::Unsupported => define_field(&obj, "status", "unsupported")?,
    }
    Ok(obj.into_value())
  }
}

/// A received datagram, encoded to `{ data: Uint8Array, host, port }`, or `null`
/// once the socket is closed. `pub` for the same `private_interfaces` reason as
/// `ReadStep`.
pub struct RecvMsg(Option<(Vec<u8>, String, u16)>);

impl<'js> IntoJs<'js> for RecvMsg {
  fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    let Some((data, host, port)) = self.0 else {
      return Ok(Value::new_null(ctx.clone()));
    };
    let obj = Object::new(ctx.clone())?;
    define_field(&obj, "data", TypedArray::<u8>::new(ctx.clone(), data)?)?;
    define_field(&obj, "host", host)?;
    define_field(&obj, "port", port)?;
    Ok(obj.into_value())
  }
}

// ---- module + helpers -------------------------------------------------------

pub struct NetModule;

impl ModuleDef for NetModule {
  fn declare(decl: &Declarations<'_>) -> rquickjs::Result<()> {
    decl.declare("probe")?;
    decl.declare("connect")?;
    decl.declare("listen")?;
    decl.declare("connectTls")?;
    decl.declare("startTls")?;
    decl.declare("listenTls")?;
    decl.declare("generateCertificate")?;
    decl.declare("udp")?;
    decl.declare("icmpEcho")?;
    decl.declare("interfaces")?;
    Ok(())
  }

  fn evaluate<'js>(ctx: &Ctx<'js>, exports: &Exports<'js>) -> rquickjs::Result<()> {
    #[cfg(feature = "tls")]
    {
      let configs =
        ctx.userdata::<crate::engine::EngineConfig>().expect("engine config userdata").tls_client_configs.clone();
      ctx.store_userdata(TlsClientConfigs(configs)).expect("store TLS client configs");
    }
    exports.export("probe", Function::new(ctx.clone(), net_probe)?)?;
    exports.export("connect", Function::new(ctx.clone(), net_connect)?)?;
    exports.export("listen", Function::new(ctx.clone(), net_listen)?)?;
    exports.export("connectTls", Function::new(ctx.clone(), net_connect_tls)?)?;
    exports.export("startTls", Function::new(ctx.clone(), net_start_tls)?)?;
    exports.export("listenTls", Function::new(ctx.clone(), net_listen_tls)?)?;
    exports.export("generateCertificate", Function::new(ctx.clone(), net_generate_certificate)?)?;
    exports.export("udp", Function::new(ctx.clone(), net_udp)?)?;
    exports.export("icmpEcho", Function::new(ctx.clone(), net_icmp_echo)?)?;
    exports.export("interfaces", Function::new(ctx.clone(), net_interfaces)?)?;
    // The console prints these by their getters.
    crate::standards_plugins::inspect::define_class::<NetConn>(
      ctx,
      &["remoteAddress", "remotePort", "alpnProtocol", "peerKey", "resumed"],
    );
    crate::standards_plugins::inspect::define_class::<NetListener>(ctx, &["localAddress", "localPort"]);
    crate::standards_plugins::inspect::define_class::<NetUdp>(ctx, &["localAddress", "localPort"]);
    Ok(())
  }
}

/// Encode a `forge::net::NetInterface` to `{ name, mac, up, default, loopback, multicast,
/// addresses: [{ ip, prefix, family }] }`.
fn iface_to_js<'js>(ctx: &Ctx<'js>, iface: forge::net::NetInterface) -> rquickjs::Result<Object<'js>> {
  let obj = Object::new(ctx.clone())?;
  define_field(&obj, "name", iface.name)?;
  match iface.mac {
    Some(mac) => define_field(&obj, "mac", mac)?,
    None => define_field(&obj, "mac", Value::new_null(ctx.clone()))?,
  }
  define_field(&obj, "up", iface.up)?;
  define_field(&obj, "default", iface.default)?;
  define_field(&obj, "loopback", iface.loopback)?;
  define_field(&obj, "multicast", iface.multicast)?;
  let addresses = Array::new(ctx.clone())?;
  for (i, addr) in iface.addresses.into_iter().enumerate() {
    let entry = Object::new(ctx.clone())?;
    define_field(&entry, "ip", addr.ip)?;
    define_field(&entry, "prefix", addr.prefix)?;
    define_field(&entry, "family", addr.family)?;
    define_element(&addresses, i, entry)?;
  }
  define_field(&obj, "addresses", addresses)?;
  Ok(obj)
}

/// Parse a multicast `group` and optional `iface` IPv4 string into addresses,
/// defaulting `iface` to `0.0.0.0` (OS-chosen). Throws on an unparseable address.
fn parse_group_iface(ctx: &Ctx<'_>, group: &str, iface: &OptArg<String>) -> rquickjs::Result<(Ipv4Addr, Ipv4Addr)> {
  let group = group
    .parse::<Ipv4Addr>()
    .map_err(|_| Exception::throw_message(ctx, &format!("invalid multicast group: {group}")))?;
  let iface = match iface.0.as_deref() {
    Some(s) => {
      s.parse::<Ipv4Addr>().map_err(|_| Exception::throw_message(ctx, &format!("invalid interface address: {s}")))?
    }
    None => Ipv4Addr::UNSPECIFIED,
  };
  Ok((group, iface))
}

/// Read `key` from an optional options object, absent -> `None`.
fn opt_get<'js, V: FromJs<'js>>(opts: &OptArg<Object<'js>>, key: &str) -> rquickjs::Result<Option<V>> {
  match opts.0.as_ref() {
    Some(obj) => obj.get::<_, Option<V>>(key),
    None => Ok(None),
  }
}

fn opt_u64(opts: &OptArg<Object<'_>>, key: &str, default: u64) -> rquickjs::Result<u64> {
  Ok(opt_get::<f64>(opts, key)?.map(|v| v.max(0.0) as u64).unwrap_or(default))
}

fn opt_string(opts: &OptArg<Object<'_>>, key: &str) -> rquickjs::Result<Option<String>> {
  opt_get::<String>(opts, key)
}

fn opt_bool(opts: &OptArg<Object<'_>>, key: &str) -> rquickjs::Result<Option<bool>> {
  opt_get::<bool>(opts, key)
}

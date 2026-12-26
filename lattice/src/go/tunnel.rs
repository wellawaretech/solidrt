// Loopback forwarder for the dev server's p2p tunnel: a dial-by-ticket
// transport for the existing ws://host:port dev protocol. A local TCP listener
// stands in for the server; each accepted connection dials the ticket and
// opens one bi-stream carrying that connection's bytes verbatim (the server
// side pumps them into its own loopback serve port - see
// packages/cli/server/tunnel.ts). The e2e encryption runs endpoint-to-endpoint;
// both loopback hops are same-machine.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::OnceLock;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// The tunnel's ALPN; must match the server (packages/cli/server/tunnel.ts).
const PROTOCOL: &str = "solidrt-dev/0";

/// The running forwarder. Dropping it stops accepting and closes the endpoint;
/// in-flight pumps end when their streams close.
pub struct Tunnel {
  task: tokio::task::JoinHandle<()>,
  endpoint: forge::p2p::Endpoint,
}

impl Drop for Tunnel {
  fn drop(&mut self) {
    self.task.abort();
    let endpoint = self.endpoint.clone();
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
      handle.spawn(async move { endpoint.close().await });
    }
  }
}

/// The client's p2p identity: a private key, as 64 hex chars in
/// <client_dir>/identity/p2p.key, a file only its owner reads
/// (`ore::file_private`). Every tunnel bind takes it, so the dev server sees
/// one stable node id for this client across restarts. A key the file cannot
/// keep (a file of another user, a file system without permissions) is never
/// written where others can read it: it lives for this run only.
pub(crate) struct Identity {
  /// None when the client has no storage.
  file: Option<PathBuf>,
  this_run: OnceLock<[u8; 32]>,
}

impl Identity {
  pub(crate) fn new(file: Option<PathBuf>) -> Identity {
    Identity { file, this_run: OnceLock::new() }
  }

  /// None when there is no key yet (or the file holds none): the bind makes
  /// one, for `keep`.
  pub(crate) fn load(&self) -> Option<[u8; 32]> {
    self.this_run.get().copied().or_else(|| {
      let text = std::fs::read_to_string(self.file.as_ref()?).ok()?;
      decode_hex(text.trim())
    })
  }

  /// Keep a new key in the file, or for this run. `load` finds it from then
  /// on, so the warning comes once.
  pub(crate) fn keep(&self, hex: &str) {
    let written = match &self.file {
      Some(file) => ore::file_private::write(file, hex.as_bytes()).map_err(|e| e.to_string()),
      None => Err("the client has no storage".to_string()),
    };
    let Err(why) = written else { return };
    log::warn!("[sgo] The p2p key is not saved, so this client has a new identity on its next run: {why}");
    if let Some(key) = decode_hex(hex) {
      self.this_run.get_or_init(|| key);
    }
  }
}

/// The identity of this process, over the client's storage.
fn identity() -> &'static Identity {
  static IDENTITY: OnceLock<Identity> = OnceLock::new();
  IDENTITY.get_or_init(|| Identity::new(crate::storage::get().map(|store| store.identity_dir().join("p2p.key"))))
}

pub(crate) fn decode_hex(hex: &str) -> Option<[u8; 32]> {
  if hex.len() != 64 || !hex.is_ascii() {
    return None;
  }
  let mut out = [0u8; 32];
  for (i, byte) in out.iter_mut().enumerate() {
    *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
  }
  Some(out)
}

/// Bind the endpoint and the loopback listener. Returns the address to dial in
/// place of the dev server, plus the forwarder guard.
pub async fn start(ticket: String) -> Result<(SocketAddr, Tunnel), String> {
  // Dial-only: the client never accepts and needs no relay of its own (no
  // endpoint publishes addresses). The ticket carries the server's (its
  // default-route IPv4). An
  // ephemeral bind port is fine here - the dialer is never itself dialed.
  // The secret is the client's stable identity.
  let secret = identity().load();
  let endpoint = forge::p2p::Endpoint::bind(forge::p2p::BindOptions { secret, ..Default::default() }).await?;
  if secret.is_none() {
    identity().keep(&endpoint.secret_key_hex());
  }
  let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| format!("bind loopback: {e}"))?;
  let addr = listener.local_addr().map_err(|e| format!("loopback addr: {e}"))?;
  let task = tokio::spawn(accept_loop(listener, endpoint.clone(), ticket));
  Ok((addr, Tunnel { task, endpoint }))
}

async fn accept_loop(listener: TcpListener, endpoint: forge::p2p::Endpoint, ticket: String) {
  loop {
    let (tcp, _) = match listener.accept().await {
      Ok(conn) => conn,
      Err(e) => {
        log::warn!("[sgo] Tunnel accept failed: {e}");
        return;
      }
    };
    let endpoint = endpoint.clone();
    let ticket = ticket.clone();
    tokio::spawn(async move {
      // One QUIC connection per TCP connection: the server's accept loop takes
      // each incoming connection's first bi-stream. The io handle holds the
      // connection, so it lives exactly as long as the pump.
      match endpoint.connect_io(ticket, PROTOCOL.to_string(), forge::p2p::ConnectOptions::default()).await {
        Ok(io) => pump(tcp, io).await,
        Err(e) => log::warn!("[sgo] Tunnel dial failed: {e}"),
      }
    });
  }
}

/// Copy bytes both ways until each direction reaches end-of-stream, shutting
/// down the opposite write half so closes propagate.
async fn pump(tcp: TcpStream, io: impl AsyncRead + AsyncWrite + Unpin) {
  let (mut recv, mut send) = tokio::io::split(io);
  let (mut tcp_read, mut tcp_write) = tcp.into_split();
  let up = async {
    let _ = tokio::io::copy(&mut tcp_read, &mut send).await;
    let _ = send.shutdown().await;
  };
  let down = async {
    let _ = tokio::io::copy(&mut recv, &mut tcp_write).await;
    let _ = tcp_write.shutdown().await;
  };
  tokio::join!(up, down);
}

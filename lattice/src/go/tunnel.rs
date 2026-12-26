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
/// <client_dir>/identity/p2p.key, a file only its owner reads (a `private`
/// write of `forge::fs`). Every tunnel bind takes it, so the dev server sees
/// one stable node id for this client across restarts. A key the file cannot
/// keep (on a file system without permissions) is never written where others
/// can read it: it lives for this run only.
pub(crate) struct Identity {
  /// None when the client has no storage.
  file: Option<PathBuf>,
  /// The key of this run, once there is one.
  key: OnceLock<[u8; 32]>,
}

impl Identity {
  pub(crate) fn new(file: Option<PathBuf>) -> Identity {
    Identity { file, key: OnceLock::new() }
  }

  /// None when there is no key yet (or the file holds none): the bind makes
  /// one, for `keep`. The first load of a run writes the key back: an
  /// earlier build made the file with the permissions of its folder, and no
  /// file says who reads it in a way that is the same on each platform.
  pub(crate) async fn load(&self) -> Option<[u8; 32]> {
    if let Some(key) = self.key.get() {
      return Some(*key);
    }
    let text = std::fs::read_to_string(self.file.as_ref()?).ok()?;
    let key = decode_hex(text.trim())?;
    if self.key.set(key).is_ok() {
      if let Err(why) = self.write(text.trim()).await {
        log::warn!("[sgo] The file of the p2p key cannot be made private, so others may read the key: {why}");
      }
    }
    self.key.get().copied()
  }

  /// Keep a new key for this run, and in the file for the next ones. `load`
  /// finds it from then on, so the warning comes once.
  pub(crate) async fn keep(&self, hex: &str) {
    let Some(key) = decode_hex(hex) else { return };
    if self.key.set(key).is_err() {
      return;
    }
    if let Err(why) = self.write(hex).await {
      log::warn!("[sgo] The p2p key is not saved, so this client has a new identity on its next run: {why}");
    }
  }

  /// Atomic: a crash in the middle of it does not lose the key.
  async fn write(&self, hex: &str) -> Result<(), String> {
    let file = self.file.as_ref().ok_or("the client has no storage")?;
    let options = forge::fs::WriteOptions { atomic: true, private: true };
    forge::fs::write(&file.to_string_lossy(), hex.as_bytes(), options).await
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
  let secret = identity().load().await;
  let endpoint = forge::p2p::Endpoint::bind(forge::p2p::BindOptions { secret, ..Default::default() }).await?;
  if secret.is_none() {
    identity().keep(&endpoint.secret_key_hex()).await;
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

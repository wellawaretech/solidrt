//! Needs a live `sol server --tunnel`; pass its ticket (skipped otherwise):
//!
//!   SOLIDRT_TUNNEL_TICKET='...' cargo test -p lattice --features go --lib tunnel -- --nocapture

use futures_util::StreamExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::go::tunnel::{decode_hex, Identity};

#[test]
fn forwards_dev_protocol() {
  let Ok(ticket) = std::env::var("SOLIDRT_TUNNEL_TICKET") else {
    println!("SOLIDRT_TUNNEL_TICKET not set; skipping");
    return;
  };
  let rt = tokio::runtime::Runtime::new().expect("runtime");
  rt.block_on(async {
    let (addr, _tunnel) = crate::go::tunnel::start(ticket).await.expect("tunnel start");

    // HTTP through the tunnel: the control API answers on the first read.
    let mut tcp = tokio::net::TcpStream::connect(addr).await.expect("connect loopback");
    tcp.write_all(b"GET /__control__/clients HTTP/1.1\r\nHost: tunnel\r\n\r\n").await.expect("write request");
    let mut buf = vec![0u8; 4096];
    let n = tcp.read(&mut buf).await.expect("read response");
    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
    assert!(head.starts_with("HTTP/1.1 200"), "unexpected response: {head}");

    // WS through the tunnel: upgrade and read the server's welcome push.
    let uri =
      http::Uri::builder().scheme("ws").authority(addr.to_string()).path_and_query("/").build().expect("ws uri");
    let (mut ws, _) = tokio_websockets::ClientBuilder::from_uri(uri).connect().await.expect("ws connect");
    let msg = ws.next().await.expect("ws closed early").expect("ws message");
    let text = msg.as_text().expect("welcome is text").to_string();
    assert!(text.contains("\"welcome\""), "unexpected first message: {text}");
    println!("ok: http 200 + ws welcome through the tunnel ({text})");
  });
}

#[test]
fn decode_hex_roundtrip() {
  let key: [u8; 32] = std::array::from_fn(|i| (i * 7 + 1) as u8);
  let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
  assert_eq!(decode_hex(&hex), Some(key));
  assert_eq!(decode_hex(&hex.to_uppercase()), Some(key));
  // Wrong length, non-hex, non-ASCII: all rejected.
  assert_eq!(decode_hex(&hex[..62]), None);
  assert_eq!(decode_hex(&hex.replace('0', "g")), None);
  assert_eq!(decode_hex(&format!("{}\u{e9}x", &hex[..61])), None);
}

const KEY_HEX: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

/// A folder of this test's own, removed on drop.
struct TempDir(std::path::PathBuf);

impl TempDir {
  fn new(tag: &str) -> TempDir {
    let dir = std::env::temp_dir().join(format!("lattice-tunnel-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the test folder");
    TempDir(dir)
  }
}

impl Drop for TempDir {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

#[tokio::test]
async fn an_identity_is_kept_for_the_next_run() {
  let dir = TempDir::new("kept");
  let file = dir.0.join("p2p.key");
  let first = Identity::new(Some(file.clone()));
  assert_eq!(first.load().await, None);
  first.keep(KEY_HEX).await;
  assert_eq!(first.load().await, decode_hex(KEY_HEX));
  assert_eq!(Identity::new(Some(file)).load().await, decode_hex(KEY_HEX));
}

/// The key is never in a file that is not private: the identity holds for
/// this run, and the next one has none. A folder in the file's place stands
/// for every file that cannot be private.
#[tokio::test]
async fn an_identity_its_file_refuses_lives_for_this_run() {
  let dir = TempDir::new("refused");
  let file = dir.0.join("p2p.key");
  std::fs::create_dir(&file).expect("create the folder");
  let this_run = Identity::new(Some(file.clone()));
  this_run.keep(KEY_HEX).await;
  assert_eq!(this_run.load().await, decode_hex(KEY_HEX));
  assert_eq!(Identity::new(Some(file.clone())).load().await, None);
  assert!(file.is_dir());
  assert_eq!(std::fs::read_dir(&dir.0).expect("list").count(), 1);
}

#[tokio::test]
async fn an_identity_without_storage_lives_for_this_run() {
  let this_run = Identity::new(None);
  assert_eq!(this_run.load().await, None);
  this_run.keep(KEY_HEX).await;
  assert_eq!(this_run.load().await, decode_hex(KEY_HEX));
}

/// The key file of an earlier build has the permissions of its folder; the
/// first load of a run makes it private.
#[tokio::test]
async fn an_identity_others_can_read_is_made_private() {
  let dir = TempDir::new("narrowed");
  let file = dir.0.join("p2p.key");
  std::fs::write(&file, KEY_HEX).expect("write");
  let before = ore::file_id::of(&file);
  assert_eq!(Identity::new(Some(file.clone())).load().await, decode_hex(KEY_HEX));
  assert_eq!(std::fs::read_to_string(&file).expect("read"), KEY_HEX);
  // Who reads it is `forge::fs`'s to test, on each platform: a private
  // write makes a new file.
  assert_ne!(ore::file_id::of(&file), before);
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    const PERMISSION_BITS: u32 = 0o777;
    let mode = std::fs::metadata(&file).expect("meta").permissions().mode();
    assert_eq!(mode & PERMISSION_BITS, 0o600);
  }
}

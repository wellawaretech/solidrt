// The go client's fetch of a pushed version's missing assets from the dev
// server: the bytes by path, an error status named, a body over the
// manifest's size refused, and a server that never answers ended by the
// timeout. A one-connection HTTP/1.1 server on a local port stands in for
// the dev server.

use crate::go::connection::fetch_assets;
use crate::manifest::AssetEntry;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

// Long enough for a local fetch, short enough to keep the timeout test quick.
const TEST_FETCH_TIMEOUT: Duration = Duration::from_secs(2);
// The wait the silent server gives a fetch: past `SILENT_FETCH_TIMEOUT`.
const SILENT_HOLD: Duration = Duration::from_secs(5);
const SILENT_FETCH_TIMEOUT: Duration = Duration::from_millis(200);
// The read buffer for the request head.
const REQUEST_HEAD_BYTES: usize = 4096;
// The end of an HTTP/1.1 head.
const HEAD_END: &[u8] = b"\r\n\r\n";

fn asset(path: &str, size: u64) -> AssetEntry {
  AssetEntry { path: path.to_string(), sha256: String::new(), size }
}

fn runtime() -> tokio::runtime::Runtime {
  tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a test runtime")
}

// Serve one connection with `reply` (a full HTTP/1.1 response) after
// reading the request head; the address to fetch from.
async fn serve_once(reply: Vec<u8>, hold: Duration) -> String {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind a local port");
  let addr = listener.local_addr().expect("the local address").to_string();
  tokio::spawn(async move {
    let Ok((mut socket, _)) = listener.accept().await else { return };
    // The whole request head, so the close after the reply finds nothing
    // unread (an unread byte would turn the close into a reset).
    let mut head = Vec::new();
    let mut chunk = [0u8; REQUEST_HEAD_BYTES];
    while !head.windows(HEAD_END.len()).any(|w| w == HEAD_END) {
      match socket.read(&mut chunk).await {
        Ok(0) | Err(_) => return,
        Ok(n) => head.extend_from_slice(&chunk[..n]),
      }
    }
    tokio::time::sleep(hold).await;
    let _ = socket.write_all(&reply).await;
    let _ = socket.shutdown().await;
  });
  addr
}

fn response(status: &str, body: &[u8]) -> Vec<u8> {
  let mut reply =
    format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).into_bytes();
  reply.extend_from_slice(body);
  reply
}

#[test]
fn an_asset_arrives_under_its_path() {
  runtime().block_on(async {
    let addr = serve_once(response("200 OK", b"pixels"), Duration::ZERO).await;
    let fetched = fetch_assets(&addr, &[asset("assets/a.bin", 6)], TEST_FETCH_TIMEOUT).await.expect("fetched");
    assert_eq!(fetched.get("assets/a.bin").map(Vec::as_slice), Some(&b"pixels"[..]));
  });
}

#[test]
fn an_error_status_fails_the_fetch_with_its_reason() {
  runtime().block_on(async {
    let addr = serve_once(response("404 Not Found", b""), Duration::ZERO).await;
    let error = fetch_assets(&addr, &[asset("assets/gone.bin", 1)], TEST_FETCH_TIMEOUT).await.expect_err("a 404");
    assert_eq!(error, "fetch assets/gone.bin: HTTP 404 Not Found");
  });
}

#[test]
fn a_body_over_the_manifest_size_is_refused() {
  runtime().block_on(async {
    let addr = serve_once(response("200 OK", b"more than four"), Duration::ZERO).await;
    let error = fetch_assets(&addr, &[asset("assets/big.bin", 4)], TEST_FETCH_TIMEOUT).await.expect_err("too large");
    assert_eq!(error, "fetch assets/big.bin: larger than 4 bytes");
  });
}

#[test]
fn a_server_that_never_answers_ends_in_the_timeout() {
  runtime().block_on(async {
    let addr = serve_once(response("200 OK", b"late"), SILENT_HOLD).await;
    let error = fetch_assets(&addr, &[asset("assets/late.bin", 4)], SILENT_FETCH_TIMEOUT).await.expect_err("timed out");
    assert_eq!(error, format!("fetch assets/late.bin: not done in {} ms", SILENT_FETCH_TIMEOUT.as_millis()));
  });
}

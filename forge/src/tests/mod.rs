#[cfg(feature = "audio")]
mod audio;
#[cfg(feature = "barcode")]
mod barcode;
mod blob;
#[cfg(feature = "http")]
mod cache;
mod compression;
mod console;
mod crypto;
#[cfg(all(feature = "video-encode", vpx))]
mod encode;
mod encoding;
#[cfg(feature = "http")]
mod fetch;
mod fs;
mod header;
#[cfg(feature = "http")]
mod http;
mod image;
#[cfg(feature = "intl")]
mod intl;
mod io_runtime;
mod isolate;
#[cfg(feature = "ktx2")]
mod ktx2;
#[cfg(all(feature = "video-encode", vpx))]
mod live;
mod mdns;
mod mime;
#[cfg(feature = "audio")]
mod mixer;
mod multipart;
mod net;
// Accepts routed by protocol, one queue each.
#[cfg(feature = "p2p")]
mod p2p_accept;
// The addresses a p2p ticket carries.
#[cfg(feature = "p2p")]
mod p2p_ticket;
// Peers dial each other through the relay: both halves.
#[cfg(all(feature = "p2p", feature = "p2p-relay"))]
mod p2p_relay;
mod path;
// The platform decoder's portable half over a fake codec.
#[cfg(feature = "video")]
mod platform_codec;
mod process;
mod share;
// Most of its cases feed the reader from the HTTP test server (`source`).
#[cfg(all(feature = "video", feature = "http"))]
mod reader;
#[cfg(all(feature = "video-encode", vpx))]
mod record;
#[cfg(all(feature = "video-encode", vpx))]
mod sink;
// Serves its clips over HTTP to the http producer.
#[cfg(feature = "http")]
mod source;
mod sqlite;
mod status;
mod stream;
mod subprocess;
mod svg;
#[cfg(feature = "video")]
mod texture;
#[cfg(feature = "tls")]
mod tls;
mod trailer;
mod url;
#[cfg(feature = "video")]
mod video;
#[cfg(feature = "video")]
mod video_fixture;
#[cfg(feature = "wasm")]
mod wasm;
#[cfg(feature = "video")]
mod webm;
#[cfg(all(feature = "video-encode", vpx))]
mod webm_writer;
#[cfg(feature = "http")]
mod websocket;
mod wire;
#[cfg(feature = "video")]
mod worker;
mod workers;

/// A fresh directory for one test, named for it and the process, removed
/// with everything in it when dropped.
pub(crate) struct TempDir(std::path::PathBuf);

impl TempDir {
  pub(crate) fn new(tag: &str) -> TempDir {
    let dir = std::env::temp_dir().join(format!("forge-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the test directory");
    TempDir(dir)
  }
}

impl std::ops::Deref for TempDir {
  type Target = std::path::Path;
  fn deref(&self) -> &std::path::Path {
    &self.0
  }
}

impl Drop for TempDir {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

/// The processes a test started, killed on every outcome: its own
/// children, killed and waited for, and the processes below them by pid
/// and start time (never a later process given the same pid).
#[derive(Default)]
pub(crate) struct Below {
  pub(crate) children: Vec<std::process::Child>,
  pub(crate) procs: Vec<(u32, u64)>,
}

impl Drop for Below {
  fn drop(&mut self) {
    for (pid, started_at) in &self.procs {
      crate::process::kill(*pid, Some(*started_at), crate::process::sigkill());
    }
    for child in &mut self.children {
      let _ = child.kill();
      let _ = child.wait();
    }
  }
}

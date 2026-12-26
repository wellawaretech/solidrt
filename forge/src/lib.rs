//! Capability cores for a headless process.
//!
//! `forge` holds the portable capabilities, the same code on every
//! platform: the HTTP server core, the engine-free halves of sqlite/p2p/
//! subprocess/fetch/fs/path/process/events/websocket, the bytes behind a
//! `Blob` with the MIME and multipart formats, the web standards' rules
//! that need no engine (the HTTP header list, methods and statuses in
//! `header` and `status`, the URL and the `URLSearchParams` list in
//! `url`, text encoding, the console's counters and text layout), the random source
//! (`random`), the Web Crypto operations over AWS-LC (`crypto`: digest,
//! random values and UUIDs, ECDSA P-256 and P-384 and HMAC keys), the SSH
//! client (`ssh`), the decoders, the
//! audio mixer (which opens ore's playback device), barcode decoding, the
//! shared byte-stream primitive, and the logging sink. What reaches the OS
//! or SDL (anything per platform, any `cfg(target_os)`) is ore's, the OS
//! layer; forge calls ore where a capability touches the OS (the content
//! providers behind `fs` are `ore::content`, the terminal `process::exit`
//! puts back out of raw mode is `ore::tty`, the platform's video decoders
//! and encoders behind `video` are `ore::video_codec`, its video plane
//! `ore::video_plane` and its release clock `ore::time::monotonic_ns`).
//! forge holds no OS code: the conditionals it keeps are the named
//! exceptions of okf/design/platform-layering.md (a dependency's
//! workaround, a crate's own gate, path syntax, an ABI check, and the
//! build facts `vpx` and `wasm_native`), and new OS code does not land
//! here. See CLAUDE.md, Projects, and okf/design/platform-layering.md. Code here
//! names no `rquickjs` / `'js` types; a pure-Rust host could use it
//! directly. The scripting host (flux) depends on this crate and supplies
//! all the marshalling.

// The baked locale data of `intl` names `alloc::`.
#[cfg(feature = "intl")]
extern crate alloc;

#[cfg(feature = "audio")]
pub mod audio;
#[cfg(feature = "barcode")]
pub mod barcode;
pub mod blob;
#[cfg(feature = "http")]
pub mod cache;
pub mod compression;
pub mod console;
pub mod crypto;
pub mod encoding;
pub mod events;
#[cfg(feature = "http")]
pub mod fetch;
pub mod fs;
pub mod header;
#[cfg(feature = "http")]
pub mod http;
pub mod image;
#[cfg(feature = "intl")]
pub mod intl;
mod io_runtime;
pub mod isolate;
#[cfg(feature = "ktx2")]
pub mod ktx2;
pub mod logger;
pub mod mdns;
pub mod mime;
pub mod multipart;
pub mod net;
#[cfg(any(feature = "p2p", feature = "p2p-relay"))]
pub mod p2p;
pub mod path;
pub mod process;
pub mod random;
pub mod seek;
pub mod share;
pub mod source;
pub mod sqlite;
#[cfg(feature = "ssh")]
pub mod ssh;
pub mod status;
pub mod stream;
pub mod subprocess;
pub mod svg;
#[cfg(feature = "tls")]
pub mod tls;
pub mod trailer;
pub mod url;
pub mod value;
#[cfg(feature = "video")]
pub mod video;
#[cfg(feature = "wasm")]
pub mod wasm;
#[cfg(feature = "http")]
pub mod websocket;
mod wire;
pub mod workers;

#[cfg(test)]
mod tests;

pub use seek::{SeekableRead, SeekableReader};
pub use value::{Elem, Value};

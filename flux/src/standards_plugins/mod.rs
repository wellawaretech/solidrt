// Web-standard JS APIs (WHATWG / web platform): console, fetch, the Fetch
// types (Headers / Request / Response / Body), Blob / File / FormData,
// TextEncoder/Decoder, the
// streams (ReadableStream / WritableStream / TransformStream, the text
// streams and the compression streams), URL / URLSearchParams, timers, the
// WebSocket client, Event / EventTarget and the event classes with
// `reportError` and the global object as a target,
// AbortController/AbortSignal, navigator (its languages and share), and
// crypto with Crypto / SubtleCrypto / CryptoKey (Web Crypto), and, behind
// the `intl` feature, ECMA-402's Intl (en-US: getCanonicalLocales and
// DateTimeFormat; intl.js and intl_datetime.js, not built on webidl.js:
// ECMAScript built-ins, not Web IDL interfaces).
// Installed as globals. The surfaces that are short in JS are per-engine
// sources (plugins/js_source.rs) beside their Rust file, each built over
// webidl.js (Web IDL's binding: the shaping of an interface, the brand
// check and the argument conversions): streams.js,
// url.js, event_target.js, abort.js, blob.js, websocket.js, crypto.js,
// console.js over
// inspect.js (the value printer the console, flux:test and the uncaught-value
// log share), and microtask.js. The Fetch types are reused by the `flux:http` server in
// the sibling `modules` layer.

pub mod abort;
pub mod blob;
pub mod body;
// Web standard by surface (see the placement rule in flux/CLAUDE.md),
// ore-backed, and gui-gated: the clipboard needs the windowing platform's
// video subsystem, so it is installed from `gui::install`.
#[cfg(feature = "gui")]
pub mod clipboard;
pub mod compression;
pub mod console;
pub mod crypto;
pub mod event_target;
#[cfg(feature = "http")]
pub mod fetch;
pub mod headers;
pub mod http;
pub mod inspect;
// The intrinsics the standards sources call, captured at context setup.
pub mod intrinsics;
// ECMA-402's Intl (en-US: getCanonicalLocales and DateTimeFormat),
// forge-backed and feature-gated: without `intl` there is no Intl global.
// The toLocale* methods are the engine's either way.
#[cfg(feature = "intl")]
pub mod intl;
pub mod navigator;
pub mod random;
pub mod request;
pub mod response;
pub mod share;
pub mod streams;
pub mod text;
pub mod time;
pub mod url;
pub mod webidl;
#[cfg(feature = "http")]
pub mod websocket;

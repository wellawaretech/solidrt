---
title: Add Blob, File and FormData, as fetch bodies and as body readers
description: flux has no Blob, File or FormData, so an HTTP client library that classifies a body with instanceof FormData throws a ReferenceError on every request, a multipart upload cannot be written, and Response has no blob() or formData(); add the three classes over bytes the runtime holds, accept them as fetch bodies, and read them back.
created: 2026-12-20
completed: 2026-12-21
---

# Add Blob, File and FormData, as fetch bodies and as body readers

## Symptom

Probed on the flux binary (2026-12-20): `typeof FormData`, `typeof Blob`
and `typeof File` are `"undefined"`, and `Response.prototype.blob` and
`formData` do not exist (`standards_plugins/response.rs`,
`standards_plugins/request.rs` have `text`, `bytes`, `arrayBuffer` and
`json` only).

A common HTTP client library classifies each request body with
`body instanceof FormData`. On flux that expression throws
`ReferenceError: FormData is not defined`, so a plain JSON `POST` fails
although no form is involved. A file upload (a picked image, a multipart
form) has no standard way to be written at all. The workaround an app
writes, a stand-in `FormData` class, passes the `instanceof` check but
cannot be sent, because `fetch` does not know it.

## Prior art

Standards: the File API (Blob, File), the XMLHttpRequest standard
(FormData), the Fetch standard ("extract a body", the body mixin's
`blob()` and `formData()`), the HTML standard's multipart/form-data
encoding algorithm, RFC 7578, the MIME Sniffing standard ("parse a MIME
type"), the File System standard (`FileSystemFileHandle.getFile()`), the
Clipboard API (`ClipboardItem` over Blobs).

Implementations (their shape as the planner knows it; their sources were
not read again for this plan):

- Deno: `Blob`, `File` and `FormData` are JS classes; the bytes are parts
  in a Rust blob store, and a slice is a view on a part, not a copy.
  `FormData` as a body is encoded into blob parts. The multipart parser is
  Deno's own.
- Node and undici: `Blob` is a JS class over a native handle;
  `fs.openAsBlob(path)` resolves to a Blob backed by the file, and a read
  after the file changed rejects with a `NotReadableError`. undici encodes
  a `FormData` body into parts of known length and parses multipart with
  its own parser.
- Bun: `Bun.file(path)` is a Blob backed by the file, read on demand;
  `new Response(Bun.file(path))` streams it and `Bun.write(dest, blob)`
  copies file to file.
- Browsers: a `File` from a picker is a snapshot (name, size, time are
  sync); a read fails with `NotReadableError` when the file changed.

The shape they share, which this plan takes: JS classes over bytes the
runtime holds as immutable parts; `slice` and a `File` wrapper share the
parts; a file-backed part is a range of a file, read at use, with a
snapshot check; a `FormData` body is encoded to a Blob of known length;
the multipart code is the runtime's own.

## Decisions

Each one: what the plan takes, what it rejects, and why.

1. **Classes in JS over a native handle.** `Blob`, `File` and `FormData`
   are JS classes in one source (`standards_plugins/blob.js`, a
   per-engine source loaded through `plugins/js_source.rs`, which
   [event-target](event-target.md) decision 2 specifies and the wave's
   base commit lands). A Blob holds an opaque native `BlobHandle` behind
   a module-private brand. What Rust calls later (the brand checks, the
   constructors for native values) is the source's `internals`, the
   shape that decision gives; this plan's earlier "hooks object" is
   that. The three classes print their state on the console by the
   wave's one rule (flux-standards-fidelity decision 5): `Blob { size,
   type }`, `File { name, lastModified, size, type }`, `FormData` with
   its entries. Rejected: three rquickjs
   classes. rquickjs 0.15 class constructors do not use `new.target` (no
   use of it in rquickjs-core's class code), so `class X extends Blob` in
   an app and `File extends Blob` with shared prototype methods do not
   work on native classes; iteration, brand checks and `toStringTag` are a
   few lines in JS.
2. **The bytes live in forge.** New `forge::blob::Blob`: an immutable,
   cheap-to-clone list of parts, each a `bytes::Bytes` slice or a file
   range (path, offset, length, the size and mtime seen at the snapshot).
   `slice` and concatenation share parts and copy nothing. Same code on
   every platform, so forge; the file part reads through `forge::fs`, so
   packed assets and Android `content://` documents work. Rejected: bytes
   in a JS `ArrayBuffer` (a copy on every crossing, no file backing).
3. **A File from flux:fs is `FluxFile.blob(options?)`**, resolving to a
   `File` (name = the handle's `name`, `lastModified` = its mtime, `type`
   = `options.type`, else ""). It is async because it takes the snapshot
   (one `stat`). A FluxFile is a location (the web's
   `FileSystemFileHandle`); a File is a snapshot of bytes. `blob` is the
   name the body readers already use beside `text`, `bytes` and
   `arrayBuffer`, which FluxFile already has with matching names.
   Rejected: FluxFile is itself a Blob (Bun's shape): `Blob.size` is sync,
   so it needs a blocking stat on the JS thread, and on Android a
   provider query; and a location can be missing or written, a Blob
   cannot. Rejected: a MIME type guessed from the file extension (no
   guessing; the app gives `type`).
4. **A changed file fails the read.** A read of a file part whose size or
   mtime differs from the snapshot rejects with a "NotReadableError"
   `DOMException` (File API, Node, browsers), built by
   `js_error::dom_exception`, which event-target Part A adds and which
   is on `main` before this item starts. Where the platform gives
   no mtime, only the size is compared; a short read is the same error.
5. **Blob to file without a copy through JS.** `FluxFile.write` and
   `append` take `string | Uint8Array | Blob`; a Blob is streamed part by
   part in Rust (`forge::fs`), with `atomic` as today.
6. **Two arms on the one body extraction function.** `extract_body` in
   `standards_plugins/body.rs` (the Fetch standard's "extract a body":
   the source and the default `Content-Type`) and the `Body` type are
   made by flux-standards-fidelity, the item before this one in the
   lane, with the string, `BufferSource`, stream and `URLSearchParams`
   arms (settled in the overlap review). This item adds exactly two
   arms, Blob (type = its `type` when not empty) and FormData
   (`multipart/form-data; boundary=...`), and one more state of `Body`,
   Blob-backed. It writes no extractor, no `Extracted` type and no
   default-type rule of its own.
7. **A FormData body is a Blob.** The encoder returns a `forge::blob::Blob`
   (boundary lines and text values as byte parts, each file's parts
   shared), so the length is known and a file-backed File is read from
   disk only while it is sent.
8. **Blob bodies are sent with a Content-Length, streamed.** `fetch` sends
   a Blob-backed body through `reqwest::Body::wrap` over a body with an
   exact size hint; `flux:http` answers with a new `Reply::sized`. Many
   servers refuse a chunked upload. Rejected: flatten the Blob to one
   buffer (a copy, and the whole file in memory).
9. **Our own multipart encoder and parser, no new dependency.** A new
   `forge::multipart` module. The encoder has no crate candidate at all
   (`multer` parses only; reqwest's `multipart` feature encodes only its
   own `Form`, and `new Response(formData)` needs the bytes without
   reqwest). For the parser, `multer` (rwf2/multer) is the candidate; its
   newest release on crates.io is the pre-release 4.0.0-rc.1 (checked
   2026-12-20), it brings the `mime` crate, and it parses a stream chunk
   by chunk into copies, where `formData()` must hold the whole body
   anyway. Our parser works on one `Bytes` buffer and hands each file
   part out as a slice of it (no copy), under hard bounds, with encoder
   and parser tested against each other. Deno and undici made the same
   choice. `fastrand`, an optional forge dependency today, becomes a
   plain one for the boundary (no new crate edge).
10. **`formData()` bounds: the readers' option, plus a part count.**
    flux-standards-fidelity (decision 22) gives every whole-body reader
    `options?: { maxBytes?: number }` with the default
    `forge::stream::BODY_READ_MAX_BYTES` (64 MiB) and one parser,
    `body::read_limits`. `blob()` takes it as the others do. `formData()`
    takes `{ maxBytes?, maxParts? }`: this item adds `max_parts` to
    `ReadLimits` and to that parser, with the named default
    `forge::multipart::FORM_DATA_MAX_PARTS` = 1000. Same vocabulary (a
    positive integer or `Infinity`, a TypeError for anything else), same
    failure (a TypeError that names the limit and its value, the read
    stopped and the source cancelled at the cap). There is no byte
    constant for forms: one cap for every reader. The header block of
    one part has a private ceiling (`PART_HEADER_MAX_BYTES`, 16 KiB).
    Both encodings (multipart and urlencoded) use the same two limits.
    Rejected: an app-wide setter in `flux:http` (as `setHostLimit`): the
    module is absent without the `http` feature while `Response` is
    not, and a per-read bound does not need global state; a
    `FORM_DATA_MAX_BYTES` of its own (the first draft: two constants
    for one bound).
11. **Text is decoded as the standards say.** `Blob.text()` and the
    multipart parser use "UTF-8 decode" (invalid bytes become U+FFFD, a
    leading BOM is dropped where the standard says so), through
    `forge::encoding::utf8_decode`, which flux-standards-fidelity adds
    and already uses for `Request.text()`, `Response.text()` and
    `json()`. This item writes no decode helper.
12. **`URL.createObjectURL` is out.** On the web it hands a Blob to an API
    that takes only a URL (an element's `src`, a worker). flux has no such
    API: images take bytes, media takes a FluxFile, and a Blob is a
    `fetch` body directly. A blob URL store is a process-wide registry
    that keeps every Blob alive until `revokeObjectURL`. url-global
    declares `URL` without `createObjectURL` and `revokeObjectURL`, and
    lists both as left out.
13. **`ClipboardItem` moves to Blobs.** The constructor takes
    `Record<string, Blob | string | Promise<Blob | string>>` and
    `getType()` resolves to a `Blob` of that type, as the Clipboard API
    says. `Uint8Array` values are no longer accepted (one way to say a
    thing, no backwards compatibility). The deviation was there only
    because flux had no Blob.
14. **`navigator.share` keeps `FluxFile[]`.** The share sheet hands over a
    location in app storage; a File can hold bytes with no location, and
    writing them to a temporary file is a hidden policy. The comment in
    `share.d.ts` ("flux has no File") is replaced by this reason.
15. **`flux:http` handlers get `formData()` and `blob()` for free**: the
    server's request is the same `Request` class (`request_from_parts`).
    No server-side API of its own.

Left out, each documented in `packages/flux-types/standards/file.d.ts`:

- `new FormData(form, submitter)`: there are no form elements; any
  argument but `undefined` throws a TypeError.
- `BlobPropertyBag.endings: "native"` throws a TypeError ("transparent" is
  accepted). The platform's line ending is an OS fact, and no app asked a
  runtime to rewrite its bytes.
- `File.webkitRelativePath`; `FileReader`, `FileList` (legacy readers; the
  promise methods replace them).
- `Blob.stream()` is a default `ReadableStream`, not a byte stream with
  BYOB, as `streams.js` has none.
- A Blob as a media source (`video.open`, audio streams): those take a
  FluxFile, which is where a File from disk came from.
- A Blob over the isolate link or in `structuredClone`: it belongs to
  [structured-clone](../backlog/structured-clone.md), which lists the
  cloneable types.

Not left out, and not this item's: `WebSocket.send(blob)` and
`binaryType = "blob"` are event-target Part B, which starts after this
lane is merged and uses `blob_of` and `new_blob` from step 5. The size
cap on `blob()`, `bytes()`, `text()` and the other readers of a network
body, which this plan found missing, is flux-standards-fidelity
decision 22; nothing is added to
[bound-external-input](../backlog/bound-external-input.md).

## Work
## Work

Placement: byte storage, file ranges and the multipart and MIME code are
the same on every platform (forge); the JS surface is a web standard
(`standards_plugins/`); `FluxFile.blob` marshals a forge core
(`forge_plugins/file.rs`). No `cfg(target_os)` anywhere.

1. `forge/src/blob.rs` (new, no feature gate).
   - `pub struct Blob` (Clone), `enum Part { Bytes(Bytes), File(FileRange) }`,
     `pub struct FileRange { path, offset: u64, len: u64, size: u64, mtime_ms: Option<i64> }`.
   - `Blob::from_bytes(impl Into<Bytes>) -> Blob`,
     `Blob::concat(impl IntoIterator<Item = Blob>) -> Blob`,
     `Blob::size(&self) -> u64`,
     `Blob::slice(&self, start: u64, end: u64) -> Blob`,
     `async Blob::from_file(path: &str) -> Result<(Blob, fs::StatInfo), String>`,
     `async Blob::read(&self) -> Result<Vec<u8>, BlobError>`,
     `Blob::stream(&self) -> ByteStream` (chunks of
     `BLOB_STREAM_CHUNK_BYTES`, one open per file part, not per chunk),
     `Blob::as_single_bytes(&self) -> Option<Bytes>` (the no-copy path for
     a one-part memory Blob).
   - `pub enum BlobError { NotReadable(String), Io(String) }`.
   - `forge/src/fs.rs`: `pub fn open_range(path, offset, len) -> Result<SeekableReader, String>`
     if `open_seekable` plus a seek does not already give it, and
     `pub async fn write_stream(path: &str, stream: ByteStream, atomic: bool) -> Result<(), String>`,
     `pub async fn append_stream(path: &str, stream: ByteStream) -> Result<(), String>`.
2. `forge/src/mime.rs` (new): `pub struct Mime { essence: String, params: Vec<(String, String)> }`,
   `pub fn parse(value: &str) -> Option<Mime>` (the MIME Sniffing
   algorithm), `Mime::param(&self, name) -> Option<&str>`,
   `pub fn normalize_blob_type(value: &str) -> String` (the File API rule:
   lowercase, "" when a character is outside U+0020 to U+007E).
3. `forge/src/multipart.rs` (new).
   - `pub enum Entry { Text { name: String, value: String }, File { name: String, filename: String, content_type: String, blob: Blob } }`.
   - `pub fn boundary() -> String`,
     `pub fn encode(boundary: &str, entries: &[Entry]) -> Blob` (the HTML
     standard's escaping of names and file names, CRLF normalization of
     text values).
   - `pub const FORM_DATA_MAX_PARTS: usize`;
     `pub fn parse(body: Bytes, boundary: &str, max_parts: Option<usize>) -> Result<Vec<Entry>, ParseError>`.
     The byte cap is applied while the body is drained (fidelity's
     `read_all`), before the parser sees it. No urlencoded parser here:
     the urlencoded branch of `formData()` calls
     `forge::url::parse_query` (url-global), the one query parser, and
     applies `max_parts` to the pairs it returns.
   - `ParseError` names the limit and its value for the part bound. No
     panic on any input: every index is checked.
4. `forge/src/fetch.rs`: `RequestBody::sized(stream: ByteStream, len: u64) -> RequestBody`
   over a private `http_body::Body` with an exact size hint
   (`reqwest::Body::wrap`, present in reqwest 0.12.28).
   `forge/src/http.rs`:
   `Reply::sized(status: u16, headers: &[(String, String)], body: ByteStream, len: u64) -> Reply`;
   a body error ends the stream and logs a warning.
5. `flux/src/standards_plugins/blob.js` and `blob.rs` (new).
   - `blob.rs`: the `BlobHandle` class (not a global: `forge::blob::Blob`
     plus the normalized type) with `size`, `type`, `slice`, `concat`,
     `bytes`, `arrayBuffer`, `text`, `stream` (through
     `byte_stream_readable`); `init_blob(ctx)` builds `blob.js` through
     `js_source::build`, installs `Blob`, `File`, `FormData` with
     `install_globals`, and keeps its `internals` in the context's
     userdata (`BlobInternals`).
   - Rust helpers for the other plugins:
     `blob_of(ctx, &Value) -> rquickjs::Result<Option<(forge::blob::Blob, String)>>`,
     `new_blob(ctx, Blob, content_type: &str) -> rquickjs::Result<Object>`,
     `new_file(ctx, Blob, name: &str, content_type: &str, last_modified_ms: f64) -> rquickjs::Result<Object>`,
     `form_data_entries(ctx, &Value) -> rquickjs::Result<Option<Vec<forge::multipart::Entry>>>`,
     `new_form_data(ctx, Vec<Entry>) -> rquickjs::Result<Object>`.
   - `blob.js`: `Blob(parts?, options?)` (parts: ArrayBuffer, views, Blob,
     strings; anything else is stringified, as the standard says),
     `size`, `type`, `slice(start?, end?, contentType?)`, `arrayBuffer`,
     `bytes`, `text`, `stream`; `File(bits, name, options?)` with `name`,
     `lastModified`; `FormData()` with `append`, `delete`, `get`,
     `getAll`, `has`, `set`, `entries`, `keys`, `values`, `forEach`,
     `Symbol.iterator`, the standard's entry rules (a Blob that is not a
     File becomes a File named "blob"; a given filename makes a new File
     over the same parts).
   - `plugins/mod.rs`: `init_blob` after `init_streams`, before
     `init_request`.
6. `standards_plugins/body.rs`, `request.rs`, `response.rs`, `fetch.rs`,
   on the shapes flux-standards-fidelity leaves (`Body`, `Extracted`,
   `extract_body`, `ReadLimits`, `read_limits`, `FetchParts`).
   - `extract_body`: the `Blob` arm and the `FormData` arm (decision 6).
   - `Body`: a Blob-backed state beside null, bytes and the two
     streams: read by `Blob::read`, streamed by `Blob::stream`, cloned
     by cloning the handle, and `into_request_body` gives
     `RequestBody::sized`. `RequestBody::try_clone` (fidelity's redirect
     work) answers `Some` for it, so a 307 resends a Blob.
   - `blob(options?)` on `Request` and `Response`: the body's bytes as
     one part (a Blob-backed body shares its parts), type = the parsed
     `Content-Type` or "", under the readers' `maxBytes`.
   - `formData(options?)` on both: `forge::mime::parse` of `Content-Type`;
     `multipart/form-data` with a `boundary` goes to `multipart::parse`,
     `application/x-www-form-urlencoded` to `forge::url::parse_query`,
     anything else is a TypeError. `ReadLimits` gains `max_parts` and
     `read_limits` reads `maxParts` (decision 10).
   - `fetch.rs` and `lattice/src/go/proxy.rs` need no change of shape:
     the `Content-Type` is set by the `Request` that `fetch_parts`
     builds.
   - `forge_plugins/serve.rs`: `response_from_value` answers a Blob-backed
     Response with `Reply::sized`; `snapshot_response` keeps the Blob (a
     static route can serve a file-backed Blob on every request).
7. `forge_plugins/file.rs`: `blob(options?)` on the `file()` object
   (`Blob::from_file`, then `new_file`); `data_bytes` gives way to a
   payload that is bytes or a Blob, for `write` and `append`.
8. `standards_plugins/clipboard.rs` (decision 13): the item holds
   `forge::blob::Blob`s; the constructor takes Blobs, strings and
   promises of them; `getType` resolves a Blob; `write` reads the Blob
   before it calls ore. `packages/test/tests/readers.test.tsx` and the
   test verbs keep their byte shapes on the Rust side.
9. Types and docs.
   - `packages/flux-types/standards/file.d.ts` (new; `Blob`, `File`,
     `FormData`, `BlobPart`, the option bags, the left-out list), its
     reference in `index.d.ts` directly after the `fetch.d.ts` line (the
     comment above the references is event-target Part B's).
   - `standards/fetch.d.ts`: `BodyInit` gains `Blob | FormData`; `blob()`
     and `formData(options?)` on `Request` and `Response`, with
     `maxParts` beside fidelity's `maxBytes`; the header comment no
     longer says "no Blob, FormData".
   - `modules/fs.d.ts`: `FluxFile.blob`, `write` and `append` take a Blob.
   - `standards/clipboard.d.ts`, `standards/share.d.ts` (decisions 13, 14).
   - `docs/runtime/index.md`: `Blob`, `File` and `FormData` join the
     list of globals. In the "Some APIs are not there, on purpose"
     paragraph, whose final text flux-standards-fidelity owns (its
     decision 24: the paragraph is about `Intl` by then), this item
     only strikes `Blob` and `FormData` from the list. A section on
     uploads and on the `formData()` limits, in STE.
   - `packages/flux-types/README.md`: the three globals.
   - The module comment of `standards_plugins/mod.rs`, `flux/CLAUDE.md`'s
     list of standards, and the doc comments of `clipboard.rs`.

## Tests

- forge unit tests (`cargo test -p forge --lib`): `blob.rs` (slice and
  concat share parts, slice bounds, a file part read and streamed, a
  changed file is `NotReadable`, a packed-asset path); `mime.rs` (the
  standard's parse cases); `multipart.rs` (encode then parse gives the
  entries back, escaping of `"`, CR and LF in names, every truncation of
  a valid body returns an error and never panics, a part header block
  over the ceiling, `max_parts`, a missing closing
  boundary).
- `flux/tests/blob.test.ts`: constructor parts of each kind, `type`
  normalization, `slice` with negative and out-of-range indexes,
  `text` with invalid UTF-8 and a BOM, `stream`, `instanceof` for a JS
  subclass, `File` fields, `endings: "native"` throws; the inspect
  method of a `Blob`, a `File` and a `FormData`.
- `flux/tests/formdata.test.ts`: every method, order, iteration, the
  Blob-to-File rule, the filename argument, the constructor argument
  throws.
- `flux/tests/body-forms.test.ts`, against a `flux:http` server: a
  `FormData` upload with text and file entries read back with
  `req.formData()`; a Blob body with its type and a `Content-Length`
  header seen by the server; a urlencoded body both ways; `new
  Response(formData).formData()`; `res.blob()` type; a user-set
  `Content-Type` is kept; `formData()` on another type is a TypeError;
  `maxParts` exceeded (the default and a given value, and `Infinity`)
  and `maxBytes` exceeded on `formData()` and on `blob()` (a given
  value; the default is fidelity's test), each a TypeError that names
  the limit; a bad option value is a TypeError; a 307 resends a Blob
  body.
- `flux/tests/file.test.ts`: `file().blob()` fields; an upload of a
  file-backed File; `write(blob)` and `append(blob)` copy file to file;
  a file changed after `blob()` rejects with a `DOMException` named
  `NotReadableError`.
- `packages/test/tests/readers.test.tsx`: `ClipboardItem` with Blobs,
  `getType` resolves a Blob, a `Uint8Array` value throws.
- All run under `bun run sol test` (flux tests on the `flux` binary with
  the `http` feature, as `http.test.ts` does) and `bun run sol check`.

## Done looks like

- `Blob` (constructor from parts with `type`; `size`, `type`, `slice`,
  `arrayBuffer`, `bytes`, `text`, `stream`), `File` (a `Blob` with `name`
  and `lastModified`) and `FormData` (the full method set and iteration)
  behave as the File API and XHR standards say; an app can subclass them.
  What is left out is listed in `standards/file.d.ts`.
- `fetch`, `Request` and `Response` take a `Blob` body (its `type` as the
  default `Content-Type`, sent with a `Content-Length`) and a `FormData`
  body (`multipart/form-data` with a generated boundary), through the one
  `extract_body`.
- `Request` and `Response` have `blob()` and `formData()`, for
  `multipart/form-data` and `application/x-www-form-urlencoded` bodies,
  on the client and in a `flux:http` handler.
- `file(path).blob()` gives a `File` without reading the file; a
  file-backed File is uploaded, served and written to another file
  without its bytes passing through JS; a changed file rejects with
  `NotReadableError`.
- `formData()` stops at `maxBytes` (the readers' cap, default 64 MiB)
  and `maxParts` (default 1000), an option per call, with an error that
  names the limit; no input makes the parser panic.
- `ClipboardItem` holds Blobs.
- The tests above exist and pass; `packages/flux-types` and
  `docs/runtime` describe all of it.

## Open questions

None that stop the work. The decisions list carries every public name
and shape (`FluxFile.blob`, the `formData` options, the `ClipboardItem`
change) for the one approval of the wave.

## Findings

- Landed in the wave of
  [wave-flux-web-standards](../plans/wave-flux-web-standards.md), with
  its consolidation, the crate-boundary pass and the Windows fixes; the
  wave file holds the findings that span items.

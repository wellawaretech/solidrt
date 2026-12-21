// The Fetch API cluster (Headers, Request, Response, fetch), as the WHATWG
// Fetch standard defines it. Grouped in one file because the four share
// BodyInit/HeadersInit and reference each other. Bodies are ReadableStreams
// (streams.d.ts).
//
// Left out (there is no origin model and no document): the Request members
// `mode`, `credentials`, `referrer`, `referrerPolicy`, `integrity`,
// `keepalive`, `destination`, `priority`, `duplex`, `isHistoryNavigation`
// and `isReloadNavigation` (the init members among them are taken and
// checked, with no effect, and a non-empty `integrity` throws: see
// RequestInit); the cache mode
// "only-if-cached"; the Response types "cors", "opaque" and
// "opaqueredirect"; the Headers guards; `XMLHttpRequest` and its
// `XMLHttpRequestBodyInit` (`BodyInit` holds every body it names). Blob,
// File and FormData are in file.d.ts.
//
// Two deviations. `redirect: "manual"` resolves with the redirect response
// itself (its status and `Location` readable), as Deno and Node do, not
// with the browsers' opaque one. And `Headers`, `Request` and `Response`
// are native classes: a construction whose `newTarget` is not the class or
// a subclass of it (`Reflect.construct(Headers, [], Object)`) throws the
// `TypeError` of a call without `new`, where the standard constructs; the
// engine binding cannot tell the two apart. `new` and `extends` work as
// the standard says.
//
// Extensions of the standard: string chunks in a stream body, an async
// iterable body, the `maxBytes` and `maxParts` read options, and the `slot`
// and `client` fetch options.
//
// Content codings: a response coded `gzip` (or `x-gzip`), `deflate` or `br`
// is decoded as it is read (a request that names no `Accept-Encoding`
// offers "gzip, deflate, br"). A list of codings, on one `Content-Encoding`
// line or several, is decoded in reverse order of application (`br, gzip`:
// gzip first, then br), `identity` skipped; a list of more than 4 codings
// fails the read with a `TypeError`. A list that names a coding flux does
// not decode (`zstd`, say) anywhere arrives as it was sent, undecoded, as
// in Chromium. Decoding is as lenient as the browsers': every member of a
// multi-member gzip body, raw deflate where `deflate` was named, and bytes
// after the last gzip member or after the end of the br stream ignored. So a
// body labelled `br` that is not Brotli can read as a short or empty body,
// with no error, when its first bytes happen to form a complete Brotli
// stream. Other corrupt or cut-short coded data fails the read with a
// `TypeError`. The read cap (`maxBytes`) counts decoded bytes.
//
// Under a dev client's `--proxy-http` (`sol run`), `fetch` goes through the
// dev server: the dev server's own fetch follows the redirects (with the
// request's `redirect` mode, and `redirected` and `url` report what it did),
// the dev server's cache answers instead of `cache`, and `slot` and `client`
// have no effect. The dev server decodes every coding its own fetch knows
// and strips `Content-Encoding` from what it relays.

/**
 * Header initializer: another `Headers`, a sequence of `[name, value]`
 * pairs (any iterable of two-item iterables), or a record of names to
 * values. Each name and value is converted to a string, and a name that is
 * no token or a value with a NUL, CR, LF or a character above U+00FF
 * throws a `TypeError`.
 */
type HeadersInit = Headers | Iterable<Iterable<string>> | Record<string, string>

/**
 * An `ArrayBuffer` of fixed length, or a typed array or `DataView` over
 * one; its viewed bytes are copied. A view of a `SharedArrayBuffer` and a
 * resizable `ArrayBuffer` or a view of one are a `TypeError`, as Web IDL
 * says (a `SharedArrayBuffer` itself, where a union also takes a string,
 * is converted to its string).
 */
type BufferSource = ArrayBuffer | ArrayBufferView

/**
 * A message body: a string (sent as `text/plain;charset=UTF-8`), a `Blob`
 * (sent as its `type`, when it has one), bytes (a `BufferSource`), a
 * `FormData` (sent as `multipart/form-data` with a new boundary, drawn
 * from the OS random source so no one can predict it), a
 * `URLSearchParams` (sent as
 * `application/x-www-form-urlencoded;charset=UTF-8`), or a stream of
 * string or byte chunks: a `ReadableStream`, or any async iterable such as
 * an `async function*` (a flux extension), sent as it is produced. A Blob
 * and a FormData are sent with a `Content-Length`, a File from disk read
 * as it is sent; a stream is sent chunked. The default `Content-Type` is
 * set only when the headers name none. A value of another type is
 * converted to a string, as Web IDL converts it.
 */
type BodyInit =
  | string
  | Blob
  | BufferSource
  | FormData
  | URLSearchParams
  // String chunks are a flux extension: the standard takes bytes only.
  | ReadableStream<string | Uint8Array>
  | AsyncIterable<string | Uint8Array>

/** A request, or a URL string; `fetch` and `new Request` take a `URL` too. */
type RequestInfo = Request | string

/**
 * The cache mode of a request. Narrowed from the standard: flux has no
 * origin, so no request is same-origin and "only-if-cached" throws a
 * `TypeError` (see {@link RequestInit.cache}).
 */
type RequestCache = "default" | "force-cache" | "no-cache" | "no-store" | "reload"

/** What a redirect response does (see {@link RequestInit.redirect}). */
type RequestRedirect = "error" | "follow" | "manual"

/** The standard's request duplex mode: "half" only. */
type RequestDuplex = "half"

/** The standard's request mode (see {@link RequestInit.mode}). */
type RequestMode = "cors" | "navigate" | "no-cors" | "same-origin"

/** The standard's credentials mode (see {@link RequestInit.credentials}). */
type RequestCredentials = "include" | "omit" | "same-origin"

/** The standard's referrer policy (see {@link RequestInit.referrerPolicy}). */
type ReferrerPolicy =
  | ""
  | "no-referrer"
  | "no-referrer-when-downgrade"
  | "origin"
  | "origin-when-cross-origin"
  | "same-origin"
  | "strict-origin"
  | "strict-origin-when-cross-origin"
  | "unsafe-url"

/** The standard's request priority (see {@link RequestInit.priority}). */
type RequestPriority = "auto" | "high" | "low"

/**
 * The type of a response. Narrowed from the standard: flux makes no
 * "cors", "opaque" or "opaqueredirect" response (see {@link Response.type}).
 */
type ResponseType = "basic" | "default" | "error"

/**
 * The options of a whole-body read (`text`, `json`, `bytes`,
 * `arrayBuffer`, `blob`), a flux extension.
 */
interface BodyReadOptions {
  /**
   * The most bytes the read takes in, a positive integer or `Infinity`.
   * Default 64 MiB. A larger body rejects the read with a `TypeError` that
   * names the limit: before a byte is read when it states its length,
   * otherwise when the limit is passed, and then the body is cancelled.
   * Reading `body` as a stream has no limit.
   */
  maxBytes?: number
}

/** The options of `formData()`, a flux extension: `maxBytes` and a part count. */
interface FormDataReadOptions extends BodyReadOptions {
  /**
   * The most entries the form may have, a positive integer or `Infinity`.
   * Default 1000. A form with more rejects the read with a `TypeError`
   * that names the limit.
   */
  maxParts?: number
}

/** The headers of a request or a response. Names are case-insensitive. */
interface Headers {
  /** Add a value for `name` without replacing existing ones. */
  append(name: string, value: string): void
  /** Remove every value of `name`. */
  delete(name: string): void
  /** The values of `name` joined by ", ", or null if absent. */
  get(name: string): string | null
  /** Every `set-cookie` value, in order. */
  getSetCookie(): string[]
  /** Whether any value for `name` exists. */
  has(name: string): boolean
  /** Set `name` to `value`, replacing any existing values. */
  set(name: string, value: string): void
  /**
   * Call `callback(value, name, headers)` for each entry, names sorted and
   * lower case, the values of a repeated name joined by ", " (each
   * `set-cookie` value its own entry).
   */
  forEach(callback: (value: string, name: string, headers: Headers) => void, thisArg?: any): void
  /** The entries, in the order of `forEach`. */
  entries(): IterableIterator<[string, string]>
  /** The names, in the order of `forEach`. */
  keys(): IterableIterator<string>
  /** The values, in the order of `forEach`. */
  values(): IterableIterator<string>
  [Symbol.iterator](): IterableIterator<[string, string]>
}

declare let Headers: {
  prototype: Headers
  new (init?: HeadersInit): Headers
}

interface RequestInit {
  /**
   * HTTP method. Defaults to "GET". `DELETE`, `GET`, `HEAD`, `OPTIONS`,
   * `POST` and `PUT` are upper-cased in any case; another method is kept
   * as given. `CONNECT`, `TRACE` and `TRACK` throw.
   */
  method?: string
  /** Request body; a `GET` or `HEAD` request with a body throws. */
  body?: BodyInit | null
  /** Request headers. */
  headers?: HeadersInit
  /**
   * Disk-cache policy, explicit and per call. flux never caches by default
   * (like Node/Bun/Deno), and server cache headers (`cache-control`,
   * `expires`, `etag`) are ignored entirely: the caller decides.
   *
   * - `"force-cache"`: serve from disk if stored, otherwise fetch and store.
   *   No freshness, no TTL: the entry lives until evicted by the size cap or
   *   overwritten by `"reload"`. Use for assets (images, audio, fonts);
   *   versioned URLs are the normal way to handle updatable assets.
   * - `"reload"`: fetch fresh and overwrite the stored entry.
   * - `"default"`, `"no-store"`, `"no-cache"`: accepted, plain network
   *   request (all equivalent to omitting the option here; there is no
   *   freshness model to modulate).
   *
   * Only GET requests with 2xx responses are cached, keyed by URL; on other
   * methods the option is ignored. `"only-if-cached"` and unknown values
   * throw a `TypeError`. A disk hit takes no slot on the per-host limit
   * (see {@link fetch}).
   */
  cache?: RequestCache
  /**
   * What a redirect response does: `"follow"` (default) follows it, up to
   * 20 hops, then the fetch rejects; `"error"` rejects the fetch on any
   * redirect status, with a `Location` or without; `"manual"` resolves with
   * the redirect response itself, its `Location` readable. A `Location`
   * that is no http(s) URL, or one with a user name or password, rejects. A hop to another origin drops the credential headers
   * (`Authorization`, `Cookie`, `Proxy-Authorization`); a 301 or 302 after
   * a `POST`, and a 303 after anything but `GET` or `HEAD`, becomes a `GET`
   * without a body; a hop that would send a stream body again rejects.
   */
  redirect?: RequestRedirect
  /**
   * Abort signal: aborting rejects the fetch promise with the signal's
   * `reason` and drops the request mid-flight; a fetch on an
   * already-aborted signal rejects without sending anything. After the
   * headers arrived, an abort errors the response's body with the reason:
   * a read of it (`text()`, a `body` reader) rejects with it, and the
   * connection is dropped. A request gets a signal of its own that follows
   * this one (see {@link Request.signal}); `null` is none.
   */
  signal?: AbortSignal | null
  /** Accepted for a stream body, as the standard asks; it has no effect. */
  duplex?: RequestDuplex
  /**
   * Accepted with no effect: flux has no origin, so there is no
   * same-origin rule and no CORS to apply. The app talks to the servers it
   * names, and every request goes out as the app made it. As the standard
   * says, each of these throws a `TypeError`: "navigate", a value that is
   * no `RequestMode`, and "no-cors" (given here or by the input request)
   * with a method other than GET, HEAD or POST or with a stream body.
   */
  mode?: RequestMode
  /**
   * Accepted with no effect: flux keeps no cookies and no HTTP
   * authentication, so it adds no credentials to a request. An app sends
   * its own `Authorization` or `Cookie` header. A value that is no
   * `RequestCredentials` throws a `TypeError`.
   */
  credentials?: RequestCredentials
  /**
   * Accepted with no effect: there is no document whose URL could be the
   * referrer, so flux sends no `Referer` header unless the app sets one. ""
   * or an absolute URL ("about:client" included); another string throws a
   * `TypeError`, as there is no base URL to resolve a relative one against.
   */
  referrer?: string
  /**
   * Accepted with no effect: flux sends no referrer to apply a policy to. A
   * value that is no `ReferrerPolicy` throws a `TypeError`.
   */
  referrerPolicy?: ReferrerPolicy
  /**
   * Only "" (no metadata) is accepted. flux does not check a response's
   * bytes against integrity metadata yet, so a non-empty `integrity` throws
   * a `TypeError` ("integrity is not checked by flux") rather than skip
   * the check it asks for. To check a download, hash its bytes with
   * `crypto.subtle.digest`.
   */
  integrity?: string
  /**
   * Accepted with no effect: there is no page to unload, so a fetch
   * already runs until it ends or the app exits. `true` (given here or by
   * the input request) with a stream body throws a `TypeError`, as the
   * standard says.
   */
  keepalive?: boolean
  /**
   * Accepted with no effect: the requests to a host take its slots in the
   * order they are made (see {@link fetch}). A value that is no
   * `RequestPriority` throws a `TypeError`.
   */
  priority?: RequestPriority
  /**
   * Only `null`, as the standard says: there is no window to tie a request
   * to. Another value throws a `TypeError`.
   */
  window?: null
  /**
   * The client to send through, for TLS options (a private CA, a client
   * certificate, a pin): see `createHttpClient` of `flux:http`. Default:
   * the engine's own client. A closed client rejects the fetch. A fetch
   * option only: `new Request` ignores it.
   */
  client?: import("flux:http").HttpClient
  /**
   * `false`: the fetch takes no per-host slot (see {@link fetch}), so it
   * neither waits for a free one nor holds one while its body is open. It
   * still waits out a 429 pause of its host: the pause spares the server,
   * the slot spares the app's other requests. Default `true`. A value that
   * is not a boolean rejects the fetch. A fetch option only: `new Request`
   * ignores it.
   */
  slot?: boolean
}

/**
 * The standard's Body mixin: a message's body and its whole-body readers,
 * what {@link Request} and {@link Response} share. The readers take a
 * flux extension, a read cap (`maxBytes`, and `maxParts` for a form).
 */
interface Body {
  /**
   * The body as a stream of byte chunks, the same object on every read, or
   * null without a body.
   */
  readonly body: ReadableStream<Uint8Array> | null
  /** Whether the body was read, by a reader or through `body`. */
  readonly bodyUsed: boolean
  /**
   * Read the whole body as text, decoded as UTF-8 (a BOM removed, U+FFFD
   * for an invalid sequence). A stream body is drained. Rejects with a
   * `TypeError` once the body is used or locked, or when the network fails
   * mid-body.
   */
  text(options?: BodyReadOptions): Promise<string>
  /** Read the whole body as raw bytes. A stream body is drained. */
  bytes(options?: BodyReadOptions): Promise<Uint8Array>
  /** Read the whole body as an ArrayBuffer. A stream body is drained. */
  arrayBuffer(options?: BodyReadOptions): Promise<ArrayBuffer>
  /** Read and parse the whole body as JSON (decoded as `text` decodes). */
  json(options?: BodyReadOptions): Promise<any>
  /**
   * Read the whole body as a Blob whose `type` is the MIME type of the
   * `Content-Type` header, or "". A Blob or byte body is shared, not
   * copied.
   */
  blob(options?: BodyReadOptions): Promise<Blob>
  /**
   * Read the whole body as a FormData, by the `Content-Type`:
   * `multipart/form-data` (a part with a file name is a File, any other is
   * text) or `application/x-www-form-urlencoded`. Rejects with a
   * `TypeError` for another type, a malformed body, or more than
   * `maxParts` entries. A multipart body's lines end in CRLF, as every
   * browser and `FormData` itself send it: a body with bare LF line ends
   * is malformed. A part's `filename*` parameter is not read; its
   * `filename` is the File's name. In a name and a file name, `%22`,
   * `%0D` and `%0A` are decoded (as undici does), so a field the sender
   * named `100%22` comes back as `100"`.
   */
  formData(options?: FormDataReadOptions): Promise<FormData>
}

/**
 * An HTTP request. flux adds `params` (route params) for requests the
 * `flux:http` server passes to handlers.
 */
interface Request extends Body {
  readonly method: string
  /** The URL, absolute; a request the `flux:http` server built has its path. */
  readonly url: string
  readonly headers: Headers
  /** Route params from the matched pattern; an empty object for a JS-constructed Request. */
  readonly params: Record<string, string>
  /**
   * The request's own signal: it aborts when the signal given in the init
   * (or the input request's) does, and is a new one, never aborted, without
   * one. A request the `flux:http` server built has one that never aborts.
   */
  readonly signal: AbortSignal
  readonly cache: RequestCache
  readonly redirect: RequestRedirect
  /**
   * The body as a stream of byte chunks, the same object on every read, or
   * null without a body: an incoming request's network stream, read as far
   * as it is consumed; a buffered body as one chunk.
   */
  readonly body: ReadableStream<Uint8Array> | null
  /**
   * A copy that reads the same body (a branch of its stream) and whose
   * signal follows this one's. Throws a `TypeError` once the body is used.
   */
  clone(): Request
}

declare let Request: {
  prototype: Request
  /**
   * A request for `input`: a `Request` (copied; its body moves to the new
   * one, which then reads it), or anything else as an absolute URL through
   * its string form, so a `URL` works. A relative URL, or one with a user
   * name or password, throws a `TypeError`.
   */
  new (input: RequestInfo | URL, init?: RequestInit): Request
}

interface ResponseInit {
  /** Status code, 200 to 599 (a `RangeError` otherwise). Defaults to 200. */
  status?: number
  /** Status text: a reason phrase (a `TypeError` otherwise). */
  statusText?: string
  /** Response headers. */
  headers?: HeadersInit
}

/** An HTTP response. */
interface Response extends Body {
  /**
   * `"basic"` for a fetched response, `"error"` for `Response.error()`,
   * `"default"` for a constructed one.
   */
  readonly type: ResponseType
  /** The URL the response came from (after its redirects); "" for a constructed one. */
  readonly url: string
  /** At least one redirect was followed to fetch this response. */
  readonly redirected: boolean
  readonly status: number
  readonly statusText: string
  /** True when `status` is in the range 200..299. */
  readonly ok: boolean
  readonly headers: Headers
  /**
   * The body as a stream of byte chunks, the same object on every read, or
   * null without a body (a 101, 103, 204, 205 or 304 response, a response
   * to `HEAD`): a fetched response's network stream, read as far as it is
   * consumed; a buffered body as one chunk; a stream given to the
   * constructor as it is. A fetched body that is never read holds its
   * connection, and its per-host slot (see {@link fetch}), until the
   * response is collected: read it, or cancel it (`res.body?.cancel()`),
   * when the response is not needed.
   */
  readonly body: ReadableStream<Uint8Array> | null
  /** A copy that reads the same body. Throws a `TypeError` once the body is used. */
  clone(): Response
}

declare let Response: {
  prototype: Response
  /**
   * A stream body (a `ReadableStream`, or any async-iterable of string or
   * byte chunks, wrapped as one) is sent as it is produced: served over
   * chunked transfer encoding, or drained by `text()` and the other
   * readers. A used or locked stream throws a `TypeError`, and so does a
   * body with a 101, 103, 204, 205 or 304 status.
   */
  new (body?: BodyInit | null, init?: ResponseInit): Response
  /**
   * A JSON response (Content-Type `application/json` when unset). Data
   * with no JSON form (`undefined`, a function) throws a `TypeError`.
   */
  json(data: any, init?: ResponseInit): Response
  /** A network error: type "error", status 0, no body. */
  error(): Response
  /**
   * A redirect to `url` (absolute) with `status`, one of 301, 302, 303,
   * 307, 308 (default 302; a `RangeError` otherwise).
   */
  redirect(url: string | URL, status?: number): Response
}

/**
 * Fetch a resource over HTTP(S): make a {@link Request} from `input` and
 * `init` as `new Request(input, init)` does, then send it. Resolves to a
 * {@link Response}. It never throws: a bad argument rejects the promise
 * with the constructor's error, and a network error (no connection, a
 * redirect refused, more than 20 redirects) rejects it with a `TypeError`.
 * Only in a build with the "http" capability (the stock runtimes have it);
 * the global is absent without it.
 *
 * Every fetch to a host (host plus port) takes one of its slots, 6 by
 * default as browsers cap HTTP/1.1; further fetches wait for a free slot.
 * A slot is held until the response body is read to its end or cancelled
 * (`body.cancel()`, a `break` out of `for await`), or the response is
 * collected. A host whose last
 * response came over HTTP/2 takes no slot: its requests share one
 * connection. HTTPS hosts offer HTTP/2; a plain `http://` host is always
 * HTTP/1.1. The cap is the app's to change, for one host or as the
 * default: `getHostLimit` and `setHostLimit` of `flux:http`. Each hop of a
 * redirect takes a slot on its own host.
 *
 * A slot is an open request to a host, whatever opened it. A media source
 * opened by `video.open` (flux:video) from an http(s) URL takes a slot
 * while its request is open. A paused player keeps its request open, so
 * it keeps its slot; a seek moves it to a new request. Open it with
 * `slot: false` to take none.
 *
 * The trap: 6 long-polls, event streams, long downloads or videos to one
 * HTTP/1.1 host hold every slot, and every other fetch to that host waits
 * behind them. Use a `WebSocket` for a long-lived channel; it takes no
 * slot. For a long request that must not wait, or must not hold up the
 * others, pass `slot: false` (see {@link RequestInit.slot}), or raise the
 * host's cap.
 *
 * A 429 response pauses every fetch to that host for its `Retry-After`
 * (whole seconds), or for a short backoff without one. A body-less GET or
 * HEAD then retries up to 3 times; any other request resolves with the
 * 429. A `Retry-After` above 60 seconds pauses nothing and resolves with
 * the 429.
 *
 * The slots and the pause are per app, not per isolate or per client:
 * every isolate of the app and every `createHttpClient` client share them,
 * so a server sees one app.
 *
 * Header values cross the wire as Latin-1: each character of a value is
 * one byte, so a value with a character above U+00FF throws when it is set
 * (see {@link HeadersInit}).
 */
declare function fetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response>

declare module "flux:http" {
  import type { Endpoint } from "flux:p2p"

  /** Path parameters captured from a route pattern (e.g. ":page"). */
  type RouteParams = Record<string, string>

  /**
   * The request passed to a handler: a standard {@link Request} plus the route
   * params captured from the matched pattern.
   */
  type FluxRequest = Request & {
    /**
     * Route params from the matched pattern (e.g. `:page` -> `params.page`). An
     * empty object for the `fetch` fallback, which matches no pattern.
     */
    params: RouteParams
  }

  /**
   * What a handler may return: a string (sent as a 200 text response), a
   * {@link Response}, or a promise of either. Returning nothing is only valid
   * after `server.upgrade(req)` accepted a websocket; otherwise it becomes a 500.
   */
  type HandlerResult = string | Response | void | Promise<string | Response | void>

  /**
   * Handles a matched route or the `fetch` fallback. Receives the request (with
   * captured `params`) and the running {@link Server}.
   */
  type RouteHandler = (req: FluxRequest, server: Server) => HandlerResult

  /**
   * A per-method route object, e.g. `{ GET, POST }`. A request whose method has
   * no entry gets a 405 with an `Allow` header listing the defined methods.
   */
  type MethodRoutes = {
    GET?: RouteHandler
    HEAD?: RouteHandler
    POST?: RouteHandler
    PUT?: RouteHandler
    DELETE?: RouteHandler
    PATCH?: RouteHandler
    OPTIONS?: RouteHandler
  }

  /**
   * A value in the route table: a handler function, a static {@link Response}
   * (snapshotted once at registration and served on every request), or a
   * per-method object.
   */
  type Route = RouteHandler | Response | MethodRoutes

  /**
   * The per-connection socket handle passed to the `websocket` callbacks.
   * Returned send/publish counts are the bytes (or sockets) queued.
   */
  type ServerWebSocket = {
    /**
     * Arbitrary value attached via `upgrade(req, { data })`; `undefined` when
     * none was given. Settable.
     */
    data: any
    /**
     * Queue a message: a string sends a text frame, a Uint8Array a binary frame.
     * Returns the bytes queued, 0 if the socket is no longer open, or -1 when the
     * queue exceeds `backpressureLimit` (the message is still queued and `drain`
     * fires once the queue empties). A message that takes the queue past 256 MiB
     * is dropped and fails the connection (0; `close` with 1006): a peer that
     * stops reading cannot fill memory.
     */
    send(data: string | Uint8Array): number
    /**
     * Send a ping control frame; the peer's reply surfaces in the `pong`
     * callback. Payload must be 125 bytes or fewer. Same return values as `send`.
     */
    ping(data?: string | Uint8Array): number
    /** Send an unsolicited pong control frame (125 bytes or fewer). */
    pong(data?: string | Uint8Array): number
    /**
     * Join a topic; `server.publish(topic)` and peers' `ws.publish(topic)` then
     * reach this socket. No-op on a closing or closed socket.
     */
    subscribe(topic: string): void
    /** Leave a topic. Closing the socket unsubscribes everything automatically. */
    unsubscribe(topic: string): void
    /** Whether this socket is currently subscribed to `topic`. */
    isSubscribed(topic: string): boolean
    /**
     * Publish to every subscriber of `topic` except this socket. Returns the
     * number of sockets the message was queued to.
     */
    publish(topic: string, data: string | Uint8Array): number
    /**
     * Close the connection (default code 1000): what was queued before the
     * call goes out first, then the close frame, for as long as the peer
     * reads. After 3 seconds in which no byte went out (a peer that stopped
     * reading) the connection is dropped (`close` with 1006). Once the close
     * frame went out, the peer has 10 seconds to answer it, else the same.
     * No option changes these bounds.
     */
    close(code?: number, reason?: string): void
    /** Connection state: CONNECTING 0, OPEN 1, CLOSING 2, CLOSED 3. */
    readonly readyState: number
    /**
     * The peer's IP address (or, for a connection accepted over the `p2p`
     * option, the peer's endpoint id), or undefined when unknown.
     */
    readonly remoteAddress: string | undefined
  }

  /**
   * The `websocket` serve option: per-server socket lifecycle callbacks, shared
   * by every connection. Incoming pings are answered automatically by the
   * protocol layer and never surface (so there is no `ping` callback).
   */
  type WebSocketHandlers = {
    /** Fired once a connection is established (after `server.upgrade`). */
    open?(ws: ServerWebSocket): void
    /**
     * Fired for each text (string) or binary (Uint8Array) message, whole: the
     * fragments of a fragmented one are joined first. A message larger than
     * 64 MiB (close code 1009), text that is not UTF-8 (1007) or a broken
     * protocol (a frame without a mask, a fragment out of place, a control
     * frame over 125 bytes: 1002) fails the connection: what is queued is
     * dropped, and a close frame with the code goes out when the socket is
     * between frames; `close` fires with 1006. After a large message a socket
     * keeps the read buffer of the largest frame it received until it closes,
     * bounded by the 64 MiB cap: the frame reader has no way to give it back.
     */
    message?(ws: ServerWebSocket, data: string | Uint8Array): void
    /** Fired when a backpressured send queue empties. */
    drain?(ws: ServerWebSocket): void
    /** Fired when the peer replies to a `ws.ping()`. */
    pong?(ws: ServerWebSocket, data: Uint8Array): void
    /** Fired once when the connection closes, with the close code and reason. */
    close?(ws: ServerWebSocket, code: number, reason: string): void
    /**
     * Queue-size threshold (bytes) at which `send` returns -1 and `drain` later
     * fires: a positive integer, or `Infinity` for none; anything else makes
     * `serve` throw a `TypeError`. Defaults to the runtime's built-in limit.
     */
    backpressureLimit?: number
  }

  /** Options for {@link Server.upgrade}. */
  type UpgradeOptions = {
    /** Becomes `ws.data` on the upgraded socket. */
    data?: any
    /**
     * Extra headers appended to the 101 response (e.g. `Set-Cookie`). An invalid
     * header fails the upgrade.
     */
    headers?: Record<string, string> | Headers
  }

  /**
   * A peer address, as returned by {@link Server.requestIP}. A p2p peer has no
   * IP: `address` is its endpoint id, `port` is 0, and `family` is `"p2p"`.
   */
  type SocketAddress = {
    /** The peer's IP address, or a p2p peer's endpoint id. */
    address: string
    /** The peer's port (0 for a p2p peer). */
    port: number
    family: "IPv4" | "IPv6" | "p2p"
  }

  type Server = {
    /** The bound port (the OS-assigned one when `port` was 0 or omitted). */
    readonly port: number
    /** The bound host/interface. */
    readonly host: string
    /**
     * The server's base URL, e.g. `"http://0.0.0.0:3000/"`, or
     * `"https://..."` with the `tls` option.
     */
    readonly url: string
    /**
     * Accept a websocket handshake for `req`. On `true` the handler must return
     * nothing: the held 101 response is sent when it returns and the `websocket`
     * callbacks take over. `false` means the request cannot upgrade (not a
     * websocket request, already upgraded, or no `websocket` option), so the
     * handler can serve a normal response instead.
     */
    upgrade(req: FluxRequest, opts?: UpgradeOptions): boolean
    /**
     * Publish a message to every socket subscribed to `topic`. Returns the number
     * of sockets the message was queued to.
     */
    publish(topic: string, data: string | Uint8Array): number
    /** How many sockets are currently subscribed to `topic`. */
    subscriberCount(topic: string): number
    /**
     * The peer address of the connection `req` arrived on, or null when unknown
     * (e.g. a JS-constructed Request).
     */
    requestIP(req: Request): SocketAddress | null
    /**
     * The client certificate's key of the connection `req` arrived on: the
     * SHA-256 of its SubjectPublicKeyInfo as 64 lowercase hex characters,
     * the `peerKey` form of a `flux:net` `Conn`. Null without a client
     * certificate, on plain HTTP, over `p2p`, or for a JS-constructed
     * Request.
     */
    peerKey(req: Request): string | null
    /**
     * Renew the certificate of an HTTPS server while it serves, with no
     * restart: handshakes from now on present the new `cert` and `key`
     * (PEM, as in {@link ServeTlsOptions}), and the connections made before
     * keep the certificate they were made with. A `generateCertificate`
     * result of `flux:net` passes as it is. The client policy stays as the
     * server started (`caCerts` and `anyClientCert` throw). Throws, keeping
     * the current certificate, when either is not PEM or the key is not the
     * certificate's. Throws on a server without {@link ServeOptions.tls}.
     */
    setCertificate(tls: { cert: string; key: string }): void
    /**
     * Close the server: stop accepting, and ask every open connection to
     * end. A request in flight finishes first, and an idle connection
     * closes at once. Each open WebSocket is closed with code 1001: it gets
     * 3 seconds in all to send what was queued and its close frame (a socket
     * closing already gets them too), then the peer 3 seconds to answer;
     * past either the connection is dropped (`close` with 1006).
     *
     * A connection still open `timeoutMs` after the call is dropped: an
     * HTTP connection is cut where it stands, and a WebSocket gets `close`
     * with 1006. `timeoutMs` is 0 (drop at once), a positive number of
     * milliseconds, or `Infinity` (wait without a bound); one too long for
     * any clock (past about 136 years) is no bound, as `Infinity`. Absent
     * (undefined), it is 10 000; anything else, `null` included, throws a
     * `TypeError`, as do options that are no object (undefined or null
     * options are none given).
     *
     * The promise resolves once the listeners and every connection are
     * gone, with `dropped`: how many connections the bound cut (0 when all
     * ended by themselves). A later call returns the same promise; its
     * `timeoutMs` moves the deadline only when it is earlier, so `close()`
     * then `close({ timeoutMs: 0 })` cuts what the first one waits for. The
     * promise does not keep the program running by itself.
     */
    close(options?: { timeoutMs?: number }): Promise<{ dropped: number }>
  }

  /** Options for accepting `flux:p2p` connections alongside the TCP listener. */
  type P2pOptions = {
    /** The `flux:p2p` Endpoint to accept connections on. */
    endpoint: Endpoint
    /**
     * ALPN protocol matched against each incoming connection. It must be one
     * of the endpoint's `protocols`, else `serve` throws.
     */
    protocol: string
  }

  /** The `tls` serve option: the server's identity and client policy. */
  type ServeTlsOptions = {
    /** The server certificate chain (PEM). */
    cert: string
    /** The private key (PEM) of {@link cert}. */
    key: string
    /**
     * Require a client certificate that chains to one of these roots (PEM).
     * Without it and without {@link anyClientCert}, no client certificate
     * is asked for.
     */
    caCerts?: string[]
    /**
     * Require a client certificate but accept any key: check
     * {@link Server.peerKey} yourself (the pairing case). Cannot be combined
     * with {@link caCerts}.
     */
    anyClientCert?: boolean
  }

  type ServeOptions = {
    /** Port to listen on. 0 or omitted picks a free port; read it back from `server.port`. */
    port?: number
    /** Hostname/interface to bind. Defaults to "0.0.0.0" (all interfaces). */
    host?: string
    /**
     * Route table keyed by path pattern. Patterns may contain `:name` segments,
     * exposed on `req.params`. Each value is a handler function, a static
     * {@link Response}, or a per-method object.
     */
    routes?: Record<string, Route>
    /**
     * Fallback handler for requests no route matched. Without it (and with no
     * matching route), unmatched requests get a 404.
     */
    fetch?: RouteHandler
    /**
     * Handles a throw or rejection from a handler; its result becomes the
     * response. Without it, a handler error becomes a plaintext 500.
     */
    error?: (error: any) => string | Response | Promise<string | Response>
    /**
     * WebSocket lifecycle callbacks. Providing this enables `server.upgrade()`;
     * without it `upgrade()` always returns false.
     */
    websocket?: WebSocketHandlers
    /**
     * Accept connections on a `flux:p2p` Endpoint alongside the TCP listener:
     * each incoming connection whose ALPN matches `protocol` has the HTTP/WS
     * protocol spoken over its first bidirectional stream. `protocol` must be
     * one of the endpoint's `protocols`, else `serve` throws; an accept loop
     * on another protocol of the same endpoint gets its own streams. A
     * connection that sends no request within the endpoint's
     * `firstStreamTimeoutMs` is closed before it reaches the server.
     * `server.close()` stops accepting and ends the p2p connections as it
     * does the others; the endpoint itself stays open for its owner. Needs
     * the "p2p" capability as well; without it the option throws. A p2p
     * connection is encrypted by iroh and serves plain HTTP/1.1, with or
     * without {@link tls}.
     */
    p2p?: P2pOptions
    /**
     * Serve HTTPS on the TCP listener. A connection agrees `h2` (HTTP/2) or
     * `http/1.1` by ALPN. The WebSocket upgrade is HTTP/1.1 only, so a
     * browser opens its WebSocket on a connection of its own. `p2p`
     * connections are not affected: iroh encrypts them already. A malformed
     * certificate or key throws before anything binds. Renew the
     * certificate with {@link Server.setCertificate}.
     */
    tls?: ServeTlsOptions
    /**
     * How long, in milliseconds, an HTTP/1 request's head (its request line
     * and headers) may take from its first byte. Past it the connection is
     * dropped and a `[flux] serve connection error` warning is logged. It
     * never cuts an idle connection: that is {@link keepAliveTimeoutMs}. A
     * positive number or `Infinity` (no bound; one too long for any clock is
     * no bound too); absent (undefined) it is 30 000, and anything else,
     * `null` included, makes `serve` throw a `TypeError`. HTTP/2 is bounded
     * by {@link keepAliveTimeoutMs} alone. A pipelined head (its bytes sent
     * while the previous request is still in flight) is not bounded by this:
     * it is bounded by {@link keepAliveTimeoutMs} once that response is
     * queued (its last bytes handed to the connection, not yet all sent),
     * and with `keepAliveTimeoutMs: Infinity` only by the drain bound
     * of {@link Server.close}. Browsers and most clients do not pipeline
     * HTTP/1.1.
     */
    headersTimeoutMs?: number
    /**
     * How long, in milliseconds, a connection may stay idle (no request in
     * flight and no byte of a next one: none received yet, or every
     * response sent) before the server closes it, with no log line. A
     * request in flight is never cut by it, however long its handler or its
     * body takes: a long poll is safe. An upgraded WebSocket keeps its own
     * bounds. A positive number or `Infinity` (no bound: an idle connection
     * stays, whatever {@link headersTimeoutMs} is); the rest as for
     * {@link headersTimeoutMs}, the default 10 000. No option bounds a
     * request in flight:
     * how long a handler takes is the app's to decide, and
     * {@link Server.close} cuts what is left at its own bound.
     */
    keepAliveTimeoutMs?: number
  }

  /**
   * Start an HTTP server. Loosely models Bun's `Bun.serve`. Only in a build
   * with the "http" capability (the stock runtimes have it); the module is
   * absent without it.
   *
   * @param options  Port, host, routes, fetch fallback, error handler,
   *                 websocket callbacks, p2p, and tls (HTTPS).
   * @returns The running {@link Server}.
   */
  export function serve(options: ServeOptions): Server

  /**
   * The TLS options of {@link createHttpClient}. Without any, the client
   * verifies servers as plain `fetch` does: against the built-in web roots,
   * by name.
   */
  type HttpClientOptions = {
    /** Extra trusted roots (PEM), on top of the built-in web roots: a private CA. */
    caCerts?: string[]
    /** A client certificate chain (PEM), for mutual TLS. Needs {@link key}. */
    cert?: string
    /** The private key (PEM) of {@link cert}. */
    key?: string
    /**
     * Trust the server by its key alone: the SHA-256 of its
     * SubjectPublicKeyInfo, as 64 hex characters (the form `peerKey` of a
     * `flux:net` `Conn` reports). It replaces the chain check and the name
     * check, so a self-signed server on any address passes when its key
     * matches, and a renewed certificate on the same key still does. Cannot
     * be combined with {@link caCerts}.
     */
    pin?: string
  }

  /**
   * A `fetch` client with TLS options, from {@link createHttpClient}: pass it
   * as `fetch(url, { client })`. It keeps its own connections; the per-host
   * limits of `fetch` are shared with every other client, so a server sees
   * one app. It is also the TLS of a `WebSocket` opened with `{ client }`.
   */
  export class HttpClient {
    /**
     * Close the client and release its connections. A later fetch through
     * it rejects; a fetch in flight finishes.
     */
    close(): void
  }

  /**
   * Create a `fetch` client that trusts a private CA, presents a client
   * certificate, or pins the server's key (Deno's `Deno.createHttpClient`,
   * here a `flux:http` export). The certificates are checked once, here: a
   * malformed one throws. A server that fails the check rejects the fetch.
   */
  export function createHttpClient(options?: HttpClientOptions): HttpClient

  /**
   * The per-host cap of `fetch` (see the global `fetch`): how many requests
   * to one HTTP/1.1 host may be open at once. With `host`, that host's cap;
   * without, the default, which every host without a cap of its own has.
   * `Infinity` is unlimited. The default is 6.
   *
   * A host is a `"host:port"` key (`"example.com:443"`, `"127.0.0.1:8080"`;
   * the port is required) or a URL, which names the key of its host and its
   * port (`https://example.com/x` is `"example.com:443"`). Anything else
   * throws.
   *
   * The cap is the app's: every isolate and every `createHttpClient` client
   * shares it.
   */
  export function getHostLimit(host?: string): number

  /**
   * Set the per-host cap of `fetch`: `limit` is a positive integer or
   * `Infinity` (unlimited); anything else, including an integer beyond the
   * runtime's own maximum (far above any real cap), throws. With `host` (a key or a
   * URL, as {@link getHostLimit} takes), the cap of that host alone, which a
   * later default leaves as it is. Without, the default: the cap of every
   * host without one of its own, those seen so far and those seen later.
   *
   * A raised cap applies at once: fetches waiting for a slot go. A lowered
   * cap applies as slots free up: open requests keep theirs, and new ones
   * wait until the open ones are within the new cap. An unlimited host
   * takes no slot, as an HTTP/2 host does; when it gets a finite cap again,
   * the requests opened meanwhile do not count against it. A 429 pause
   * applies whatever the cap.
   */
  export function setHostLimit(limit: number, host?: string): void
}

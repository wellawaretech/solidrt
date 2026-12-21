// The WebSockets Standard's WebSocket client. It is an `EventTarget`: each
// event goes to the listeners and to its `on*` handler, in the order they
// were added. The events are `Event` instances. A deviation from the
// standard: the `error` event is an `ErrorEvent` with the reason as
// `message` (as Deno, Node and Bun fire it), where the standard has a bare
// `Event`. No extension is negotiated: `extensions` is always `""`.
//
// When the peer breaks the protocol (a frame masked the wrong way, a
// fragment out of place, a control frame over 125 bytes: close code 1002),
// sends text that is not UTF-8 (1007) or a message over 64 MiB (1009), the
// socket fails the connection: it drops what is queued and, when it is
// between frames, sends a close frame with that code. The `error` event's
// `message` ends with `(close code N sent)` or `(close code N not sent)`;
// the `close` event has code 1006 all the same, as the standard says for a
// failed connection. A failure of this side (a full send buffer, a `Blob`
// too large or unreadable) sends no close frame.
//
// Memory: after a large message, a socket keeps the read buffer of the
// largest frame it received until it closes; the 64 MiB message cap bounds
// it. The frame reader (fastwebsockets) has no way to give it back.

/** The type a binary message arrives as: a `Blob` or an `ArrayBuffer`. */
type BinaryType = "blob" | "arraybuffer"

/** The events of a {@link WebSocket}. */
interface WebSocketEventMap {
  /** The connection is open. */
  open: Event
  /**
   * A message. `data` is typed `any`, as on the web: text arrives as a
   * string, binary as a `Blob` or an `ArrayBuffer`, by
   * {@link WebSocket.binaryType} when it arrives.
   * `origin` is the origin of the socket's URL. A message is delivered only
   * while the socket is OPEN: none comes after `close()`. A message larger
   * than 64 MiB fails the connection; one of exactly 64 MiB passes.
   */
  message: MessageEvent
  /**
   * The connection failed: a refused connect, a connect that took more than
   * 10 seconds (the TCP connect, the TLS handshake and the upgrade
   * together), a failed TLS handshake, a server answer that fails the
   * handshake's checks (its `Sec-WebSocket-Accept`, its subprotocol), a
   * read error or a peer that broke the protocol, a message too large, a
   * `close()` while connecting, or a send this side cannot make. `message`
   * says why. A `close` event comes next.
   */
  error: ErrorEvent
  /** The connection is closed; `readyState` is `CLOSED`. */
  close: CloseEvent
}

/**
 * The options form of the second {@link WebSocket} constructor argument,
 * the shape undici (Node) and Bun take. A flux extension: an object that
 * is not iterable is this, an iterable one is the standard's list of
 * subprotocols.
 */
type WebSocketOptions = {
  /** The subprotocols to offer, as the standard second argument takes them. */
  protocols?: string | string[]
  /**
   * The client whose TLS a `wss://` connection uses: it verifies the server
   * as that client's fetches do (a private CA, a pin) and presents its
   * client certificate. A client that is closed when the socket is made
   * reports `error`, then an unclean 1006 `close`; closing it later does
   * not affect a connection already made. No effect on `ws://`.
   */
  client?: import("flux:http").HttpClient
}

interface WebSocket extends EventTarget {
  /** The URL, serialized: `ws:` or `wss:`, an `http:` URL mapped. */
  readonly url: string
  /** Connection state: CONNECTING 0, OPEN 1, CLOSING 2, CLOSED 3. */
  readonly readyState: number
  /**
   * The bytes of the messages sent and not yet written. A send after the
   * close started is dropped, and its bytes still count here, as the
   * standard says.
   */
  readonly bufferedAmount: number
  /** Always `""`: no extension is negotiated. */
  readonly extensions: string
  /**
   * The subprotocol the server picked from the offered ones; `""` when it
   * picked none, and before the socket opens.
   */
  readonly protocol: string
  /**
   * The type a binary message arrives as: `"blob"` (the default) or
   * `"arraybuffer"`. Another value is ignored.
   */
  binaryType: BinaryType
  /** The handler of `open`, one listener among the others. */
  onopen: ((this: WebSocket, event: Event) => any) | null
  /** The handler of `message`. */
  onmessage: ((this: WebSocket, event: MessageEvent) => any) | null
  /** The handler of `error`. */
  onerror: ((this: WebSocket, event: ErrorEvent) => any) | null
  /** The handler of `close`. */
  onclose: ((this: WebSocket, event: CloseEvent) => any) | null
  /**
   * Queue a message, sent after the ones queued before it. A string sends
   * a text frame. An `ArrayBuffer`, a view of one or a `Blob` sends a
   * binary frame; a `Blob` on disk is read when its turn comes. Any other
   * value is sent as its string. A view of a `SharedArrayBuffer` and a
   * resizable buffer or a view of one throw a `TypeError` (not a
   * `BufferSource`). Throws an "InvalidStateError"
   * `DOMException` while CONNECTING; once the socket is closing or closed,
   * the message is dropped.
   *
   * Two sends fail the connection (`error`, then an unclean 1006 `close`):
   * a `Blob` larger than 64 MiB, the largest message a socket reads too,
   * and a send that takes {@link bufferedAmount} past 256 MiB, as the
   * standard says for a buffer that is full. A `Blob` on disk that changed
   * since it was made fails the connection when its turn comes.
   */
  send(data: string | BufferSource | Blob): void
  /**
   * Start the closing handshake. `code` (default 1000) must be 1000 or in
   * 3000..4999, else this throws an "InvalidAccessError" `DOMException`;
   * `reason` must be 123 bytes of UTF-8 or fewer, else a "SyntaxError".
   * During CONNECTING this fails the connection: `error`, then an unclean
   * 1006 `close`.
   *
   * When open, the socket first sends what was queued before the call
   * ({@link bufferedAmount} goes down), then the close frame, for as long
   * as the peer reads: only after 3 seconds in which no byte went out (a
   * peer that stopped reading) does it drop the connection, with no close
   * frame and an unclean 1006 `close`. Once the close frame went out, the
   * peer has 10 seconds to answer it; else the same 1006 `close`. No option
   * changes these bounds.
   */
  close(code?: number, reason?: string): void
  addEventListener<K extends keyof WebSocketEventMap>(
    type: K,
    listener: (this: WebSocket, event: WebSocketEventMap[K]) => any,
    options?: AddEventListenerOptions | boolean,
  ): void
  addEventListener(
    type: string,
    listener: EventListenerOrEventListenerObject | null,
    options?: AddEventListenerOptions | boolean,
  ): void
  removeEventListener<K extends keyof WebSocketEventMap>(
    type: K,
    listener: (this: WebSocket, event: WebSocketEventMap[K]) => any,
    options?: EventListenerOptions | boolean,
  ): void
  removeEventListener(
    type: string,
    listener: EventListenerOrEventListenerObject | null,
    options?: EventListenerOptions | boolean,
  ): void
  readonly CONNECTING: 0
  readonly OPEN: 1
  readonly CLOSING: 2
  readonly CLOSED: 3
}

/**
 * The WebSocket client. Only in a build with the "http" capability (the
 * stock runtimes have it); the global is absent without it.
 */
declare let WebSocket: {
  prototype: WebSocket
  /**
   * Open a connection. `url` is a string or a `URL`: `ws://` (default port
   * 80) or `wss://` (TLS, default port 443); `http://` and `https://` map
   * to them. A relative URL, another scheme or a fragment throws a
   * "SyntaxError" `DOMException`. A `wss://` server is verified as `fetch`
   * verifies one: its certificate must chain to the built-in web roots and
   * name the host. With a `client` in the options, it is verified as that
   * client's fetches verify (a private CA, a pin), and the client's
   * certificate is presented. A failed TLS handshake reports `error`, then
   * an unclean 1006 `close`, as a refused connection does.
   *
   * The handshake sends a `Sec-WebSocket-Key` of 16 random bytes and checks
   * the server's `Sec-WebSocket-Accept` as RFC 6455 says: a server that
   * answers without it, or with a value other than the one the key asks
   * for, fails the connection the same way, and no `open` comes.
   *
   * The second argument is the standard one: the subprotocols to offer, a
   * string or a list of strings, sent as `Sec-WebSocket-Protocol`. Each
   * must be a non-empty token, none twice, else this throws a "SyntaxError"
   * `DOMException`. In its place an options object takes the subprotocols
   * and the `client`. The server picks one of them or none
   * ({@link WebSocket.protocol}); a pick that was not offered fails the
   * connection: `error`, then an unclean 1006 `close`, and no `open`.
   */
  new (url: string | URL, protocols?: string | string[] | WebSocketOptions): WebSocket
  readonly CONNECTING: 0
  readonly OPEN: 1
  readonly CLOSING: 2
  readonly CLOSED: 3
}

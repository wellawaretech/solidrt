// The WebSockets Standard's WebSocket, the client. A per-engine source
// (plugins/js_source.rs), built once per context by websocket.rs, after
// event_target.js, whose exports it takes. The class is JS so that it is an
// EventTarget like any other (several listeners, `once`, the `on*` handler
// attributes in the same list) and an app can subclass it.
//
// deps: connect(url, protocols, client, deliver), which parses the URL (a
// "SyntaxError" DOMException for a bad one, a fragment or a bad
// subprotocol), starts the connection and returns its native handle (send,
// close, readyState, protocol, bufferedAmount, url, origin, binaryType); the
// connection calls deliver(kind, ...) once per event: ("open"),
// ("message", data), data a string, a Blob or an ArrayBuffer by binaryType,
// ("error", message), ("close", code, reason, wasClean). events, the
// exports of event_target.js. webidl, the exports of webidl.js.
// DOMException, the engine's class captured before app code ran.
//
// A flux extension, as packages/flux-types/standards/websocket.d.ts says:
// the second argument can be an options object, { protocols, client }.
export default ({ connect, events, webidl, DOMException }) => {
  let { EventTarget, Event, MessageEvent, CloseEvent, ErrorEvent } = events
  let { defineEventHandlers, fire } = events.internals
  let {
    INSPECT,
    isObject,
    brand,
    required,
    webIdl,
    constants,
    isIterable,
    sequence,
    toDOMString,
    toUSV,
    toClampedUnsignedShort,
  } = webidl

  // The readyState values (Web IDL constants).
  const CONNECTING = 0
  const OPEN = 1
  const CLOSING = 2
  const CLOSED = 3

  // The Error class, captured before app code runs: the `error` of an
  // ErrorEvent the socket fires.
  let ErrorClass = Error

  // Web IDL `(DOMString or sequence<DOMString>)`: an iterable object is a
  // sequence, anything else one string. A subprotocol with a lone surrogate
  // is no token: the "SyntaxError" the other bad ones get.
  function protocolList(value) {
    let list = isIterable(value)
      ? sequence(value, "WebSocket", "protocols", toDOMString)
      : [toDOMString(value)]
    for (let protocol of list) {
      if (!protocol.isWellFormed())
        throw new DOMException(
          `WebSocket: invalid subprotocol: ${protocol.toWellFormed()}`,
          "SyntaxError",
        )
    }
    return list
  }

  // The second argument: the standard's protocols (a string or a
  // sequence of strings), or the flux options object { protocols, client },
  // an object that is not iterable.
  function secondArgument(value) {
    if (value === undefined) return { protocols: [], client: undefined }
    if (!isObject(value) || isIterable(value))
      return { protocols: protocolList(value), client: undefined }
    let protocols = value.protocols
    return {
      protocols: protocols === undefined || protocols === null ? [] : protocolList(protocols),
      client: value.client === null ? undefined : value.client,
    }
  }

  // The handle of a WebSocket, after its brand check. Set by the class's
  // static block: the field stays private.
  let handleOf

  class WebSocket extends EventTarget {
    #handle

    constructor(url, protocols = undefined) {
      required(arguments.length, 1, "WebSocket")
      super()
      let href = toUSV(url)
      let offer = secondArgument(protocols)
      // The connection holds this function (and so this socket) until it
      // closes; the socket holds only the native handle, no JS value.
      this.#handle = connect(href, offer.protocols, offer.client, (kind, a, b, c) =>
        deliver(this, kind, a, b, c),
      )
    }

    get url() {
      return handleOf(this, "WebSocket.url").url
    }

    get readyState() {
      return handleOf(this, "WebSocket.readyState").readyState
    }

    // The bytes sent and not yet written; a send after the close started
    // still counts.
    get bufferedAmount() {
      return handleOf(this, "WebSocket.bufferedAmount").bufferedAmount
    }

    // No extension is offered, so none is agreed on.
    get extensions() {
      handleOf(this, "WebSocket.extensions")
      return ""
    }

    get protocol() {
      return handleOf(this, "WebSocket.protocol").protocol
    }

    close(code = undefined, reason = undefined) {
      let handle = handleOf(this, "WebSocket.close")
      let clamped = code === undefined ? undefined : toClampedUnsignedShort(code)
      let text = reason === undefined ? undefined : toUSV(reason)
      handle.close(clamped, text)
    }

    // "blob" (the default) or "arraybuffer": the type a binary message
    // arrives as. Another value is ignored.
    get binaryType() {
      return handleOf(this, "WebSocket.binaryType").binaryType
    }

    set binaryType(value) {
      handleOf(this, "WebSocket.binaryType").binaryType = toDOMString(value)
    }

    send(data) {
      let handle = handleOf(this, "WebSocket.send")
      required(arguments.length, 1, "WebSocket.send")
      handle.send(data)
    }

    [INSPECT]() {
      let handle = handleOf(this, "WebSocket")
      return {
        url: handle.url,
        readyState: handle.readyState,
        protocol: handle.protocol,
        binaryType: handle.binaryType,
      }
    }

    static {
      let isSocket = (value) => #handle in value
      handleOf = (value, api) => {
        brand(value, isSocket, api)
        return value.#handle
      }
    }
  }

  defineEventHandlers(WebSocket.prototype, ["open", "error", "close", "message"])
  webIdl(WebSocket, "WebSocket")
  constants(WebSocket, { CONNECTING, OPEN, CLOSING, CLOSED })

  // An event of the connection, as the standard fires it: a trusted
  // dispatch at the socket. The error event is an ErrorEvent with the
  // reason (as Deno, Node and Bun fire it), where the standard has a bare
  // Event.
  function deliver(socket, kind, a, b, c) {
    switch (kind) {
      case "open":
        fire(socket, new Event("open"))
        break
      case "message":
        fire(
          socket,
          new MessageEvent("message", { data: a, origin: handleOf(socket, "WebSocket").origin }),
        )
        break
      case "error":
        fire(socket, new ErrorEvent("error", { message: a, error: new ErrorClass(a) }))
        break
      case "close":
        fire(socket, new CloseEvent("close", { code: a, reason: b, wasClean: c }))
        break
    }
  }

  return { WebSocket }
}

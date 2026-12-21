// The WebSocket client, against flux's own serve: an EventTarget with the
// standard's events, conversions and exceptions.
import { expect, test } from "flux:test"
import { file } from "flux:fs"
import { serve } from "flux:http"
import { listen, listenTls } from "flux:net"
import SERVER from "../../forge/src/tests/data/tls/server.pem" with { type: "text" }
import SERVER_KEY from "../../forge/src/tests/data/tls/server-key.pem" with { type: "text" }

const INSPECT_CUSTOM = Symbol.for("nodejs.util.inspect.custom")

/** The largest message a socket takes in or sends as a Blob: 64 MiB. */
const MESSAGE_MAX_BYTES = 64 * 1024 * 1024

/** A server that echoes text as `echo: <text>` and binary as it is. */
function echoServer() {
  return serve({
    port: 0,
    fetch(req, server) {
      if (server.upgrade(req)) return
      return "not a websocket"
    },
    websocket: {
      message(ws, message) {
        if (typeof message === "string") ws.send("echo: " + message)
        else ws.send(message)
      },
    },
  })
}

/** Resolve when `ws` fires `type` (once). */
function next<K extends keyof WebSocketEventMap>(
  ws: WebSocket,
  type: K,
): Promise<WebSocketEventMap[K]> {
  return new Promise((resolve) => ws.addEventListener(type, resolve, { once: true }))
}

/** The `name` of what `run` throws. */
function thrownName(run: () => unknown): string {
  try {
    run()
  } catch (error) {
    expect(error instanceof DOMException).toBe(true)
    return (error as DOMException).name
  }
  throw new Error("expected a throw")
}

test("a server send of a lone surrogate arrives as U+FFFD, as a string body does", async () => {
  let lone = String.fromCharCode(0xd800)
  let server = serve({
    port: 0,
    fetch(req, server) {
      if (server.upgrade(req)) return
      return "not a websocket"
    },
    websocket: {
      open(ws) {
        ws.send(`a${lone}b`)
      },
    },
  })
  try {
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/`)
    let message = await next(ws, "message")
    expect(message.data).toBe("a\ufffdb")
    ws.close()
    await next(ws, "close")
  } finally {
    server.close()
  }
})

test("backpressureLimit is a positive integer or Infinity", () => {
  for (let bad of [Number.NaN, "big", 0, -1, 1.5]) {
    expect(() =>
      serve({
        port: 0,
        fetch: () => "",
        websocket: { backpressureLimit: bad as number },
      }),
    ).toThrow("serve: websocket.backpressureLimit must be a positive integer or Infinity")
  }
  serve({ port: 0, fetch: () => "", websocket: { backpressureLimit: Infinity } }).close()
})

test("the client echoes text and binary and closes cleanly", async () => {
  let server = echoServer()
  try {
    let lines: string[] = []
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/chat`)
    lines.push(`connecting: ${ws.readyState} ${ws.url}`)
    await new Promise<void>((resolve) => {
      ws.onopen = () => {
        lines.push(`open: ${ws.readyState}`)
        ws.send("hello")
      }
      ws.onmessage = async (event) => {
        if (typeof event.data === "string") {
          lines.push(`text: ${event.data}`)
          ws.send(new Uint8Array([1, 2, 3]))
        } else {
          // A binary message is a Blob by default.
          let bytes = await (event.data as Blob).bytes()
          lines.push(
            `binary: ${event.data instanceof Blob} ${bytes.length} ${bytes[0]} ${bytes[2]}`,
          )
          ws.close(4100, "done")
        }
      }
      ws.onclose = (event) => {
        lines.push(`close: ${event.code} ${event.reason} ${event.wasClean} ${ws.readyState}`)
        resolve()
      }
    })
    expect(lines).toEqual([
      `connecting: 0 ws://127.0.0.1:${server.port}/chat`,
      "open: 1",
      "text: echo: hello",
      "binary: true 3 1 3",
      "close: 4100 done true 3",
    ])
  } finally {
    server.close()
  }
})

test("listeners and the handler property share one list, with Event instances", async () => {
  let server = echoServer()
  try {
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/`)
    let order: string[] = []
    let open = await next(ws, "open")
    expect(open instanceof Event).toBe(true)
    expect(open.isTrusted).toBe(true)
    ws.addEventListener("message", () => order.push("first"))
    ws.onmessage = () => order.push("handler")
    ws.addEventListener("message", (event) => {
      order.push("second")
      expect(event instanceof MessageEvent).toBe(true)
      expect(event.origin).toBe(`ws://127.0.0.1:${server.port}`)
      expect([event.lastEventId, event.source, event.ports.length]).toEqual(["", null, 0])
      expect(event.target).toBe(ws)
    })
    let message = next(ws, "message")
    ws.send("x")
    expect((await message).data).toBe("echo: x")
    expect(order).toEqual(["first", "handler", "second"])
    let closed = next(ws, "close")
    ws.close()
    let close = await closed
    expect(close instanceof CloseEvent).toBe(true)
    expect([close.code, close.wasClean]).toEqual([1000, true])
  } finally {
    server.close()
  }
})

test("binaryType gives a Blob by default and an ArrayBuffer when set", async () => {
  let server = echoServer()
  try {
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/`)
    expect(ws.binaryType).toBe("blob")
    await next(ws, "open")
    let blob = next(ws, "message")
    ws.send(new Uint8Array([7]))
    let data = (await blob).data as Blob
    expect(data instanceof Blob).toBe(true)
    expect([data.size, data.type]).toEqual([1, ""])
    ws.binaryType = "arraybuffer"
    // Another value is ignored, as for any enumeration attribute.
    ws.binaryType = "uint8array" as BinaryType
    expect(ws.binaryType).toBe("arraybuffer")
    let buffer = next(ws, "message")
    ws.send(new Uint8Array([8, 9]))
    let bytes = (await buffer).data as ArrayBuffer
    expect(bytes instanceof ArrayBuffer).toBe(true)
    expect([...new Uint8Array(bytes)]).toEqual([8, 9])
    ws.close()
    await next(ws, "close")
  } finally {
    server.close()
  }
})

test("send takes an ArrayBuffer, a view and Blobs, in the order of the calls", async () => {
  let server = echoServer()
  await file("ws-send.bin").write(new Uint8Array([20, 21, 22]))
  let onDisk = await file("ws-send.bin").blob()
  try {
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/`)
    ws.binaryType = "arraybuffer"
    await next(ws, "open")
    let received: string[] = []
    let done = new Promise<void>((resolve) => {
      ws.onmessage = (event) => {
        let data = event.data
        received.push(
          typeof data === "string" ? data : [...new Uint8Array(data as ArrayBuffer)].join(","),
        )
        if (data === "echo: end") resolve()
      }
    })
    ws.send(new Uint8Array([1]).buffer)
    ws.send(new DataView(new Uint8Array([0, 2, 3, 0]).buffer, 1, 2))
    ws.send(onDisk)
    ws.send(new Blob([new Uint8Array([4]), "5"]))
    ws.send(new Float32Array([1]).subarray(0, 0))
    // Anything else is its string.
    ws.send(6 as unknown as string)
    ws.send("end")
    await done
    expect(received).toEqual(["1", "2,3", "20,21,22", "4,53", "", "echo: 6", "echo: end"])
    ws.close()
    await next(ws, "close")
  } finally {
    server.close()
  }
})

test("bufferedAmount counts what is not yet written, and sends after the close", async () => {
  let server = echoServer()
  try {
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/`)
    expect(ws.bufferedAmount).toBe(0)
    await next(ws, "open")
    let echoes = new Promise<void>((resolve) => {
      let count = 0
      ws.onmessage = () => {
        count += 1
        if (count === 2) resolve()
      }
    })
    ws.send("abc")
    ws.send(new Blob(["de"]))
    expect(ws.bufferedAmount).toBe(5)
    // Both came back, so both were written.
    await echoes
    expect(ws.bufferedAmount).toBe(0)
    ws.close()
    expect(ws.readyState).toBe(WebSocket.CLOSING)
    // A send after the close started is dropped and still counted.
    ws.send("dropped")
    expect(ws.bufferedAmount).toBe(7)
    await next(ws, "close")
    expect(ws.bufferedAmount).toBe(7)
  } finally {
    server.close()
  }
})

test("a Blob larger than the message cap fails the connection", async () => {
  let server = echoServer()
  try {
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/`)
    await next(ws, "open")
    let lines: string[] = []
    ws.onerror = (event) => lines.push(`error: ${event.message}`)
    let closed = next(ws, "close")
    ws.send(new Blob([new Uint8Array(MESSAGE_MAX_BYTES + 1)]))
    expect(ws.readyState).toBe(WebSocket.CLOSING)
    let close = await closed
    lines.push(`close: ${close.code} ${close.wasClean}`)
    expect(lines).toEqual([
      `error: a Blob of ${MESSAGE_MAX_BYTES + 1} bytes is larger than the message cap of ${MESSAGE_MAX_BYTES} bytes`,
      "close: 1006 false",
    ])
  } finally {
    server.close()
  }
})

test("the url takes a URL object and maps http to ws", async () => {
  let server = echoServer()
  try {
    let ws = new WebSocket(new URL(`http://127.0.0.1:${server.port}/a/../b?q`))
    expect(ws.url).toBe(`ws://127.0.0.1:${server.port}/b?q`)
    await next(ws, "open")
    ws.close()
    await next(ws, "close")
  } finally {
    server.close()
  }
})

test("a refused connection reports an ErrorEvent and an unclean 1006 close", async () => {
  // A port nothing listens on: bind one and release it.
  let listener = await listen(0)
  let port = listener.localPort
  listener.close()

  let lines: string[] = []
  let ws = new WebSocket(`ws://127.0.0.1:${port}/`)
  await new Promise<void>((resolve) => {
    ws.onerror = (event) => {
      lines.push(
        `error: ${event instanceof ErrorEvent} ${typeof event.message} ${event.error instanceof Error}`,
      )
      expect(event.error.message).toBe(event.message)
    }
    ws.onclose = (event) => {
      lines.push(`close: ${event.code} ${event.wasClean} ${ws.readyState}`)
      resolve()
    }
  })
  expect(lines).toEqual(["error: true string true", "close: 1006 false 3"])
})

test("a wss:// server the built-in roots do not trust reports an error and a 1006 close", async () => {
  // A TLS server whose certificate is from the test CA: the handshake fails.
  let listener = await listenTls(0, { cert: SERVER, key: SERVER_KEY })
  listener[Symbol.asyncIterator]().next()
  let port = listener.localPort

  let lines: string[] = []
  let ws = new WebSocket(`wss://localhost:${port}/`)
  await new Promise<void>((resolve) => {
    ws.onerror = (event) =>
      lines.push(`error: ${event.message.includes("invalid peer certificate")}`)
    ws.onclose = (event) => {
      lines.push(`close: ${event.code} ${event.wasClean}`)
      resolve()
    }
  })
  expect(lines).toEqual(["error: true", "close: 1006 false"])
  listener.close()
})

test("the constructor throws a SyntaxError DOMException for a bad url", () => {
  for (let url of [
    "ftp://example.com/",
    "ws://",
    "wss://",
    "/relative",
    "ws://example.com/#",
    "ws://example.com/#x",
  ]) {
    expect(thrownName(() => new WebSocket(url))).toBe("SyntaxError")
  }
  expect(thrownName(() => new WebSocket("ws://127.0.0.1:1/", "a b"))).toBe("SyntaxError")
  // @ts-expect-error: the url is required.
  expect(() => new WebSocket()).toThrow(TypeError)
  // @ts-expect-error: a class, called without new.
  expect(() => WebSocket("ws://127.0.0.1:1/")).toThrow(TypeError)
})

test("send refuses a shared or a resizable buffer with a TypeError", async () => {
  let server = echoServer()
  try {
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/`)
    await next(ws, "open")
    let ResizableBuffer = ArrayBuffer as unknown as new (
      length: number,
      options: { maxByteLength: number },
    ) => ArrayBuffer
    let resizable = new ResizableBuffer(4, { maxByteLength: 8 })
    for (let data of [
      new Uint8Array(new SharedArrayBuffer(4)) as unknown as Uint8Array,
      resizable,
      new Uint8Array(resizable),
    ]) {
      expect(() => ws.send(data)).toThrow(TypeError)
    }
    expect(ws.bufferedAmount).toBe(0)
    ws.close()
    await next(ws, "close")
  } finally {
    server.close()
  }
})

test("send while connecting and the close arguments throw the standard's exceptions", async () => {
  let server = echoServer()
  try {
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/`)
    expect(thrownName(() => ws.send("too early"))).toBe("InvalidStateError")
    expect(ws.bufferedAmount).toBe(0)
    await next(ws, "open")
    expect(thrownName(() => ws.close(1001))).toBe("InvalidAccessError")
    expect(thrownName(() => ws.close(2999))).toBe("InvalidAccessError")
    // [Clamp]: a code past the range becomes 65535, which is refused too.
    expect(thrownName(() => ws.close(70000))).toBe("InvalidAccessError")
    expect(thrownName(() => ws.close(1000, "x".repeat(124)))).toBe("SyntaxError")
    expect(ws.readyState).toBe(WebSocket.OPEN)
    // 3000.4 is clamped to 3000.
    ws.close(3000.4, "bye")
    let close = await next(ws, "close")
    expect([close.code, close.reason]).toEqual([3000, "bye"])
  } finally {
    server.close()
  }
})

test("the class has the Web IDL shape and an inspect method", async () => {
  let server = echoServer()
  try {
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/`, [])
    expect(ws instanceof EventTarget).toBe(true)
    expect(Object.prototype.toString.call(ws)).toBe("[object WebSocket]")
    expect([WebSocket.CONNECTING, WebSocket.OPEN, ws.CLOSING, ws.CLOSED]).toEqual([0, 1, 2, 3])
    expect(ws.extensions).toBe("")
    expect(ws.protocol).toBe("")
    let inspectMethod = (ws as unknown as Record<symbol, () => object>)[INSPECT_CUSTOM]!
    let inspect = inspectMethod.call(ws)
    expect(inspect).toEqual({
      url: `ws://127.0.0.1:${server.port}/`,
      readyState: 0,
      protocol: "",
      binaryType: "blob",
    })
    let getter = Object.getOwnPropertyDescriptor(WebSocket.prototype, "url")!.get!
    expect(() => getter.call({})).toThrow(TypeError)
    await next(ws, "open")
    ws.close()
    await next(ws, "close")
  } finally {
    server.close()
  }
})

test("no message is delivered after close()", async () => {
  let server = serve({
    port: 0,
    fetch(req, server) {
      if (server.upgrade(req)) return
      return "not a websocket"
    },
    websocket: {
      open(ws) {
        ws.send("a")
        ws.send("b")
        ws.send("c")
      },
    },
  })
  try {
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/`)
    let received: string[] = []
    ws.onmessage = (event) => {
      received.push(event.data as string)
      ws.close()
    }
    await next(ws, "close")
    expect(received).toEqual(["a"])
  } finally {
    server.close()
  }
})

test("close() while connecting fails the connection: error, then close", async () => {
  let server = echoServer()
  try {
    let ws = new WebSocket(`ws://127.0.0.1:${server.port}/`)
    let lines: string[] = []
    ws.onopen = () => lines.push("open")
    ws.onerror = (event) => lines.push(`error: ${event.message}`)
    let closed = next(ws, "close")
    ws.close()
    expect(ws.readyState).toBe(WebSocket.CLOSING)
    let close = await closed
    lines.push(`close: ${close.code} ${close.wasClean} ${ws.readyState}`)
    expect(lines).toEqual(["error: closed before the connection was made", "close: 1006 false 3"])
  } finally {
    server.close()
  }
})

test("a subprotocol with a lone surrogate is a SyntaxError", () => {
  let url = "ws://127.0.0.1:1/"
  expect(thrownName(() => new WebSocket(url, "\uD800"))).toBe("SyntaxError")
  expect(thrownName(() => new WebSocket(url, ["chat", "a\uDC00"]))).toBe("SyntaxError")
  expect(thrownName(() => new WebSocket(url, { protocols: "\uD800" }))).toBe("SyntaxError")
})

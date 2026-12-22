// flux:http: serve and fetch against each other over loopback. Every test
// serves on port 0 and closes its server at the end.
import { expect, test } from "flux:test"
import { serve, type ServeOptions } from "flux:http"
import { type Conn, connect } from "flux:net"
import { serving } from "./common/helpers"

// The bounds the lifetime tests give a server: short, so a test that waits
// for one stays quick.
const SHORT_BOUND_MS = 200
// How long past a bound a close may come and still count as the bound's:
// loopback and a timer are late by milliseconds, not by this much.
const BOUND_SLACK_MS = 1500
// How much longer than the keep-alive bound a silent handler takes: well
// past it, so a bound that cut a request in flight would show.
const SILENT_HANDLER_FACTOR = 3
// A bound past what any clock reaches (and past a Rust Duration's range of
// milliseconds as seconds): no bound.
const TOO_LONG_MS = 1e22

// Open a raw connection to `server` and send `head` on it: half a request
// (a stalled peer), or a whole one.
async function rawPeer(port: number, head: string): Promise<Conn> {
  let conn = await connect("127.0.0.1", port)
  let writer = conn.writable.getWriter()
  await writer.write(head)
  writer.releaseLock()
  return conn
}

// A server whose handler reads the request body, and a peer whose request
// is in flight: its body never comes whole. Resolves once the handler has
// the request, so the server surely counts the connection.
async function stalledRequest(): Promise<{ server: ReturnType<typeof serve>; peer: Conn }> {
  let reached: () => void = () => {}
  let inHandler = new Promise<void>((resolve) => {
    reached = resolve
  })
  let server = serve({
    host: "127.0.0.1",
    port: 0,
    fetch: async (req) => {
      reached()
      return await req.text()
    },
  })
  let peer = await rawPeer(
    server.port,
    "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 10\r\n\r\nab",
  )
  await inHandler
  return { server, peer }
}

// Read `conn` until it ends; the text it got, and whether it ended within
// `ms` (false: the server still holds it open).
async function readToEnd(conn: Conn, ms: number): Promise<{ text: string; ended: boolean }> {
  let text = ""
  let decoder = new TextDecoder()
  let reader = conn.readable.getReader()
  let timer: ReturnType<typeof setTimeout> | undefined
  let timeout = new Promise<boolean>((resolve) => {
    timer = setTimeout(() => resolve(false), ms)
  })
  let ended = (async () => {
    try {
      for (;;) {
        let { done, value } = await reader.read()
        if (done) return true
        text += decoder.decode(value, { stream: true })
      }
    } catch {
      return true
    }
  })()
  let result = await Promise.race([ended, timeout])
  clearTimeout(timer)
  if (!result) conn.close()
  return { text, ended: result }
}

test("serve and fetch round trip", async () => {
  await serving(
    {
      async fetch(req) {
        if (req.url === "/json") return Response.json({ ok: true, where: req.url })
        if (req.url === "/custom") {
          return new Response("made", { status: 418, headers: { "X-Brewed-By": "flux" } })
        }
        if (req.url === "/echo") {
          let body = await req.text()
          return new Response(req.method + ":" + body + ":" + (req.headers.get("x-demo") || "none"))
        }
        return "hello"
      },
    },
    async (base) => {
      // A string return is a 200 text/plain.
      let r1 = await fetch(base + "/")
      expect([r1.status, r1.ok, r1.headers.get("content-type")]).toEqual([200, true, "text/plain"])
      expect(await r1.text()).toBe("hello")

      // Response.json is a 200 application/json, parsed back to an object.
      let r2 = await fetch(base + "/json")
      expect([r2.status, r2.headers.get("content-type")]).toEqual([200, "application/json"])
      expect(await r2.json()).toEqual({ ok: true, where: "/json" })

      // A custom status and header round-trip; 418 resolves to its canonical
      // reason phrase and ok is false (not 2xx).
      let r3 = await fetch(base + "/custom")
      expect([r3.status, r3.statusText, r3.ok, r3.headers.get("x-brewed-by")]).toEqual([
        418,
        "I'm a teapot",
        false,
        "flux",
      ])
      expect(await r3.text()).toBe("made")

      // A POST body and a request header reach the handler.
      let r4 = await fetch(base + "/echo", {
        method: "POST",
        body: "hi",
        headers: { "X-Demo": "abc" },
      })
      expect(await r4.text()).toBe("POST:hi:abc")

      // A Headers instance works as the headers option (its entries live in
      // Rust, so it must be recognized, not iterated as a plain object).
      let r5 = await fetch(base + "/echo", {
        method: "POST",
        body: "hi",
        headers: new Headers({ "X-Demo": "inst" }),
      })
      expect(await r5.text()).toBe("POST:hi:inst")
    },
  )
})

test("fetch rejects, and never throws, for a bad argument", async () => {
  // Rejected before any network activity, so no server is needed.
  await expect(fetch("http://127.0.0.1:9/", { headers: { "bad name": "x" } })).rejects.toThrow(
    TypeError,
  )
  await expect(fetch("/relative")).rejects.toThrow("invalid URL")
  await expect(fetch("http://127.0.0.1:9/", { body: "a GET has none" })).rejects.toThrow(TypeError)
  await expect((fetch as any)()).rejects.toThrow(TypeError)
})

test("serve returns a handle and stops", async () => {
  let server = serve({ port: 0, fetch: () => "up" })
  // The handle exposes Bun-like introspection: the port is the bound one,
  // the host is what we bind, the url is derived.
  expect(server.port).toBeGreaterThan(0)
  expect(server.host).toBe("0.0.0.0")
  expect(server.url).toBe(`http://0.0.0.0:${server.port}/`)
  let base = `http://127.0.0.1:${server.port}`

  let r1 = await fetch(base + "/")
  expect(r1.status).toBe(200)
  expect(await r1.text()).toBe("up")

  server.close()
  // Let the accept loop drop the listener and the connections drain.
  await new Promise<void>((r) => setTimeout(() => r(), 200))

  // After close() the listener is closed and the pooled keep-alive
  // connection was gracefully shut down, so a fresh dial is refused.
  await expect(fetch(base + "/").then((r) => r.text())).rejects.toThrow()
})

test("serve picks a free port when none is given", async () => {
  let server = serve({ host: "127.0.0.1", fetch: () => "up" })
  try {
    // The OS picks one, and the handle reports the real one.
    expect(server.port).not.toBe(0)
    expect(server.url).toBe(`http://127.0.0.1:${server.port}/`)
    let r = await fetch(server.url)
    expect(r.status).toBe(200)
    expect(await r.text()).toBe("up")
  } finally {
    server.close()
  }
})

test("serve honors the host", async () => {
  await serving({ host: "127.0.0.1", fetch: () => "up" }, async (base, server) => {
    // The configured host is reflected back, not the "0.0.0.0" default.
    expect(server.host).toBe("127.0.0.1")
    expect(server.url).toBe(`http://127.0.0.1:${server.port}/`)
    let r = await fetch(base + "/")
    expect(r.status).toBe(200)
    expect(await r.text()).toBe("up")
  })
})

test("serve routes a thrown or rejected fetch through error()", async () => {
  await serving(
    {
      fetch(req) {
        if (req.url === "/throw") throw new Error("boom")
        if (req.url === "/reject") return Promise.reject(new Error("async boom"))
        return "ok"
      },
      // Receives the thrown value; its returned Response (status included)
      // is sent instead of the default 500.
      error(err) {
        return new Response("handled: " + err.message, { status: 502 })
      },
    },
    async (base) => {
      // A sync throw routes through error(); the custom status passes through.
      let r1 = await fetch(base + "/throw")
      expect([r1.status, await r1.text()]).toEqual([502, "handled: boom"])
      // A rejected promise reaches error() the same way.
      let r2 = await fetch(base + "/reject")
      expect([r2.status, await r2.text()]).toEqual([502, "handled: async boom"])
      // A successful request is untouched by error().
      let r3 = await fetch(base + "/")
      expect([r3.status, await r3.text()]).toEqual([200, "ok"])
    },
  )
})

test("serve answers a thrown fetch with a 500 without error()", async () => {
  await serving(
    {
      fetch() {
        throw new Error("nope")
      },
    },
    async (base) => {
      let r = await fetch(base + "/")
      expect([r.status, await r.text()]).toEqual([500, "Internal Server Error"])
    },
  )
})

test("serve passes the server handle to fetch", async () => {
  await serving(
    {
      host: "127.0.0.1",
      // The second arg is the Server handle: the same introspection as the
      // value serve() returned.
      fetch: (_req, srv) => srv.url + " port=" + srv.port,
    },
    async (base, server) => {
      let r = await fetch(base + "/")
      expect(await r.text()).toBe(`http://127.0.0.1:${server.port}/ port=${server.port}`)
    },
  )
})

test("serve routes", async () => {
  await serving(
    {
      routes: {
        "/": () => "root",
        "/version": Response.json({ v: 1 }), // static Response
        "/users/me": () => "me", // exact beats :id
        "/users/:id": (req) => "user " + req.params.id, // path param
        "/files/*": () => "wild", // trailing wildcard
      },
      fetch: (req) => "fallback " + req.url,
    },
    async (base) => {
      expect(await (await fetch(base + "/")).text()).toBe("root")
      // A static Response keeps its content type and body across requests.
      let v = await fetch(base + "/version")
      expect(v.headers.get("content-type")).toBe("application/json")
      expect(await v.json()).toEqual({ v: 1 })
      // The exact "/users/me" wins over "/users/:id".
      expect(await (await fetch(base + "/users/me")).text()).toBe("me")
      // :id is captured into req.params.
      expect(await (await fetch(base + "/users/42")).text()).toBe("user 42")
      // "/files/*" matches the remaining segments.
      expect(await (await fetch(base + "/files/a/b/c")).text()).toBe("wild")
      // An unmatched path falls through to fetch.
      expect(await (await fetch(base + "/nope")).text()).toBe("fallback /nope")
    },
  )
})

test("serve decodes route params", async () => {
  await serving(
    {
      routes: {
        "/users/:id": (req) => req.params.id!,
        "/files/:name": (req) => req.params.name!,
      },
    },
    async (base) => {
      // %20 is a space.
      expect(await (await fetch(base + "/users/john%20doe")).text()).toBe("john doe")
      // %2F stays inside the param value; still one segment matching :name.
      expect(await (await fetch(base + "/files/a%2Fb")).text()).toBe("a/b")
    },
  )
})

test("serve answers an unmatched route with a 404 without fetch", async () => {
  await serving({ routes: { "/hit": () => "hit" } }, async (base) => {
    let r1 = await fetch(base + "/hit")
    expect([r1.status, await r1.text()]).toEqual([200, "hit"])
    let r2 = await fetch(base + "/miss")
    expect([r2.status, await r2.text()]).toEqual([404, "Not Found"])
  })
})

test("serve keeps its valid routes beside one that is not valid text", async () => {
  // A lone surrogate has no UTF-8 form; that route is skipped, and the
  // routes beside it still answer.
  await serving({ routes: { "/\uD800": () => "bad", "/ok": () => "ok" } }, async (base) => {
    expect(await (await fetch(base + "/ok")).text()).toBe("ok")
  })
})

test("serve routes per method", async () => {
  // A route value can be a per-method object; the request method picks the
  // handler, and an unlisted method is a 405 with an Allow header.
  await serving(
    {
      routes: {
        "/api": {
          GET: () => "got",
          POST: () => "posted",
        },
      },
    },
    async (base) => {
      expect(await (await fetch(base + "/api")).text()).toBe("got")
      expect(await (await fetch(base + "/api", { method: "POST" })).text()).toBe("posted")
      // An unlisted method is a 405 with Allow listing the registered
      // methods in order.
      let d = await fetch(base + "/api", { method: "DELETE" })
      expect([d.status, d.headers.get("allow"), await d.text()]).toEqual([
        405,
        "GET, POST",
        "Method Not Allowed",
      ])
    },
  )
})

async function* chunks() {
  yield "Hello, "
  yield "streamed "
  yield "world"
}

test("serve streams an async iterable body", async () => {
  // A handler can return a Response whose body is an async generator; each
  // yielded chunk is streamed to the client (chunked transfer encoding).
  await serving(
    {
      fetch() {
        return new Response(chunks(), { headers: { "Content-Type": "text/plain" } })
      },
    },
    async (base) => {
      let r = await fetch(base + "/")
      expect(r.headers.get("content-type")).toBe("text/plain")
      // The client reassembles the streamed chunks into the full body.
      expect(await r.text()).toBe("Hello, streamed world")
    },
  )
})

test("serve receives a streamed request body", async () => {
  // fetch can stream a request body from an async generator; the server
  // collects the chunked body and sees the full payload.
  async function* parts() {
    yield "strea"
    yield "med "
    yield "request"
  }
  await serving(
    {
      async fetch(req) {
        return new Response(req.method + ":" + (await req.text()))
      },
    },
    async (base) => {
      let r = await fetch(base + "/upload", { method: "POST", body: parts() })
      expect(await r.text()).toBe("POST:streamed request")
    },
  )
})

test("fetch iterates a streamed response body", async () => {
  // The server streams a chunked response; the client consumes it lazily by
  // iterating `response.body` (an async iterable of Uint8Array chunks),
  // reassembling the payload as the chunks arrive.
  await serving(
    {
      fetch() {
        return new Response(chunks())
      },
    },
    async (base) => {
      let r = await fetch(base + "/")
      let dec = new TextDecoder()
      let text = ""
      for await (let chunk of r.body!) {
        text += dec.decode(chunk, { stream: true })
      }
      text += dec.decode()
      expect(text).toBe("Hello, streamed world")
    },
  )
})

test("serve iterates a streamed request body", async () => {
  // The client streams a request body; the server reads it incrementally by
  // iterating `req.body` (an async iterable of Uint8Array chunks) rather
  // than the framework buffering the whole upload up front.
  async function* parts() {
    yield "incre"
    yield "mental "
    yield "upload"
  }
  await serving(
    {
      async fetch(req) {
        let dec = new TextDecoder()
        let text = ""
        for await (let chunk of req.body!) {
          text += dec.decode(chunk, { stream: true })
        }
        text += dec.decode()
        return new Response("got:" + text)
      },
    },
    async (base) => {
      let r = await fetch(base + "/upload", { method: "POST", body: parts() })
      expect(await r.text()).toBe("got:incremental upload")
    },
  )
})

test("a lone surrogate in a string body or a string chunk is sent as U+FFFD", async () => {
  let lone = String.fromCharCode(0xd800)
  async function* chunked() {
    yield `a${lone}`
    yield "b"
  }
  await serving(
    {
      routes: {
        "/text": () => `x${lone}y`,
        "/chunks": () => new Response(chunked()),
      },
    },
    async (base) => {
      expect(await (await fetch(`${base}/text`)).text()).toBe("x\ufffdy")
      expect(await (await fetch(`${base}/chunks`)).text()).toBe("a\ufffdb")
    },
  )
})

test("a Response no reply can carry is a 500", async () => {
  await serving({ fetch: () => Response.error() }, async (base) => {
    expect((await fetch(base)).status).toBe(500)
  })
})

// A getter of the options that throws throws out of serve(), as Web IDL's
// dictionary conversion does: the handler is not read as absent.
test("a throwing option getter throws out of serve", () => {
  let options = {
    port: 0,
    get fetch(): never {
      throw new Error("fetch getter")
    },
  }
  expect(() => serve(options as unknown as ServeOptions)).toThrow("fetch getter")
})

test("close resolves with what it dropped: nothing on a server at rest", async () => {
  let server = serve({ host: "127.0.0.1", port: 0, fetch: () => "up" })
  expect(await (await fetch(server.url)).text()).toBe("up")
  // The pooled keep-alive connection ends on the close's own ask.
  expect(await server.close()).toEqual({ dropped: 0 })
})

test("close lets a request in flight finish", async () => {
  let server = serve({
    host: "127.0.0.1",
    port: 0,
    fetch: () =>
      new Promise<string>((resolve) => setTimeout(() => resolve("late"), SHORT_BOUND_MS)),
  })
  let answer = fetch(server.url).then((r) => r.text())
  // Let the request reach the handler before the close.
  await new Promise<void>((resolve) => setTimeout(resolve, SHORT_BOUND_MS / 2))
  let closed = server.close()
  expect(await answer).toBe("late")
  expect(await closed).toEqual({ dropped: 0 })
})

test("close drops a stalled peer at its bound, and says so", async () => {
  let { server, peer } = await stalledRequest()
  let started = Date.now()
  expect(await server.close({ timeoutMs: SHORT_BOUND_MS })).toEqual({ dropped: 1 })
  expect(Date.now() - started).toBeLessThan(SHORT_BOUND_MS + BOUND_SLACK_MS)
  expect((await readToEnd(peer, BOUND_SLACK_MS)).ended).toBe(true)
})

test("a second close pulls the deadline in, and returns the same promise", async () => {
  let { server, peer } = await stalledRequest()
  let started = Date.now()
  let first = server.close({ timeoutMs: Infinity })
  let second = server.close({ timeoutMs: 0 })
  expect(second).toBe(first)
  expect(await first).toEqual({ dropped: 1 })
  expect(Date.now() - started).toBeLessThan(BOUND_SLACK_MS)
  peer.close()
})

test("headersTimeoutMs closes a connection whose headers never end", async () => {
  await serving({ headersTimeoutMs: SHORT_BOUND_MS, fetch: () => "up" }, async (_, server) => {
    let started = Date.now()
    let peer = await rawPeer(server.port, "GET / HTTP/1.1\r\nHost: x\r\n")
    let { ended } = await readToEnd(peer, SHORT_BOUND_MS + BOUND_SLACK_MS)
    expect(ended).toBe(true)
    expect(Date.now() - started).toBeGreaterThanOrEqual(SHORT_BOUND_MS)
    // A request whose headers come whole is served.
    expect(await (await fetch(server.url)).text()).toBe("up")
  })
})

test("keepAliveTimeoutMs closes an idle connection but never a request in flight", async () => {
  let silent = SHORT_BOUND_MS * SILENT_HANDLER_FACTOR
  await serving(
    {
      keepAliveTimeoutMs: SHORT_BOUND_MS,
      fetch: (req) =>
        req.url === "/silent"
          ? new Promise<string>((resolve) => setTimeout(() => resolve("patient"), silent))
          : "up",
    },
    async (_, server) => {
      // A whole request, answered; the connection then idles out.
      let idle = await rawPeer(server.port, "GET / HTTP/1.1\r\nHost: x\r\n\r\n")
      let { text, ended } = await readToEnd(idle, SHORT_BOUND_MS + BOUND_SLACK_MS)
      expect(ended).toBe(true)
      expect(text.endsWith("up")).toBe(true)
      // A handler silent for three bounds is still answered.
      let slow = await rawPeer(server.port, "GET /silent HTTP/1.1\r\nHost: x\r\n\r\n")
      let answer = await readToEnd(slow, silent + SHORT_BOUND_MS + BOUND_SLACK_MS)
      expect(answer.text.endsWith("patient")).toBe(true)
    },
  )
})

test("a bad bound is a TypeError", async () => {
  // null is no bound: only an absent (undefined) one takes the default.
  for (let bad of [0, -1, Number.NaN, "100", null]) {
    expect(() => serve({ port: 0, headersTimeoutMs: bad as any, fetch: () => "" })).toThrow(
      TypeError,
    )
    expect(() => serve({ port: 0, keepAliveTimeoutMs: bad as any, fetch: () => "" })).toThrow(
      TypeError,
    )
  }
  let server = serve({ host: "127.0.0.1", port: 0, fetch: () => "" })
  for (let bad of [-1, Number.NaN, "100", null]) {
    expect(() => server.close({ timeoutMs: bad as any })).toThrow(TypeError)
  }
  // Options that are no object: our own message, not a conversion error.
  expect(() => server.close(5 as any)).toThrow("close: the options must be an object")
  expect(await server.close(null as any)).toEqual({ dropped: 0 })
})

test("a bound too long for any clock is no bound, as Infinity", async () => {
  let server = serve({
    host: "127.0.0.1",
    port: 0,
    headersTimeoutMs: TOO_LONG_MS,
    keepAliveTimeoutMs: TOO_LONG_MS,
    fetch: () => "up",
  })
  expect(await (await fetch(server.url)).text()).toBe("up")
  server.close()
  let { server: stalledServer, peer } = await stalledRequest()
  let closed = stalledServer.close({ timeoutMs: TOO_LONG_MS })
  // No deadline: only the force ends the wait.
  let early = await Promise.race([
    closed.then(() => "closed"),
    new Promise<string>((resolve) => setTimeout(() => resolve("waiting"), SHORT_BOUND_MS)),
  ])
  expect(early).toBe("waiting")
  stalledServer.close({ timeoutMs: 0 })
  expect(await closed).toEqual({ dropped: 1 })
  peer.close()
})

test("keepAliveTimeoutMs: Infinity keeps an idle connection, whatever the header bound", async () => {
  await serving(
    { headersTimeoutMs: SHORT_BOUND_MS, keepAliveTimeoutMs: Infinity, fetch: () => "up" },
    async (_, server) => {
      let peer = await rawPeer(server.port, "")
      let { ended } = await readToEnd(peer, SHORT_BOUND_MS * SILENT_HANDLER_FACTOR)
      expect(ended).toBe(false)
    },
  )
})

test("a stalled pipelined head is cut at headersTimeoutMs, even with keepAliveTimeoutMs: Infinity", async () => {
  await serving(
    { headersTimeoutMs: SHORT_BOUND_MS, keepAliveTimeoutMs: Infinity, fetch: () => "up" },
    async (_, server) => {
      // A whole request and half of the next one, in one write.
      let peer = await rawPeer(
        server.port,
        "GET / HTTP/1.1\r\nHost: x\r\n\r\nGET / HTTP/1.1\r\nHost:",
      )
      let { text, ended } = await readToEnd(peer, SHORT_BOUND_MS + BOUND_SLACK_MS)
      expect(ended).toBe(true)
      expect(text.endsWith("up")).toBe(true)
    },
  )
})

// fetch as a client: through a createHttpClient client that trusts a
// private CA, presents a client certificate, or pins the server's key (the
// server is a flux:net listenTls answering one HTTP/1.1 request per
// connection, on loopback, with the forge fixtures); and against a
// flux:http server, the input forms, network errors, header bytes, bodies,
// redirects and the read cap.
import { expect, test } from "flux:test"
import { createHttpClient, serve, setHostLimit, type ServeOptions } from "flux:http"
import { serving } from "./common/helpers"
import { type Conn, listenTls, type Listener } from "flux:net"
import CA from "../../forge/src/tests/data/tls/ca.pem" with { type: "text" }
import SERVER from "../../forge/src/tests/data/tls/server.pem" with { type: "text" }
import SERVER_KEY from "../../forge/src/tests/data/tls/server-key.pem" with { type: "text" }
import CLIENT from "../../forge/src/tests/data/tls/client.pem" with { type: "text" }
import CLIENT_KEY from "../../forge/src/tests/data/tls/client-key.pem" with { type: "text" }
import CLIENT_PIN from "../../forge/src/tests/data/tls/client.pin" with { type: "text" }
import SELF_SIGNED from "../../forge/src/tests/data/tls/self-signed.pem" with { type: "text" }
import SELF_SIGNED_KEY from "../../forge/src/tests/data/tls/self-signed-key.pem" with { type: "text" }
import SELF_SIGNED_PIN from "../../forge/src/tests/data/tls/self-signed.pin" with { type: "text" }

let enc = new TextEncoder()

// Answer each connection's request with "ok", plus the client's key as a
// header, then close it.
async function respond(conn: Conn) {
  let reader = conn.readable.getReader()
  await reader.read()
  reader.releaseLock()
  let writer = conn.writable.getWriter()
  let head = `HTTP/1.1 200 OK\r\ncontent-length: 2\r\nx-peer-key: ${conn.peerKey ?? "none"}\r\nconnection: close\r\n\r\n`
  await writer.write(enc.encode(head + "ok"))
  await writer.close()
}

// An HTTPS server on 127.0.0.1 that answers every request, and its URL.
async function httpsServer(
  opts: Parameters<typeof listenTls>[1],
): Promise<{ url: string; listener: Listener }> {
  let listener = await listenTls(0, { ...opts, host: "127.0.0.1", alpn: ["http/1.1"] })
  ;(async () => {
    for await (let conn of listener) respond(conn).catch(() => conn.close())
  })()
  return { url: `https://127.0.0.1:${listener.localPort}/`, listener }
}

test("a client with caCerts reaches a private-CA server, plain fetch does not", async () => {
  let { url, listener } = await httpsServer({ cert: SERVER, key: SERVER_KEY })
  let client = createHttpClient({ caCerts: [CA] })
  let res = await fetch(url, { client })
  expect(res.status).toBe(200)
  expect(await res.text()).toBe("ok")
  await expect(fetch(url)).rejects.toThrow("invalid peer certificate")
  client.close()
  listener.close()
})

test("mutual TLS presents the client certificate", async () => {
  let { url, listener } = await httpsServer({ cert: SERVER, key: SERVER_KEY, caCerts: [CA] })
  let client = createHttpClient({ caCerts: [CA], cert: CLIENT, key: CLIENT_KEY })
  let res = await fetch(url, { client })
  expect(res.headers.get("x-peer-key")).toBe(CLIENT_PIN)
  await res.text()
  client.close()
  listener.close()
})

test("a pin trusts a self-signed server by its key, and a wrong pin rejects", async () => {
  let { url, listener } = await httpsServer({ cert: SELF_SIGNED, key: SELF_SIGNED_KEY })
  let pinned = createHttpClient({ pin: SELF_SIGNED_PIN })
  expect(await (await fetch(url, { client: pinned })).text()).toBe("ok")
  let wrong = createHttpClient({ pin: CLIENT_PIN })
  await expect(fetch(url, { client: wrong })).rejects.toThrow("does not match the pin")
  pinned.close()
  wrong.close()
  listener.close()
})

test("a closed client rejects the fetch", async () => {
  let client = createHttpClient()
  client.close()
  await expect(fetch("https://127.0.0.1:1/", { client })).rejects.toThrow(
    "the HttpClient is closed",
  )
})

test("the options are checked when the client is made", () => {
  expect(() => createHttpClient({ pin: "abc" })).toThrow(
    "createHttpClient: pin must be 64 hex characters",
  )
  expect(() => createHttpClient({ caCerts: ["not a pem"] })).toThrow("createHttpClient: caCerts")
})

test("a client that is no HttpClient rejects the fetch", async () => {
  await expect(fetch("https://127.0.0.1:1/", { client: {} as any })).rejects.toThrow(
    "client must be an HttpClient",
  )
})

// -- fetch against a flux:http server: the input forms, network errors,
// header bytes, bodies, redirects and the read cap --

// What every redirect test is served: `/hop/<n>` redirects (302) to
// `/hop/<n - 1>`, `/hop/0` answers, `/loop` redirects to itself, `/see-other`
// (303) and `/temporary` (307) lead to `/echo`, which answers with the
// request it got.
async function redirecting(req: Request): Promise<Response> {
  let path = new URL(req.url, "http://base").pathname
  let hop = path.match(/^\/hop\/(\d+)$/)
  if (hop) {
    let n = Number(hop[1])
    if (n === 0) return new Response("arrived")
    return new Response(null, { status: 302, headers: { location: `/hop/${n - 1}` } })
  }
  if (path === "/loop") return new Response(null, { status: 302, headers: { location: "/loop" } })
  if (path === "/see-other")
    return new Response(null, { status: 303, headers: { location: "/echo" } })
  if (path === "/temporary")
    return new Response(null, { status: 307, headers: { location: "/echo" } })
  if (path === "/echo") {
    let body = await req.text()
    return new Response(`${req.method}:${body}:${req.headers.get("content-type")}`)
  }
  return new Response("not found", { status: 404 })
}

test("fetch takes a URL, a Request, and a Request with an init", async () => {
  await serving(
    {
      fetch: async (req) =>
        new Response(`${req.method} ${new URL(req.url, "http://base").pathname}`),
    },
    async (base) => {
      expect(await (await fetch(new URL("/from-url", base))).text()).toBe("GET /from-url")
      let request = new Request(`${base}/from-request`, { method: "PUT", body: "x" })
      expect(await (await fetch(request)).text()).toBe("PUT /from-request")
      expect(request.bodyUsed).toBe(true)
      let other = new Request(`${base}/with-init`)
      expect(await (await fetch(other, { method: "DELETE" })).text()).toBe("DELETE /with-init")
    },
  )
})

test("a refused connection is a TypeError", async () => {
  await expect(fetch("http://127.0.0.1:1/")).rejects.toThrow(TypeError)
})

test("a Latin-1 header value crosses the wire both ways", async () => {
  await serving(
    {
      fetch: (req) =>
        new Response(req.headers.get("x-sent") ?? "none", { headers: { "x-back": "caf\u00e9" } }),
    },
    async (base) => {
      let res = await fetch(base, { headers: { "x-sent": "na\u00efve" } })
      expect(res.headers.get("x-back")).toBe("caf\u00e9")
      expect(await res.text()).toBe("na\u00efve")
    },
  )
})

test("a 204 has a null body, and a streamed body clones", async () => {
  await serving(
    {
      fetch: (req) => {
        if (req.url.endsWith("/none")) return new Response(null, { status: 204 })
        return new Response(
          (async function* () {
            yield "part one, "
            yield "part two"
          })() as any,
        )
      },
    },
    async (base) => {
      let none = await fetch(`${base}/none`)
      expect([none.status, none.body, none.type]).toEqual([204, null, "basic"])
      let streamed = await fetch(`${base}/stream`)
      let copy = streamed.clone()
      expect(await streamed.text()).toBe("part one, part two")
      expect(await copy.text()).toBe("part one, part two")
    },
  )
})

test("a redirect chain is followed and reported", async () => {
  await serving({ fetch: redirecting }, async (base) => {
    let res = await fetch(`${base}/hop/3`)
    expect([res.status, res.redirected, res.url]).toEqual([200, true, `${base}/hop/0`])
    expect(await res.text()).toBe("arrived")
    let direct = await fetch(`${base}/hop/0`)
    expect(direct.redirected).toBe(false)
    await direct.text()
  })
})

test("a 303 after a POST arrives as a GET without a body", async () => {
  await serving({ fetch: redirecting }, async (base) => {
    let res = await fetch(`${base}/see-other`, { method: "POST", body: "payload" })
    expect(await res.text()).toBe("GET::null")
  })
})

test("a 307 sends a bytes body again and refuses a stream body", async () => {
  await serving({ fetch: redirecting }, async (base) => {
    let res = await fetch(`${base}/temporary`, { method: "POST", body: "again" })
    expect(await res.text()).toBe("POST:again:text/plain;charset=UTF-8")
    let stream = new ReadableStream({
      start(c) {
        c.enqueue(new TextEncoder().encode("streamed"))
        c.close()
      },
    })
    await expect(fetch(`${base}/temporary`, { method: "POST", body: stream })).rejects.toThrow(
      TypeError,
    )
  })
})

test("redirect: error rejects, manual gives the redirect itself", async () => {
  await serving({ fetch: redirecting }, async (base) => {
    await expect(fetch(`${base}/hop/1`, { redirect: "error" })).rejects.toThrow(TypeError)
    let manual = await fetch(`${base}/hop/2`, { redirect: "manual" })
    expect([manual.status, manual.headers.get("location"), manual.redirected]).toEqual([
      302,
      "/hop/1",
      false,
    ])
  })
})

test("a redirect loop rejects after twenty hops", async () => {
  let hits = 0
  await serving(
    {
      fetch: (req) => {
        hits++
        return redirecting(req)
      },
    },
    async (base) => {
      await expect(fetch(`${base}/loop`)).rejects.toThrow("more than 20 redirects")
    },
  )
  expect(hits).toBe(21)
})

test("an Authorization header does not reach another origin", async () => {
  await serving(
    { fetch: (req) => new Response(req.headers.get("authorization") ?? "none") },
    async (other) => {
      await serving(
        { fetch: () => new Response(null, { status: 302, headers: { location: `${other}/` } }) },
        async (base) => {
          let res = await fetch(base, { headers: { authorization: "Bearer secret" } })
          expect(res.redirected).toBe(true)
          expect(await res.text()).toBe("none")
        },
      )
    },
  )
})

test("the read cap holds with a Content-Length and chunked", async () => {
  await serving(
    {
      fetch: (req) => {
        if (req.url.endsWith("/sized")) return new Response("0123456789")
        return new Response(
          (async function* () {
            yield "01234"
            yield "56789"
          })() as any,
        )
      },
    },
    async (base) => {
      await expect((await fetch(`${base}/sized`)).text({ maxBytes: 5 })).rejects.toThrow(
        "maxBytes (5 bytes)",
      )
      await expect((await fetch(`${base}/chunked`)).bytes({ maxBytes: 7 })).rejects.toThrow(
        TypeError,
      )
      expect(await (await fetch(`${base}/chunked`)).text({ maxBytes: Infinity })).toBe("0123456789")
      await expect((await fetch(`${base}/sized`)).text({ maxBytes: -1 })).rejects.toThrow(
        "maxBytes must be",
      )
    },
  )
})

test("the default cap is 64 MiB", async () => {
  const CHUNK = 1024 * 1024
  const DEFAULT_CAP_CHUNKS = 64
  await serving(
    {
      fetch: () =>
        new Response(
          (async function* () {
            for (let i = 0; i < DEFAULT_CAP_CHUNKS; i++) yield new Uint8Array(CHUNK)
            yield new Uint8Array(1)
          })() as any,
        ),
    },
    async (base) => {
      let res = await fetch(base)
      await expect(res.arrayBuffer()).rejects.toThrow(
        `maxBytes (${DEFAULT_CAP_CHUNKS * CHUNK} bytes)`,
      )
    },
  )
})

test("the read cap holds for a request in a handler", async () => {
  await serving(
    {
      fetch: async (req) => {
        try {
          return new Response(await req.text({ maxBytes: 3 }))
        } catch (e) {
          return new Response(`${(e as Error).name}: ${(e as Error).message}`, { status: 413 })
        }
      },
    },
    async (base) => {
      let res = await fetch(base, { method: "POST", body: "too long" })
      expect(res.status).toBe(413)
      expect(await res.text()).toBe(
        "TypeError: Request.text: the body is larger than maxBytes (3 bytes)",
      )
    },
  )
})

let sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

test("an abort after the headers errors the body with the reason", async () => {
  await serving(
    {
      fetch: () =>
        new Response(
          (async function* () {
            yield "first"
            await sleep(1000)
            yield "late"
          })() as any,
        ),
    },
    async (base) => {
      let read = new AbortController()
      let res = await fetch(base, { signal: read.signal })
      read.abort("stop reading")
      await expect(res.text()).rejects.toBe("stop reading")

      let streamed = new AbortController()
      let other = await fetch(base, { signal: streamed.signal })
      let reader = other.body!.getReader()
      await reader.read()
      streamed.abort("stop streaming")
      await expect(reader.read()).rejects.toBe("stop streaming")
    },
  )
})

test("redirect: error refuses a redirect without a Location too", async () => {
  await serving({ fetch: () => new Response(null, { status: 302 }) }, async (base) => {
    await expect(fetch(base, { redirect: "error" })).rejects.toThrow(TypeError)
    expect((await fetch(base)).status).toBe(302)
  })
})

test("a redirect to a URL with credentials is refused", async () => {
  await serving(
    {
      fetch: (req) => {
        let host = req.headers.get("host")
        return new Response(null, { status: 302, headers: { location: `http://user:pw@${host}/` } })
      },
    },
    async (base) => {
      await expect(fetch(base)).rejects.toThrow("credentials")
    },
  )
})

test("a gzip body is decoded, and the read cap holds on the decoded size", async () => {
  // Kilobytes of one letter compress to a few dozen bytes.
  const PLAIN_BYTES = 4096
  let plain = "a".repeat(PLAIN_BYTES)
  let coded = new Response(new Response(plain).body!.pipeThrough(new CompressionStream("gzip")))
  let gzipped = await coded.bytes()
  await serving(
    { fetch: () => new Response(gzipped, { headers: { "content-encoding": "gzip" } }) },
    async (base) => {
      expect(await (await fetch(base)).text()).toBe(plain)
      await expect((await fetch(base)).text({ maxBytes: PLAIN_BYTES - 1 })).rejects.toThrow(
        "maxBytes",
      )
    },
  )
})

// `hex` as bytes.
function unhex(hex: string): Uint8Array {
  return new Uint8Array(hex.match(/../g)!.map((pair) => parseInt(pair, 16)))
}

// "hello brotli" coded `br`, and 64 MiB of zero bytes coded `br` (54
// bytes), both by the brotli command-line tool.
const BR_HELLO = "8f058068656c6c6f2062726f746c6903"
const BR_ZEROS_64_MIB =
  "cfffff7ff82700e2b14020f7fe9ffffffff04f00c4610180eefd3fffffffe19f0088c32200ddfb7ffeffffc33f0110870500baf7ff03"

test("a br body is decoded alone and in a list, br is offered, and the read cap holds on the decoded size", async () => {
  // A cap far below the bomb's 64 MiB: the read stops there.
  const CAP_BYTES = 1 << 20
  let gzipOverBr = await new Response(
    new Response(unhex(BR_HELLO)).body!.pipeThrough(new CompressionStream("gzip")),
  ).bytes()
  await serving(
    {
      fetch: (req) => {
        let path = new URL(req.url, "http://base").pathname
        if (path === "/listed")
          return new Response(gzipOverBr, { headers: { "content-encoding": "br, gzip" } })
        let body = unhex(path === "/bomb" ? BR_ZEROS_64_MIB : BR_HELLO)
        return new Response(body, {
          headers: {
            "content-encoding": "br",
            "x-offered": req.headers.get("accept-encoding") ?? "",
          },
        })
      },
    },
    async (base) => {
      let res = await fetch(base)
      expect(res.headers.get("x-offered")).toBe("gzip, deflate, br")
      expect(await res.text()).toBe("hello brotli")
      // Coded br, then gzip: gzip comes off first.
      expect(await (await fetch(`${base}/listed`)).text()).toBe("hello brotli")
      await expect((await fetch(`${base}/bomb`)).bytes({ maxBytes: CAP_BYTES })).rejects.toThrow(
        `maxBytes (${CAP_BYTES} bytes)`,
      )
    },
  )
})

test("an unread body frees its slot when it is cancelled or collected", async () => {
  // How long a fetch may wait for the one slot: far longer than a free slot
  // takes, far shorter than a held one would (forever).
  const SLOT_WAIT_MS = 3000
  await serving({ fetch: () => new Response("unread") }, async (base) => {
    setHostLimit(1, base)
    try {
      let first = await fetch(base)
      await first.body!.cancel()
      // An unread response nothing holds is collected, and its slot goes.
      let unread = async () => {
        await fetch(base, { signal: AbortSignal.timeout(SLOT_WAIT_MS) })
      }
      await unread()
      let last = await fetch(base, { signal: AbortSignal.timeout(SLOT_WAIT_MS) })
      expect(await last.text()).toBe("unread")
    } finally {
      setHostLimit(Infinity, base)
    }
  })
})

// A body that streams "first", then waits a second before "late".
function slowBody() {
  return new Response(
    (async function* () {
      yield "first"
      await sleep(1000)
      yield "late"
    })() as any,
  )
}

test("an abort reaches both branches of a clone, and a body read through .body", async () => {
  await serving({ fetch: slowBody }, async (base) => {
    let reason = new Error("stop")
    let ac = new AbortController()
    let res = await fetch(base, { signal: ac.signal })
    let copy = res.clone()
    ac.abort(reason)
    await expect(res.text()).rejects.toBe(reason)
    await expect(copy.text()).rejects.toBe(reason)

    let other = new AbortController()
    let streamed = await fetch(base, { signal: other.signal })
    streamed.body
    other.abort(reason)
    await expect(streamed.text()).rejects.toBe(reason)
  })
})

test("a stream body that errors rejects text() with its own error", async () => {
  let failure = new RangeError("the source broke")
  let errored = new ReadableStream({
    start(c) {
      c.error(failure)
    },
  })
  await expect(new Response(errored).text()).rejects.toBe(failure)
})

test("a corrupt or cut-short coded body is a TypeError, the same through .body", async () => {
  let plain = "x".repeat(4096)
  let gzipped = await new Response(
    new Response(plain).body!.pipeThrough(new CompressionStream("gzip")),
  ).bytes()
  let cut = gzipped.slice(0, gzipped.length >> 1)
  let corrupt = new Uint8Array([0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255, 1, 2, 3, 4])
  let cases: [Uint8Array, string][] = [
    [cut, "gzip"],
    [corrupt, "gzip"],
    [enc.encode("not brotli"), "br"],
    [unhex(BR_HELLO).slice(0, 8), "br"],
  ]
  for (let [body, coding] of cases) {
    await serving(
      { fetch: () => new Response(body, { headers: { "content-encoding": coding } }) },
      async (base) => {
        let viaText = await (await fetch(base)).text().catch((e) => e)
        expect(viaText).toBeInstanceOf(TypeError)
        let viaBody: unknown
        try {
          for await (let _ of (await fetch(base)).body!) {
          }
        } catch (e) {
          viaBody = e
        }
        expect(viaBody).toBeInstanceOf(TypeError)
        expect((viaBody as Error).message).toBe((viaText as Error).message)
      },
    )
  }
})

test("HEAD, 204 and an empty body with a Content-Encoding", async () => {
  await serving(
    {
      fetch: (req) => {
        if (new URL(req.url, "http://base").pathname === "/none")
          return new Response(null, { status: 204, headers: { "content-encoding": "gzip" } })
        return new Response(new Uint8Array(0), { headers: { "content-encoding": "gzip" } })
      },
    },
    async (base) => {
      expect((await fetch(base, { method: "HEAD" })).body).toBeNull()
      expect((await fetch(`${base}/none`)).body).toBeNull()
      expect(await (await fetch(base)).text()).toBe("")
    },
  )
})

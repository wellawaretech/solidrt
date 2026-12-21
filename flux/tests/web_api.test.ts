// The Fetch types (Headers, Request, Response and their bodies) in
// isolation, with no server involved, as the Fetch standard defines them.
// TextEncoder and TextDecoder are text.test.ts.
import { expect, test } from "flux:test"

// -- Headers --

test("Headers are case-insensitive and multi-valued", () => {
  let h = new Headers({ "Content-Type": "text/plain", "X-A": "1" })
  expect(h.get("content-type")).toBe("text/plain")
  expect(h.get("X-A")).toBe("1")
  expect(h.has("x-a")).toBe(true)
  expect(h.has("nope")).toBe(false)
  h.set("X-A", "2")
  expect(h.get("x-a")).toBe("2")
  h.append("X-A", "3")
  expect(h.get("x-a")).toBe("2, 3")
  h.delete("x-a")
  expect(h.get("x-a")).toBeNull()
})

test("Headers take a sequence of pairs, a record and another Headers", () => {
  let fromPairs = new Headers([
    ["B", "2"],
    ["a", "1"],
  ])
  expect([...fromPairs]).toEqual([
    ["a", "1"],
    ["b", "2"],
  ])
  let fromIterable = new Headers(new Map([["x-m", "map"]]))
  expect(fromIterable.get("x-m")).toBe("map")
  let copy = new Headers(fromPairs)
  fromPairs.set("a", "changed")
  expect(copy.get("a")).toBe("1")
  // A pair of another length is a TypeError.
  expect(() => new Headers([["a", "1", "2"]] as any)).toThrow(TypeError)
  expect(() => new Headers([["a"]] as any)).toThrow("2 items")
  expect(() => new Headers(null as any)).toThrow(TypeError)
})

test("Headers iterate sorted with repeated names combined, set-cookie apart", () => {
  let h = new Headers()
  h.append("z-last", "1")
  h.append("Set-Cookie", "a=1")
  h.append("x-dup", "one")
  h.append("set-cookie", "b=2")
  h.append("x-dup", "two")
  expect([...h.keys()]).toEqual(["set-cookie", "set-cookie", "x-dup", "z-last"])
  expect([...h.values()]).toEqual(["a=1", "b=2", "one, two", "1"])
  expect([...h.entries()][2]).toEqual(["x-dup", "one, two"])
  expect(h.getSetCookie()).toEqual(["a=1", "b=2"])
  expect(h.get("set-cookie")).toBe("a=1, b=2")
  let seen: string[] = []
  h.forEach((value, name, headers) => {
    seen.push(`${name}=${value}`)
    expect(headers).toBe(h)
  })
  expect(seen).toEqual(["set-cookie=a=1", "set-cookie=b=2", "x-dup=one, two", "z-last=1"])
  expect(Object.prototype.toString.call(h.entries())).toBe("[object Headers Iterator]")
})

test("Header values are stringified, trimmed and checked", () => {
  // @ts-expect-error a number value is stringified, as Web IDL converts it
  let h = new Headers({ "content-length": 5 })
  expect(h.get("content-length")).toBe("5")
  h.set("x-space", "  padded \t")
  expect(h.get("x-space")).toBe("padded")
  expect(() => h.set("x-bad", "a\nb")).toThrow(TypeError)
  expect(() => h.set("bad name", "v")).toThrow("is not a valid header name")
  expect(() => h.append("x-euro", "\u20ac")).toThrow(TypeError)
  expect(() => new Headers({ "a\u0000b": "1" })).toThrow(TypeError)
  expect(() => h.get("bad name")).toThrow(TypeError)
  // Latin-1 is a header value.
  h.set("x-latin", "caf\u00e9")
  expect(h.get("x-latin")).toBe("caf\u00e9")
})

// -- Response --

test("a Response carries status, headers and body", async () => {
  let r = new Response("hello", { status: 201, statusText: "Created", headers: { "X-T": "v" } })
  expect([r.status, r.statusText, r.ok, r.type, r.redirected, r.url]).toEqual([
    201,
    "Created",
    true,
    "default",
    false,
    "",
  ])
  expect(r.headers.get("x-t")).toBe("v")
  expect(r.headers.get("content-type")).toBe("text/plain;charset=UTF-8")
  expect(await r.text()).toBe("hello")
})

test("a Response status is checked as the standard says", () => {
  expect(() => new Response("x", { status: 199 })).toThrow(RangeError)
  expect(() => new Response("x", { status: 600 })).toThrow(RangeError)
  expect(() => new Response("x", { status: "abc" as any })).toThrow(RangeError)
  expect(new Response("x", { status: "404" as any }).status).toBe(404)
  expect(() => new Response("x", { status: 204 })).toThrow(TypeError)
  expect(new Response(null, { status: 204 }).body).toBeNull()
  expect(() => new Response("x", { statusText: "bad\nline" })).toThrow(TypeError)
})

test("a Response without a body has a null body", async () => {
  let r = new Response()
  expect([r.status, r.ok, r.body, r.bodyUsed]).toEqual([200, true, null, false])
  expect(await r.text()).toBe("")
  expect(r.bodyUsed).toBe(false)
})

test("Response.json, Response.error and Response.redirect", async () => {
  let json = Response.json({ a: 1, b: "two" })
  expect([json.status, json.headers.get("content-type")]).toEqual([200, "application/json"])
  expect(await json.json()).toEqual({ a: 1, b: "two" })
  expect(() => Response.json(undefined)).toThrow(TypeError)

  let error = Response.error()
  expect([error.type, error.status, error.body, error.ok]).toEqual(["error", 0, null, false])

  let moved = Response.redirect("http://h.test/next", 301)
  expect([moved.status, moved.headers.get("location"), moved.body]).toEqual([
    301,
    "http://h.test/next",
    null,
  ])
  expect(Response.redirect(new URL("http://h.test/a")).status).toBe(302)
  expect(() => Response.redirect("http://h.test/", 200)).toThrow(RangeError)
  expect(() => Response.redirect("/relative")).toThrow(TypeError)
})

test("a Response clone reads twice, a used one does not clone", async () => {
  let r = new Response("twice")
  let copy = r.clone()
  expect(await r.text()).toBe("twice")
  expect(await copy.text()).toBe("twice")
  expect(r.bodyUsed).toBe(true)
  expect(() => r.clone()).toThrow(TypeError)
  await expect(r.text()).rejects.toThrow("the body is already used")
})

test("bodyUsed follows a read through the stream", async () => {
  let r = new Response(
    new ReadableStream({
      start(c) {
        c.enqueue(new Uint8Array([104, 105]))
        c.close()
      },
    }),
  )
  expect(r.bodyUsed).toBe(false)
  let reader = r.body!.getReader()
  await expect(r.text()).rejects.toThrow("locked")
  await reader.read()
  expect(r.bodyUsed).toBe(true)
  // The same stream object on every read.
  expect(r.body).toBe(r.body)
})

test("text() decodes invalid UTF-8 to the replacement character", async () => {
  expect(await new Response(new Uint8Array([0x68, 0xff, 0x69])).text()).toBe("h\ufffdi")
  expect(await new Response(new Uint8Array([0xef, 0xbb, 0xbf, 0x6f, 0x6b])).text()).toBe("ok")
})

test("the read cap: maxBytes rejects a larger body, Infinity reads it", async () => {
  let r = new Response("12345")
  await expect(r.text({ maxBytes: 4 })).rejects.toThrow("maxBytes (4 bytes)")
  let ok = new Response("12345")
  expect(await ok.text({ maxBytes: Infinity })).toBe("12345")
  let bad = new Response("x")
  await expect(bad.text({ maxBytes: 0 })).rejects.toThrow(TypeError)
  await expect(new Response("x").bytes({ maxBytes: 1.5 })).rejects.toThrow("maxBytes must be")
  // A stream body stops at the cap and is cancelled.
  let cancelled = false
  let stream = new ReadableStream({
    pull(c) {
      c.enqueue(new Uint8Array(3))
    },
    cancel() {
      cancelled = true
    },
  })
  await expect(new Response(stream).arrayBuffer({ maxBytes: 10 })).rejects.toThrow(TypeError)
  expect(cancelled).toBe(true)
})

// -- Request --

test("a Request normalizes the six known methods only", async () => {
  let req = new Request("http://x/y", { method: "post", body: "data", headers: { "X-H": "h" } })
  expect([req.method, req.url]).toEqual(["POST", "http://x/y"])
  expect(req.headers.get("x-h")).toBe("h")
  expect(await req.text()).toBe("data")
  expect(new Request("http://x/", { method: "patch" }).method).toBe("patch")
  expect(new Request("http://x/", { method: "Options" }).method).toBe("OPTIONS")
  expect(() => new Request("http://x/", { method: "TRACE" })).toThrow(TypeError)
  expect(() => new Request("http://x/", { method: "bad method" })).toThrow(TypeError)
})

test("a Request checks its URL and its body", () => {
  expect(() => new Request("/relative")).toThrow("invalid URL")
  expect(() => new Request("http://user:pw@x/")).toThrow("credentials")
  expect(() => new Request("http://x/", { body: "b" })).toThrow(TypeError)
  expect(() => new Request("http://x/", { method: "HEAD", body: "b" })).toThrow(TypeError)
  expect(new Request("http://x/").body).toBeNull()
  expect([new Request("http://x/").cache, new Request("http://x/").redirect]).toEqual([
    "default",
    "follow",
  ])
  expect(new Request("http://x/", { cache: "no-store", redirect: "manual" }).redirect).toBe(
    "manual",
  )
  expect(() => new Request("http://x/", { cache: "only-if-cached" as any })).toThrow(TypeError)
  expect(() => new Request("http://x/", { redirect: "sometimes" as any })).toThrow(TypeError)
})

test("a Request takes the init members it does not act on, and checks them", () => {
  let request = new Request("http://x/", {
    mode: "cors",
    credentials: "include",
    referrer: "about:client",
    referrerPolicy: "no-referrer",
    integrity: "",
    keepalive: true,
    priority: "high",
    window: null,
  })
  expect(request.url).toBe("http://x/")
  expect(new Request("http://x/", { referrer: "", referrerPolicy: "" }).url).toBe("http://x/")
  expect(new Request("http://x/", { referrer: "https://a.test/page" }).url).toBe("http://x/")
  let invalid: [RequestInit, string][] = [
    [{ mode: "navigate" }, "navigate"],
    [{ mode: "bogus" as any }, "is not a valid mode"],
    [{ credentials: "always" as any }, "is not a valid credentials"],
    [{ referrerPolicy: "never" as any }, "is not a valid referrerPolicy"],
    [{ priority: "urgent" as any }, "is not a valid priority"],
    [{ referrer: "/relative" }, "not an absolute URL"],
    [{ window: {} as any }, "window must be null"],
    // flux does not check integrity metadata: asking for a check throws.
    [{ integrity: "sha256-abc" }, "integrity is not checked by flux"],
    [{ mode: "no-cors", method: "PUT" }, "no-cors request's method must be GET, HEAD or POST"],
    [
      { mode: "no-cors", method: "POST", body: new ReadableStream(), duplex: "half" },
      "no-cors request cannot have a stream body",
    ],
    [
      { method: "POST", keepalive: true, body: new ReadableStream(), duplex: "half" },
      "keepalive request cannot have a stream body",
    ],
  ]
  for (let [init, message] of invalid) {
    expect(() => new Request("http://x/", init)).toThrow(TypeError)
    expect(() => new Request("http://x/", init)).toThrow(message)
  }
  expect(new Request("http://x/", { method: "POST", keepalive: true, body: "bytes" }).method).toBe(
    "POST",
  )
  expect(new Request("http://x/", { mode: "no-cors", method: "POST", body: "b" }).method).toBe(
    "POST",
  )
})

test("a Request derived from another keeps its keepalive flag and its no-cors mode", async () => {
  let keepalive = new Request("http://x/", { keepalive: true })
  let stream = { method: "POST", body: new ReadableStream(), duplex: "half" } as RequestInit
  expect(() => new Request(keepalive, stream)).toThrow(
    "keepalive request cannot have a stream body",
  )
  expect(() => new Request(keepalive.clone(), stream)).toThrow(
    "keepalive request cannot have a stream body",
  )
  // The init's own keepalive wins over the input's.
  expect(new Request(keepalive, { ...stream, keepalive: false }).method).toBe("POST")

  let noCors = new Request("http://x/", { mode: "no-cors" })
  expect(() => new Request(noCors, { method: "DELETE" })).toThrow("no-cors request's method")
  expect(() => new Request(noCors, stream)).toThrow("no-cors request cannot have a stream body")
  expect(new Request(noCors, { mode: "cors", method: "DELETE" }).method).toBe("DELETE")
  // An input request's stream body under a no-cors init.
  let streamed = new Request("http://x/", stream)
  expect(() => new Request(streamed, { mode: "no-cors" })).toThrow(
    "no-cors request cannot have a stream body",
  )
  await fetch("http://127.0.0.1:1/", { integrity: "sha256-abc" }).then(
    () => {
      throw new Error("Expected the fetch to reject")
    },
    (error: Error) => expect(error.message).toContain("integrity is not checked by flux"),
  )
})

test("a Request takes a URL object and another Request", async () => {
  let fromUrl = new Request(new URL("http://h.test/p?q=1"))
  expect(fromUrl.url).toBe("http://h.test/p?q=1")
  let base = new Request("http://h.test/a", {
    method: "PUT",
    body: "moved",
    headers: { "x-a": "1" },
  })
  let derived = new Request(base, { headers: { "x-b": "2" } })
  expect([
    derived.method,
    derived.url,
    derived.headers.get("x-a"),
    derived.headers.get("x-b"),
  ]).toEqual(["PUT", "http://h.test/a", null, "2"])
  expect(await derived.text()).toBe("moved")
  expect(base.bodyUsed).toBe(true)
  expect(() => new Request(base)).toThrow(TypeError)
})

test("Request.signal is the request's own and follows the given one", () => {
  let controller = new AbortController()
  let req = new Request("http://x/", { signal: controller.signal })
  expect(req.signal).not.toBe(controller.signal)
  expect(req.signal).toBe(req.signal)
  let clone = req.clone()
  expect(req.signal.aborted).toBe(false)
  controller.abort("stop")
  expect([req.signal.aborted, req.signal.reason]).toEqual([true, "stop"])
  expect(clone.signal.aborted).toBe(true)
  let plain = new Request("http://x/")
  expect(plain.signal).toBeInstanceOf(AbortSignal as any)
  expect(plain.signal.aborted).toBe(false)
})

// -- Body types --

test("every BufferSource is a body", async () => {
  let bytes = (r: Response) => r.bytes().then((b) => Array.from(b))
  expect(await bytes(new Response(new Uint8Array([1, 2]).buffer))).toEqual([1, 2])
  expect(await bytes(new Response(new DataView(new Uint8Array([3, 4, 5]).buffer, 1, 2)))).toEqual([
    4, 5,
  ])
  expect(await bytes(new Response(new Uint16Array([0x0102])))).toEqual([2, 1])
  expect(new Response(new Uint8Array(1)).headers.get("content-type")).toBeNull()
})

test("a URLSearchParams body is form-urlencoded", async () => {
  let r = new Response(new URLSearchParams({ a: "1", b: "x y" }))
  expect(r.headers.get("content-type")).toBe("application/x-www-form-urlencoded;charset=UTF-8")
  expect(await r.text()).toBe("a=1&b=x+y")
  let given = new Request("http://x/", {
    method: "POST",
    body: new URLSearchParams("q=1"),
    headers: { "content-type": "text/custom" },
  })
  expect(given.headers.get("content-type")).toBe("text/custom")
})

test("a value outside BodyInit is stringified", async () => {
  // @ts-expect-error an object is no BodyInit; Web IDL stringifies it
  expect(await new Response({ a: 1 }).text()).toBe("[object Object]")
  // @ts-expect-error a number is no BodyInit; Web IDL stringifies it
  expect(await new Response(123).text()).toBe("123")
})

test("an async iterable is a body (a flux extension)", async () => {
  async function* chunks() {
    yield "a"
    yield new Uint8Array([98])
  }
  expect(await new Response(chunks() as any).text()).toBe("ab")
})

test("a buffered body iterates as one chunk", async () => {
  let dec = new TextDecoder()
  let chunks: string[] = []
  for await (let c of new Response("buffered body").body!) {
    chunks.push(c instanceof Uint8Array ? dec.decode(c) : typeof c)
  }
  expect(chunks).toEqual(["buffered body"])
  let empty = 0
  for await (let _ of new Response("").body!) empty++
  expect(empty).toBe(0)
})

test("the ArrayBuffer transfer family is removed", () => {
  let names = ["transfer", "transferToImmutable", "transferToFixedLength"]
  expect(
    names.map(
      (n) => (ArrayBuffer.prototype as unknown as Record<string, unknown>)[n] === undefined,
    ),
  ).toEqual([true, true, true])
  let buf = new ArrayBuffer(4)
  new Uint8Array(buf)[0] = 7
  expect(buf.byteLength).toBe(4)
  expect(new Uint8Array(buf)[0]).toBe(7)
})

test("the classes print their state", () => {
  const KEY = Symbol.for("nodejs.util.inspect.custom")
  let response = new Response("x", { status: 202 }) as any
  expect(response[KEY]()).toMatchObject({ status: 202, type: "default", bodyUsed: false })
  let request = new Request("http://x/", { method: "PUT", body: "b" }) as any
  expect(request[KEY]()).toMatchObject({ method: "PUT", url: "http://x/", cache: "default" })
  let headers = new Headers([
    ["a", "1"],
    ["set-cookie", "x"],
    ["set-cookie", "y"],
  ]) as any
  expect(headers[KEY]()).toEqual({ a: "1", "set-cookie": ["x", "y"] })
})

test("the Fetch types are constructors only, and carry their tags", () => {
  expect(() => (Headers as any)()).toThrow(TypeError)
  expect(() => (Request as any)("http://x/")).toThrow(TypeError)
  expect(() => (Response as any)()).toThrow(TypeError)
  // Another constructor as the receiver is no `new` of this class either.
  expect(() => (Headers as any).call(Object)).toThrow(TypeError)
  expect(() => (Request as any).call(Function, "http://x/")).toThrow(TypeError)
  let tag = (value: unknown) => Object.prototype.toString.call(value)
  expect(tag(new Headers())).toBe("[object Headers]")
  expect(tag(new Request("http://x/"))).toBe("[object Request]")
  expect(tag(new Response())).toBe("[object Response]")
  expect(tag(new ReadableStream())).toBe("[object ReadableStream]")
  expect(tag(new WritableStream())).toBe("[object WritableStream]")
  expect(tag(new TransformStream())).toBe("[object TransformStream]")
  expect(tag(new ReadableStream().getReader())).toBe("[object ReadableStreamDefaultReader]")
  // A subclass keeps working.
  class Mine extends Headers {}
  expect(new Mine([["a", "1"]]).get("a")).toBe("1")
})

test("a record init with a symbol key throws", () => {
  expect(() => new Headers({ [Symbol("s")]: "x" } as any)).toThrow(TypeError)
  expect(() => new Headers({ a: "1", x: "a\u0001b" })).toThrow(TypeError)
})

test("a lone surrogate converts as Web IDL says", async () => {
  let lone = String.fromCharCode(0xd800)
  expect(new Request(`http://a.test/${lone}`).url).toBe("http://a.test/%EF%BF%BD")
  expect(() => new Headers({ x: lone })).toThrow(TypeError)
  await expect(fetch("http://127.0.0.1:9/", { headers: { x: lone } })).rejects.toThrow(TypeError)
  await expect(fetch(`http://127.0.0.1:9/`, { method: lone })).rejects.toThrow(TypeError)
})

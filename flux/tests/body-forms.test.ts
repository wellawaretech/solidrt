// Blob and FormData as bodies, and blob() and formData() as readers: an
// upload to a flux:http server read back with req.formData(), a Blob body's
// type and Content-Length as the server sees them, urlencoded forms both
// ways, and the bounds of formData() (maxBytes and maxParts).
import { expect, test } from "flux:test"
import { type ServeOptions } from "flux:http"
import { rejection, serving } from "./common/helpers"

// The default part bound of formData() (FORM_DATA_MAX_PARTS in forge).
const DEFAULT_MAX_PARTS = 1000

// A form's entries as plain values: text as it is, a File as its name,
// type and text.
async function described(form: FormData): Promise<unknown[]> {
  let out: unknown[] = []
  for (let [name, value] of form) {
    if (typeof value === "string") out.push([name, value])
    else out.push([name, { name: value.name, type: value.type, text: await value.text() }])
  }
  return out
}

// A server that echoes what it got: the body's bytes, and the request's
// content headers in x- headers.
let echo: ServeOptions = {
  routes: {
    "/echo": async (req: Request) => {
      let bytes = await req.bytes()
      return new Response(bytes, {
        headers: {
          "x-content-type": req.headers.get("content-type") ?? "",
          "x-content-length": req.headers.get("content-length") ?? "",
          "x-chunked": String(req.headers.has("transfer-encoding")),
        },
      })
    },
    "/form": async (req: Request) => Response.json(await described(await req.formData())),
    "/again": () => new Response(null, { status: 307, headers: { location: "/echo" } }),
    "/blob": () => new Response(new Blob(["one ", "two"], { type: "text/x-joined" })),
  },
}

test("a FormData upload is read back by the server's formData()", async () => {
  await serving(echo, async (base) => {
    let form = new FormData()
    form.append("title", "a\nb")
    form.append("doc", new File(["file text"], "doc.txt", { type: "text/plain" }))
    form.append("raw", new Blob([new Uint8Array([0x68, 0x69])]))
    let response = await fetch(`${base}/form`, { method: "POST", body: form })
    expect(await response.json()).toEqual([
      ["title", "a\r\nb"],
      ["doc", { name: "doc.txt", type: "text/plain", text: "file text" }],
      ["raw", { name: "blob", type: "application/octet-stream", text: "hi" }],
    ])
    // The body is multipart with a boundary, and has a length.
    let echoed = await fetch(`${base}/echo`, { method: "POST", body: form })
    let type = echoed.headers.get("x-content-type") ?? ""
    expect(type.startsWith("multipart/form-data; boundary=")).toBe(true)
    expect(Number(echoed.headers.get("x-content-length"))).toBe((await echoed.bytes()).length)
    expect(echoed.headers.get("x-chunked")).toBe("false")
  })
})

test("a Blob body is sent with its type and a Content-Length", async () => {
  await serving(echo, async (base) => {
    let blob = new Blob(["part one, ", "part two"], { type: "text/x-parts" })
    let response = await fetch(`${base}/echo`, { method: "POST", body: blob })
    expect(response.headers.get("x-content-type")).toBe("text/x-parts")
    expect(response.headers.get("x-content-length")).toBe(String(blob.size))
    expect(response.headers.get("x-chunked")).toBe("false")
    expect(await response.text()).toBe("part one, part two")
    // A Blob without a type sends no Content-Type of its own.
    let untyped = await fetch(`${base}/echo`, { method: "POST", body: new Blob(["x", "y"]) })
    expect(untyped.headers.get("x-content-type")).toBe("")
    // A Content-Type the request names is kept.
    let named = await fetch(`${base}/echo`, {
      method: "POST",
      body: blob,
      headers: { "content-type": "application/x-mine" },
    })
    expect(named.headers.get("x-content-type")).toBe("application/x-mine")
  })
})

test("a server answers with a Blob, with a Content-Length", async () => {
  await serving(echo, async (base) => {
    let response = await fetch(`${base}/blob`)
    expect(response.headers.get("content-length")).toBe("7")
    expect(response.headers.get("content-type")).toBe("text/x-joined")
    let blob = await response.blob()
    expect(blob.type).toBe("text/x-joined")
    expect(await blob.text()).toBe("one two")
  })
})

test("a 307 sends a Blob body again", async () => {
  await serving(echo, async (base) => {
    let blob = new Blob(["resent ", "body"])
    let response = await fetch(`${base}/again`, { method: "POST", body: blob })
    expect(response.redirected).toBe(true)
    expect(await response.text()).toBe("resent body")
  })
})

test("a urlencoded form is sent and read both ways", async () => {
  await serving(echo, async (base) => {
    let response = await fetch(`${base}/form`, {
      method: "POST",
      body: new URLSearchParams("a=1&b=x+y&a=%C3%A9"),
    })
    expect(await response.json()).toEqual([
      ["a", "1"],
      ["b", "x y"],
      ["a", "\u00e9"],
    ])
  })
  let local = new Response("k=v&k=w", {
    headers: { "content-type": "application/x-www-form-urlencoded" },
  })
  expect((await local.formData()).getAll("k")).toEqual(["v", "w"])
})

test("a FormData Response reads back as the same entries", async () => {
  let form = new FormData()
  form.append("t", "text")
  form.append("f", new File(["\u00e9"], 'f".txt', { type: "Text/Plain" }))
  let response = new Response(form)
  expect(response.headers.get("content-type")?.startsWith("multipart/form-data; boundary=")).toBe(
    true,
  )
  expect(await described(await response.formData())).toEqual([
    ["t", "text"],
    ["f", { name: 'f".txt', type: "text/plain", text: "\u00e9" }],
  ])
  // A Request reads one as well.
  let request = new Request("http://x/", { method: "POST", body: form })
  expect((await request.formData()).get("t")).toBe("text")
})

test("blob() has the Content-Type's MIME type, and shares a Blob body", async () => {
  let blob = await new Response("<p>", {
    headers: { "content-type": "Text/HTML; Charset=UTF-8" },
  }).blob()
  expect(blob.type).toBe("text/html;charset=UTF-8")
  expect(await blob.text()).toBe("<p>")
  expect((await new Response(new Uint8Array([1])).blob()).type).toBe("")
  let source = new Blob(["shared"], { type: "a/b" })
  let response = new Response(source)
  let read = await response.blob()
  expect(read.type).toBe("a/b")
  expect(await read.text()).toBe("shared")
  expect(response.bodyUsed).toBe(true)
  expect(await rejection(() => response.blob())).toBeInstanceOf(TypeError)
  expect((await new Response(null).blob()).size).toBe(0)
})

test("formData() on another type is a TypeError", async () => {
  let error = await rejection(() =>
    new Response("x", { headers: { "content-type": "text/plain" } }).formData(),
  )
  expect(error).toBeInstanceOf(TypeError)
  expect(error.message).toContain("Response.formData")
  let noBoundary = new Response("x", { headers: { "content-type": "multipart/form-data" } })
  expect(await rejection(() => noBoundary.formData())).toBeInstanceOf(TypeError)
  let malformed = new Response("--b\r\nnonsense", {
    headers: { "content-type": "multipart/form-data; boundary=b" },
  })
  expect(await rejection(() => malformed.formData())).toBeInstanceOf(TypeError)
})

test("formData() stops at maxParts", async () => {
  let form = new FormData()
  for (let i = 0; i <= DEFAULT_MAX_PARTS; i++) form.append(`n${i}`, "v")
  let error = await rejection(() => new Response(form).formData())
  expect(error).toBeInstanceOf(TypeError)
  expect(error.message).toContain(`maxParts (${DEFAULT_MAX_PARTS})`)
  expect(
    [...(await new Response(form).formData({ maxParts: DEFAULT_MAX_PARTS + 1 })).keys()].length,
  ).toBe(DEFAULT_MAX_PARTS + 1)
  expect([...(await new Response(form).formData({ maxParts: Infinity })).keys()].length).toBe(
    DEFAULT_MAX_PARTS + 1,
  )
  let small = new FormData()
  small.append("a", "1")
  small.append("b", "2")
  let given = await rejection(() => new Response(small).formData({ maxParts: 1 }))
  expect(given.message).toContain("maxParts (1)")
  // The same bound on a urlencoded form.
  let params = new URLSearchParams("a=1&b=2&c=3")
  let urlencoded = await rejection(() => new Response(params).formData({ maxParts: 2 }))
  expect(urlencoded).toBeInstanceOf(TypeError)
  expect(urlencoded.message).toContain("maxParts (2)")
})

test("formData() and blob() stop at maxBytes", async () => {
  let form = new FormData()
  form.append("a", "x".repeat(100))
  let error = await rejection(() => new Response(form).formData({ maxBytes: 50 }))
  expect(error).toBeInstanceOf(TypeError)
  expect(error.message).toContain("maxBytes (50 bytes)")
  let blob = await rejection(() => new Response(new Blob(["0123456789"])).blob({ maxBytes: 4 }))
  expect(blob).toBeInstanceOf(TypeError)
  expect(blob.message).toContain("maxBytes (4 bytes)")
  expect(await (await new Response("abc").blob({ maxBytes: 3 })).text()).toBe("abc")
})

test("a bad read option is a TypeError", async () => {
  for (let options of [
    { maxParts: 0 },
    { maxParts: -1 },
    { maxParts: 1.5 },
    { maxParts: "2" },
    { maxBytes: 0 },
  ]) {
    let error = await rejection(() => new Response(new FormData()).formData(options as any))
    expect(error).toBeInstanceOf(TypeError)
  }
  expect(await rejection(() => new Response("x").blob({ maxBytes: -1 }))).toBeInstanceOf(TypeError)
  expect(await rejection(() => new Response("x").blob(5 as any))).toBeInstanceOf(TypeError)
  // maxParts is formData()'s only: another reader ignores it.
  expect(await new Response("x").text({ maxParts: "bad" } as any)).toBe("x")
})

test("a body that is a shared or a resizable buffer is a TypeError, as Web IDL converts BodyInit", async () => {
  let ResizableBuffer = ArrayBuffer as unknown as new (
    length: number,
    options: { maxByteLength: number },
  ) => ArrayBuffer
  let resizable = new ResizableBuffer(4, { maxByteLength: 8 })
  let refused = [
    new Uint8Array(new SharedArrayBuffer(4)) as unknown as Uint8Array,
    new DataView(new SharedArrayBuffer(4)) as unknown as DataView,
    resizable,
    new Uint8Array(resizable),
  ]
  for (let body of refused) {
    expect(() => new Response(body)).toThrow(TypeError)
    expect(() => new Request("http://x/", { method: "POST", body })).toThrow(TypeError)
    expect(
      await rejection(() => fetch("http://127.0.0.1:1/", { method: "POST", body })),
    ).toBeInstanceOf(TypeError)
  }
  // A SharedArrayBuffer itself is no BufferSource: the union takes it as a
  // string.
  let shared = new SharedArrayBuffer(4) as unknown as BodyInit
  expect(await new Response(shared).text()).toBe("[object SharedArrayBuffer]")
})

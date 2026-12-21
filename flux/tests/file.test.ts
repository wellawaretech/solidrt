// file(path): text()/bytes()/json()/exists()/stat()/write()/remove().
// Bodies are read from disk on each call (re-readable, unlike a Response).
// Each test lays its fixture down with file(path).write() in the sandbox,
// then reads it back.
import { expect, test } from "flux:test"
import { file } from "flux:fs"
import { rejection, serving } from "./common/helpers"

test("reads text and exposes the path and the name", async () => {
  await file("hello.txt").write("hello world")
  let f = file("hello.txt")
  expect(f.path).toBe("hello.txt")
  expect(f.name).toBe("hello.txt")
  expect(await f.text()).toBe("hello world")
  expect(file("some/dir/notes.md").name).toBe("notes.md")
})

test("reads bytes as a Uint8Array", async () => {
  await file("bytes.bin").write(new Uint8Array([10, 20, 30]))
  let b = await file("bytes.bin").bytes()
  expect(b instanceof Uint8Array).toBe(true)
  expect(b).toEqual(new Uint8Array([10, 20, 30]))
})

test("reads JSON", async () => {
  await file("data.json").write(JSON.stringify({ n: 7, s: "x" }))
  expect(await file("data.json").json()).toEqual({ n: 7, s: "x" })
})

test("exists is true for a file and false for a missing one", async () => {
  await file("present.txt").write("x")
  expect(await file("present.txt").exists()).toBe(true)
  expect(await file("missing.txt").exists()).toBe(false)
})

test("stat reports the size and the type", async () => {
  await file("sized.txt").write("12345")
  let s = await file("sized.txt").stat()
  expect(s.size).toBe(5)
  expect(s.type).toBe("file")
})

test("text is re-readable", async () => {
  await file("again.txt").write("again")
  let f = file("again.txt")
  // A file body is not consume-once, so a second read succeeds.
  expect(await f.text()).toBe("again")
  expect(await f.text()).toBe("again")
})

test("remove deletes and tolerates a missing file", async () => {
  let f = file("gone.txt")
  await f.write("bye")
  await f.remove()
  expect(await f.exists()).toBe(false)
  await f.remove()
})

test("stat on a missing file rejects", async () => {
  await expect(file("nope.txt").stat()).rejects.toThrow()
})

test("blob() gives a File over the file, read when it is used", async () => {
  await file("snap.txt").write("snapshot")
  let stat = await file("snap.txt").stat()
  let snap = await file("snap.txt").blob({ type: "Text/Plain" })
  expect(snap instanceof File).toBe(true)
  expect(snap.name).toBe("snap.txt")
  expect(snap.size).toBe(8)
  expect(snap.type).toBe("text/plain")
  expect(snap.lastModified).toBe(stat.mtime ?? snap.lastModified)
  expect(await snap.text()).toBe("snapshot")
  expect(await snap.slice(4).text()).toBe("shot")
  // No type is guessed from the name.
  expect((await file("snap.txt").blob()).type).toBe("")
  await expect(file("no-such-file.txt").blob()).rejects.toThrow()
})

test("a File whose file changed is not readable", async () => {
  await file("changing.txt").write("before")
  let snap = await file("changing.txt").blob()
  await file("changing.txt").write("after, and longer")
  let error = await rejection(() => snap.text())
  expect(error).toBeInstanceOf(DOMException)
  expect(error.name).toBe("NotReadableError")
  let streamed = await rejection(async () => {
    for await (let _ of snap.stream()) {
    }
  })
  expect(streamed.name).toBe("NotReadableError")
  let written = await rejection(() => file("copy-of-changed.txt").write(snap, { atomic: true }))
  expect(written.name).toBe("NotReadableError")
  // The atomic write left nothing behind.
  expect(await file("copy-of-changed.txt").exists()).toBe(false)
})

test("write and append take a Blob, copied file to file", async () => {
  await file("source.bin").write(new Uint8Array([1, 2, 3, 4]))
  let source = await file("source.bin").blob()
  await file("target.bin").write(source)
  expect(Array.from(await file("target.bin").bytes())).toEqual([1, 2, 3, 4])
  await file("target.bin").append(new Blob([source.slice(2), new Uint8Array([9])]))
  expect(Array.from(await file("target.bin").bytes())).toEqual([1, 2, 3, 4, 3, 4, 9])
  await file("target.bin").write(new Blob(["fresh"]), { atomic: true })
  expect(await file("target.bin").text()).toBe("fresh")
  expect(() => file("target.bin").write(5 as any)).toThrow(
    "data must be a string, a Uint8Array or a Blob",
  )
})

test("a File from disk is uploaded and served without passing through JS", async () => {
  let bytes = new Uint8Array(200_000).map((_, i) => i % 251)
  await file("upload.bin").write(bytes)
  let upload = await file("upload.bin").blob({ type: "application/x-test" })
  await serving(
    {
      routes: {
        "/upload": async (req: Request) => {
          let form = await req.formData()
          let got = form.get("file") as File
          return Response.json({
            name: got.name,
            type: got.type,
            size: got.size,
            same: (await got.bytes()).every((b, i) => b === bytes[i]),
          })
        },
        "/raw": async (req: Request) =>
          Response.json({
            length: req.headers.get("content-length"),
            size: (await req.bytes()).length,
          }),
        // A static route of a File: read from disk for every request.
        "/static": new Response(upload),
      },
    },
    async (base) => {
      let form = new FormData()
      form.append("file", upload)
      let answer = await (await fetch(`${base}/upload`, { method: "POST", body: form })).json()
      expect(answer).toEqual({
        name: "upload.bin",
        type: "application/x-test",
        size: bytes.length,
        same: true,
      })
      let raw = await (await fetch(`${base}/raw`, { method: "POST", body: upload })).json()
      expect(raw).toEqual({ length: String(bytes.length), size: bytes.length })
      for (let round = 0; round < 2; round++) {
        let served = await fetch(`${base}/static`)
        expect(served.headers.get("content-length")).toBe(String(bytes.length))
        expect(served.headers.get("content-type")).toBe("application/x-test")
        expect((await served.bytes()).length).toBe(bytes.length)
      }
    },
  )
})

test("a write of a File never cuts the target before the File is read", async () => {
  // The target itself, in place: written through a temporary file.
  await file("self.txt").write("keep me")
  await file("self.txt").write(await file("self.txt").blob())
  expect(await file("self.txt").text()).toBe("keep me")
  // A File whose source changed fails before the target is touched.
  await file("stale-src.txt").write("old")
  let stale = await file("stale-src.txt").blob()
  await file("stale-src.txt").write("new and longer")
  await file("kept-dst.txt").write("untouched")
  let error = await rejection(() => file("kept-dst.txt").write(stale))
  expect(error.name).toBe("NotReadableError")
  expect(await file("kept-dst.txt").text()).toBe("untouched")
})

test("an append of a File of the target appends the file as it was", async () => {
  await file("twice.txt").write("ab")
  await file("twice.txt").append(await file("twice.txt").blob())
  expect(await file("twice.txt").text()).toBe("abab")
  // A File whose source changed appends nothing.
  await file("stale-append.txt").write("x")
  let stale = await file("stale-append.txt").blob()
  await file("stale-append.txt").write("xyz")
  await file("grows.txt").write("1")
  let error = await rejection(() => file("grows.txt").append(new Blob(["2", stale])))
  expect(error.name).toBe("NotReadableError")
  expect(await file("grows.txt").text()).toBe("1")
})

test("an upload of a File whose file changed rejects with NotReadableError", async () => {
  await file("upload-stale.txt").write("before")
  let stale = await file("upload-stale.txt").blob()
  await file("upload-stale.txt").write("after, and longer")
  await serving({ fetch: async (req: Request) => new Response(await req.text()) }, async (base) => {
    let error = await rejection(() =>
      fetch(`${base}/`, {
        method: "POST",
        body: new Blob(["<", stale, ">"]),
      }),
    )
    expect(error).toBeInstanceOf(DOMException)
    expect(error.name).toBe("NotReadableError")
    let form = new FormData()
    form.append("f", stale)
    let formError = await rejection(() => fetch(`${base}/`, { method: "POST", body: form }))
    expect(formError.name).toBe("NotReadableError")
  })
})

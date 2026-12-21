// Blob and File as the File API says: the parts a Blob is made of, its
// type, slice, the readers and the stream, subclasses, and how the console
// prints them.
import { expect, test } from "flux:test"
import { rejection } from "./common/helpers"

// Node's custom inspect key: how the console prints a Blob.
const INSPECT = Symbol.for("nodejs.util.inspect.custom")

test("a Blob joins parts of every kind", async () => {
  let view = new DataView(new Uint8Array([9, 1, 2, 9]).buffer, 1, 2)
  let inner = new Blob(["in"])
  let blob = new Blob([
    "a",
    new Uint8Array([0x62]),
    new Uint16Array([0x6463]).buffer,
    view,
    inner,
    5 as any,
  ])
  expect(blob.size).toBe(1 + 1 + 2 + 2 + 2 + 1)
  expect(Array.from(await blob.bytes())).toEqual([0x61, 0x62, 0x63, 0x64, 1, 2, 0x69, 0x6e, 0x35])
  // An object that is no part is converted to a string.
  expect(await new Blob([{} as any]).text()).toBe("[object Object]")
  // A lone surrogate is U+FFFD, as a USVString.
  expect(Array.from(await new Blob(["\ud800"]).bytes())).toEqual([0xef, 0xbf, 0xbd])
  expect(new Blob().size).toBe(0)
  expect(new Blob([]).type).toBe("")
})

test("a SharedArrayBuffer part is a string; a view of one, and a resizable buffer, a TypeError", async () => {
  // Web IDL: a BufferSource (no [AllowShared], no [AllowResizable]) refuses
  // a view of a SharedArrayBuffer and a resizable ArrayBuffer or a view of
  // one, and the union takes a SharedArrayBuffer itself as a string.
  let shared = new SharedArrayBuffer(2)
  expect(await new Blob([shared as any]).text()).toBe("[object SharedArrayBuffer]")
  expect(() => new Blob([new Uint8Array(shared) as any])).toThrow(TypeError)
  expect(() => new Blob([new DataView(shared) as any])).toThrow(TypeError)
  let ResizableBuffer = ArrayBuffer as unknown as new (
    length: number,
    options: { maxByteLength: number },
  ) => ArrayBuffer
  let resizable = new ResizableBuffer(2, { maxByteLength: 4 })
  expect(() => new Blob([resizable])).toThrow(TypeError)
  expect(() => new Blob([new Uint8Array(resizable)])).toThrow(TypeError)
})

test("a Blob's parts must be a sequence", () => {
  expect(() => new Blob("abc" as any)).toThrow(TypeError)
  expect(() => new Blob(5 as any)).toThrow(TypeError)
  expect(() => new Blob({} as any)).toThrow(TypeError)
  expect(() => new Blob(null as any)).toThrow(TypeError)
  // Any iterable is a sequence.
  expect(new Blob(new Set(["x", "y"])).size).toBe(2)
  expect(() => (Blob as any)()).toThrow(TypeError)
})

test("the type is lower case printable ASCII, or empty", () => {
  expect(new Blob([], { type: "Text/HTML;Charset=UTF-8" }).type).toBe("text/html;charset=utf-8")
  expect(new Blob([], { type: "text/\u00e9" }).type).toBe("")
  expect(new Blob([], { type: "text/plain\n" }).type).toBe("")
  expect(new Blob([], { endings: "transparent" }).type).toBe("")
  expect(() => new Blob([], { endings: "native" as any })).toThrow(TypeError)
  expect(() => new Blob([], { endings: "other" as any })).toThrow(TypeError)
  expect(() => new Blob([], 5 as any)).toThrow(TypeError)
})

test("slice takes relative and out-of-range indexes", async () => {
  let blob = new Blob(["0123456789"], { type: "text/plain" })
  let text = (b: Blob) => b.text()
  expect(await text(blob.slice())).toBe("0123456789")
  expect(await text(blob.slice(2, 5))).toBe("234")
  expect(await text(blob.slice(-3))).toBe("789")
  expect(await text(blob.slice(-3, -1))).toBe("78")
  expect(await text(blob.slice(-100, 2))).toBe("01")
  expect(await text(blob.slice(8, 100))).toBe("89")
  expect(await text(blob.slice(5, 2))).toBe("")
  expect(await text(blob.slice(NaN, Infinity))).toBe("0123456789")
  expect(await text(blob.slice(2.5, 4.5))).toBe("23")
  // The type is the content type given, normalized; never the source's.
  expect(blob.slice(0, 1).type).toBe("")
  expect(blob.slice(0, 1, "IMAGE/PNG").type).toBe("image/png")
  // A slice of a slice of joined parts.
  let joined = new Blob(["ab", "cd", "ef"])
  expect(await text(joined.slice(1, 5).slice(1, 3))).toBe("cd")
})

test("text decodes UTF-8 as the standard does", async () => {
  expect(await new Blob([new Uint8Array([0xef, 0xbb, 0xbf, 0x68, 0x69])]).text()).toBe("hi")
  expect(await new Blob([new Uint8Array([0x61, 0xff, 0x62])]).text()).toBe("a\ufffdb")
  let buffer = await new Blob(["xyz"]).arrayBuffer()
  expect(buffer instanceof ArrayBuffer).toBe(true)
  expect(Array.from(new Uint8Array(buffer))).toEqual([0x78, 0x79, 0x7a])
})

test("stream gives the bytes as Uint8Array chunks", async () => {
  let blob = new Blob(["one", new Uint8Array([0x2d]), "two"])
  let stream = blob.stream()
  expect(stream instanceof ReadableStream).toBe(true)
  let bytes: number[] = []
  for await (let chunk of stream) {
    expect(chunk instanceof Uint8Array).toBe(true)
    bytes.push(...chunk)
  }
  expect(new TextDecoder().decode(new Uint8Array(bytes))).toBe("one-two")
})

test("a reader on something that is no Blob rejects, never throws", async () => {
  let text = Blob.prototype.text
  let error = await rejection(() => text.call({}))
  expect(error).toBeInstanceOf(TypeError)
  expect(error.message).toBe("Blob.text: Illegal invocation")
})

test("a member on another object throws Illegal invocation, not the engine's text", () => {
  let size = Object.getOwnPropertyDescriptor(Blob.prototype, "size")
  expect(() => size?.get?.call({})).toThrow("Blob.size: Illegal invocation")
  expect(() => Blob.prototype.slice.call(new FormData())).toThrow("Blob.slice: Illegal invocation")
  let name = Object.getOwnPropertyDescriptor(File.prototype, "name")
  expect(() => name?.get?.call(new Blob([]))).toThrow("File.name: Illegal invocation")
  // The console's inspect method checks too.
  let inspect = Symbol.for("nodejs.util.inspect.custom")
  expect(() => (Blob.prototype as any)[inspect].call({})).toThrow("Blob: Illegal invocation")
  expect(() => (File.prototype as any)[inspect].call(new Blob([]))).toThrow(
    "File: Illegal invocation",
  )
})

test("a File is a Blob with a name and a time", async () => {
  let before = Date.now()
  let file = new File(["hello"], "greeting.txt", { type: "text/plain" })
  expect(file instanceof Blob).toBe(true)
  expect(file.name).toBe("greeting.txt")
  expect(file.size).toBe(5)
  expect(file.type).toBe("text/plain")
  expect(file.lastModified).toBeGreaterThanOrEqual(before)
  expect(new File([], "x", { lastModified: 42 }).lastModified).toBe(42)
  expect(new File([], "x", { lastModified: NaN }).lastModified).toBe(0)
  expect(new File([], "x", { lastModified: 2 ** 64 + 7 }).lastModified).toBe(0)
  expect(new File([], "x", { lastModified: -1 }).lastModified).toBe(-1)
  expect(new File([], "x", { lastModified: -86400000 }).lastModified).toBe(-86400000)
  expect(new File([], "x", { lastModified: -1.9 }).lastModified).toBe(-1)
  expect(Object.is(new File([], "x", { lastModified: -0 }).lastModified, 0)).toBe(true)
  expect(new File([], "x", { lastModified: 2 ** 63 }).lastModified).toBe(-(2 ** 63))
  expect(await file.text()).toBe("hello")
  // A slice of a File is a Blob.
  expect(file.slice(0, 1) instanceof File).toBe(false)
  expect(() => new (File as any)(["x"])).toThrow(TypeError)
  expect(() => new File([], "x", { endings: "native" as any })).toThrow(TypeError)
  expect(File.length).toBe(2)
  expect(Blob.length).toBe(0)
})

test("an app subclasses Blob and File", async () => {
  class Tagged extends Blob {
    tag = "t"
  }
  class Named extends File {
    get shout() {
      return this.name.toUpperCase()
    }
  }
  let tagged = new Tagged(["ab"])
  expect(tagged instanceof Blob).toBe(true)
  expect(tagged.tag).toBe("t")
  expect(await tagged.text()).toBe("ab")
  let named = new Named(["x"], "file.txt")
  expect(named instanceof File).toBe(true)
  expect(named.shout).toBe("FILE.TXT")
  // A subclass instance is a Blob to the runtime: a body.
  expect(await new Response(tagged).text()).toBe("ab")
})

test("the classes carry their tags and print their state", () => {
  let tag = (value: unknown) => Object.prototype.toString.call(value)
  expect(tag(new Blob())).toBe("[object Blob]")
  expect(tag(new File([], "f"))).toBe("[object File]")
  let blob = new Blob(["abc"], { type: "text/plain" }) as any
  expect(blob[INSPECT]()).toEqual({ size: 3, type: "text/plain" })
  let file = new File(["ab"], "a.txt", { lastModified: 7 }) as any
  expect(file[INSPECT]()).toEqual({ name: "a.txt", lastModified: 7, size: 2, type: "" })
  let form = new FormData() as any
  form.append("a", "1")
  form.append("a", "2")
  form.append("b", "3")
  expect(form[INSPECT]()).toEqual({ a: ["1", "2"], b: "3" })
  expect(Object.getOwnPropertyDescriptor(Blob.prototype, INSPECT)?.enumerable).toBe(false)
  // Web IDL's shape: attributes and operations enumerable.
  expect(Object.getOwnPropertyDescriptor(Blob.prototype, "size")?.enumerable).toBe(true)
  expect(Object.getOwnPropertyDescriptor(Blob.prototype, "slice")?.enumerable).toBe(true)
})

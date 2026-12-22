// TextEncoder and TextDecoder as the Encoding Standard defines them: every
// encoding and label it lists, fatal decoding, the BOM rules, streaming, and
// every BufferSource as input.
import { expect, test } from "flux:test"
import { detachedView } from "./common/detached"

let bytes = (...values: number[]) => new Uint8Array(values)

test("TextEncoder encodes UTF-8", () => {
  let enc = new TextEncoder()
  expect(enc.encoding).toBe("utf-8")
  // "A" is one byte; the euro sign is three (E2 82 AC).
  expect(Array.from(enc.encode("A\u20ac"))).toEqual([65, 226, 130, 172])
  expect(enc.encode().length).toBe(0)
  // A lone surrogate is U+FFFD (EF BF BD).
  expect(Array.from(enc.encode("\ud800"))).toEqual([0xef, 0xbf, 0xbd])
})

test("encodeInto writes whole characters that fit", () => {
  let enc = new TextEncoder()
  let short = new Uint8Array(4)
  // "a" (1 byte), euro (3 bytes), "b": the "b" does not fit.
  expect(enc.encodeInto("a\u20acb", short)).toEqual({ read: 2, written: 4 })
  expect(Array.from(short)).toEqual([97, 226, 130, 172])
  // A character outside the BMP reads as two UTF-16 units.
  let wide = new Uint8Array(8)
  expect(enc.encodeInto("\u{1f600}x", wide)).toEqual({ read: 3, written: 5 })
  expect(enc.encodeInto("abc", new Uint8Array(2))).toEqual({ read: 2, written: 2 })
  expect(() => enc.encodeInto("a", [] as any)).toThrow(TypeError)
})

test("latin1 is windows-1252", () => {
  let dec = new TextDecoder("latin1")
  expect(dec.encoding).toBe("windows-1252")
  // 0x80 is the euro sign in windows-1252.
  expect(dec.decode(bytes(0x80, 0x61, 0xe9))).toBe("\u20aca\u00e9")
})

test("utf-16le with and without a BOM", () => {
  let dec = new TextDecoder("utf-16le")
  expect(dec.encoding).toBe("utf-16le")
  expect(dec.decode(bytes(0xff, 0xfe, 0x68, 0x00, 0x69, 0x00))).toBe("hi")
  expect(dec.decode(bytes(0x68, 0x00, 0x69, 0x00))).toBe("hi")
  let keep = new TextDecoder("utf-16le", { ignoreBOM: true })
  expect(keep.decode(bytes(0xff, 0xfe, 0x68, 0x00))).toBe("\ufeffh")
})

test("shift_jis and gbk", () => {
  // HIRAGANA LETTER A.
  expect(new TextDecoder("shift_jis").decode(bytes(0x82, 0xa0))).toBe("\u3042")
  // CJK "zhong" (U+4E2D) is D6 D0 in GBK.
  expect(new TextDecoder("gbk").decode(bytes(0xd6, 0xd0))).toBe("\u4e2d")
})

test("labels are case-insensitive and trimmed; unknown ones throw", () => {
  expect(new TextDecoder("  UTF8 ").encoding).toBe("utf-8")
  expect(new TextDecoder("Shift_JIS").encoding).toBe("shift_jis")
  expect(new TextDecoder().encoding).toBe("utf-8")
  expect(() => new TextDecoder("replacement")).toThrow(RangeError)
  expect(() => new TextDecoder("no-such-encoding")).toThrow(RangeError)
})

test("fatal throws a TypeError, the default replaces", () => {
  expect(new TextDecoder().decode(bytes(0x61, 0xff))).toBe("a\ufffd")
  let fatal = new TextDecoder("utf-8", { fatal: true })
  expect(fatal.fatal).toBe(true)
  expect(() => fatal.decode(bytes(0xff))).toThrow(TypeError)
  expect(fatal.decode(bytes(0x6f, 0x6b))).toBe("ok")
})

test("a BOM is removed by default and kept with ignoreBOM", () => {
  let bom = bytes(0xef, 0xbb, 0xbf, 0x68, 0x69)
  expect(new TextDecoder().decode(bom)).toBe("hi")
  let keep = new TextDecoder("utf-8", { ignoreBOM: true })
  expect(keep.ignoreBOM).toBe(true)
  expect(keep.decode(bom)).toBe("\ufeffhi")
})

test("a sequence split across stream calls is held", () => {
  let euro = new TextEncoder().encode("a\u20acb")
  let utf8 = new TextDecoder()
  let text = utf8.decode(euro.slice(0, 2), { stream: true })
  text += utf8.decode(euro.slice(2), { stream: true })
  text += utf8.decode()
  expect(text).toBe("a\u20acb")
  let sjis = new TextDecoder("shift_jis")
  expect(sjis.decode(bytes(0x61, 0x82), { stream: true })).toBe("a")
  expect(sjis.decode(bytes(0xa0))).toBe("\u3042")
})

test("every BufferSource decodes", () => {
  let data = bytes(0x78, 0x68, 0x69, 0x78)
  expect(new TextDecoder().decode(new DataView(data.buffer, 1, 2))).toBe("hi")
  expect(new TextDecoder().decode(data.buffer)).toBe("xhix")
  expect(new TextDecoder("utf-16le").decode(new Uint16Array([0x68, 0x69]))).toBe("hi")
  expect(() => new TextDecoder().decode("text" as any)).toThrow(TypeError)
})

test("a SharedArrayBuffer and its views decode, as AllowSharedBufferSource", async () => {
  let shared = new SharedArrayBuffer(3)
  new Uint8Array(shared).set([0x68, 0x69, 0x21])
  let buffer: ArrayBufferLike = shared
  expect(new TextDecoder().decode(buffer)).toBe("hi!")
  expect(new TextDecoder().decode(new Uint8Array(shared, 1))).toBe("i!")
  expect(new TextDecoder().decode(new DataView(shared, 0, 2))).toBe("hi")
  // A resizable buffer is none (no [AllowResizable] on the typedef).
  let resizable = new ArrayBuffer(2, { maxByteLength: 8 })
  expect(() => new TextDecoder().decode(resizable)).toThrow(TypeError)
  expect(() => new TextDecoder().decode(new Uint8Array(resizable))).toThrow(TypeError)
  let stream = new ReadableStream<AllowSharedBufferSource>({
    start(c) {
      c.enqueue(new Uint8Array(shared))
      c.close()
    },
  }).pipeThrough(new TextDecoderStream())
  let read = await stream.getReader().read()
  expect(read.value).toBe("hi!")
})

test("TextDecoderStream decodes utf-16le", async () => {
  let stream = new ReadableStream({
    start(c) {
      c.enqueue(bytes(0x68, 0x00, 0x69))
      c.enqueue(bytes(0x00))
      c.close()
    },
  }).pipeThrough(new TextDecoderStream("utf-16le"))
  let text = ""
  for await (let chunk of stream) text += chunk
  expect(text).toBe("hi")
})

test("the classes are constructors only, and carry their tag", () => {
  expect(() => (TextDecoder as any)("utf-8")).toThrow(TypeError)
  expect(() => (TextEncoder as any)()).toThrow(TypeError)
  expect(() => (TextDecoder as any).call(Object)).toThrow(TypeError)
  expect(String(new TextDecoder())).toBe("[object TextDecoder]")
  expect(Object.prototype.toString.call(new TextEncoder())).toBe("[object TextEncoder]")
})

test("encodeInto writes into a shared destination, not into a resizable one", () => {
  let shared = new Uint8Array(new SharedArrayBuffer(4))
  expect(new TextEncoder().encodeInto("hi", shared as unknown as Uint8Array)).toEqual({
    read: 2,
    written: 2,
  })
  expect(Array.from(shared.subarray(0, 2))).toEqual([0x68, 0x69])
  let resizable = new Uint8Array(new ArrayBuffer(4, { maxByteLength: 8 }))
  expect(() => new TextEncoder().encodeInto("hi", resizable)).toThrow(TypeError)
  expect(Array.from(resizable)).toEqual([0, 0, 0, 0])
})

// Decoding a view of a detached buffer leaves no exception pending: the
// next dynamic import of a module not loaded yet would reject with it.
test("decode of a detached view leaves the next dynamic import alone", async () => {
  expect(new TextDecoder().decode(detachedView())).toBe("")
  let path = await import("flux:path")
  expect(typeof path.join).toBe("function")
})

// Encoding Standard, WPT encoding/encodeInto.any.js ("encodeInto() and a
// detached output buffer"): a detached destination has no room, so nothing
// is read or written, and nothing throws.
test("encodeInto a detached view writes nothing", () => {
  expect(new TextEncoder().encodeInto("abc", detachedView())).toEqual({ read: 0, written: 0 })
})

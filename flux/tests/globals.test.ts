// The global object's own properties as Web IDL defines them: an interface
// object (a class) is writable and configurable but not enumerable, an
// operation on the global (a function) is writable, configurable and
// enumerable. Whatever backs a global (an rquickjs class, a JS source, a
// native function), its descriptor has this shape.
import { expect, test } from "flux:test"

// The interface objects flux installs, native and JS ones.
const INTERFACES = [
  "Headers",
  "Request",
  "Response",
  "TextEncoder",
  "TextDecoder",
  "AbortSignal",
  "AbortController",
  "URL",
  "URLSearchParams",
  "Blob",
  "File",
  "FormData",
  "Event",
  "EventTarget",
  "ReadableStream",
  "WebSocket",
  "Crypto",
  "SubtleCrypto",
  "CryptoKey",
]

// The operations on the global, flux's own and the engine's.
const OPERATIONS = [
  "atob",
  "btoa",
  "fetch",
  "reportError",
  "queueMicrotask",
  "setTimeout",
  "clearTimeout",
  "setInterval",
  "clearInterval",
]

function shape(name: string) {
  let descriptor = Object.getOwnPropertyDescriptor(globalThis, name)
  return {
    name,
    enumerable: descriptor?.enumerable,
    writable: descriptor?.writable,
    configurable: descriptor?.configurable,
  }
}

test("an interface object is not enumerable", () => {
  for (let name of INTERFACES) {
    expect(shape(name)).toEqual({ name, enumerable: false, writable: true, configurable: true })
  }
  let keys = Object.keys(globalThis)
  expect(INTERFACES.filter((name) => keys.includes(name))).toEqual([])
})

test("an operation on the global is enumerable", () => {
  for (let name of OPERATIONS) {
    expect(shape(name)).toEqual({ name, enumerable: true, writable: true, configurable: true })
  }
  let keys = Object.keys(globalThis)
  expect(OPERATIONS.filter((name) => !keys.includes(name))).toEqual([])
})

test("a native class's member on another object throws Illegal invocation", async () => {
  let getter = (Class: object, name: string) =>
    Object.getOwnPropertyDescriptor(Class, name)?.get as (this: unknown) => unknown
  let headers = new Headers()
  expect(() => headers.get.call({}, "a")).toThrow("Headers.get: Illegal invocation")
  expect(() => headers.append.call(new Request("http://x/"), "a", "b")).toThrow(
    "Headers.append: Illegal invocation",
  )
  let iterator = headers.entries()
  expect(() => iterator.next.call({})).toThrow("Headers Iterator.next: Illegal invocation")
  expect(() => getter(Response.prototype, "status").call({})).toThrow(
    "Response.status: Illegal invocation",
  )
  expect(() => getter(Request.prototype, "url").call(new Response())).toThrow(
    "Request.url: Illegal invocation",
  )
  expect(() => getter(AbortSignal.prototype, "aborted").call({})).toThrow(
    "AbortSignal.aborted: Illegal invocation",
  )
  expect(() => new TextDecoder().decode.call({})).toThrow("TextDecoder.decode: Illegal invocation")
  expect(() => new TextEncoder().encode.call(new TextDecoder(), "a")).toThrow(
    "TextEncoder.encode: Illegal invocation",
  )
  // A body reader returns a promise, so it rejects.
  let text = Response.prototype.text.call({})
  expect(text instanceof Promise).toBe(true)
  await expect(text).rejects.toThrow("Response.text: Illegal invocation")
  await expect(Request.prototype.json.call(new Response())).rejects.toThrow(
    "Request.json: Illegal invocation",
  )
  // A subclass instance is one, and the members keep their names.
  class Mine extends Headers {}
  expect(new Mine([["a", "1"]]).get("a")).toBe("1")
  expect(Headers.prototype.get.name).toBe("get")
  expect(getter(Response.prototype, "status").name).toBe("get status")
  expect(String(Headers.prototype.get)).toContain("[native code]")
  // A pair iterable's `[Symbol.iterator]` is `entries` itself.
  expect(Headers.prototype[Symbol.iterator]).toBe(Headers.prototype.entries)
  expect(Headers.prototype.entries.name).toBe("entries")
  // The console's inspect method checks too.
  let inspect = Symbol.for("nodejs.util.inspect.custom")
  expect(() => (Headers.prototype as any)[inspect].call({})).toThrow("Headers: Illegal invocation")
  expect(() => (Response.prototype as any)[inspect].call({})).toThrow(
    "Response: Illegal invocation",
  )
  expect(() => (TextEncoder.prototype as any)[inspect].call({})).toThrow(
    "TextEncoder: Illegal invocation",
  )
})

test("a native class's operations and attributes are enumerable", () => {
  let enumerable = (target: object, name: string) =>
    Object.getOwnPropertyDescriptor(target, name)?.enumerable
  expect(enumerable(Headers.prototype, "get")).toBe(true)
  expect(enumerable(Response.prototype, "text")).toBe(true)
  expect(enumerable(Response.prototype, "status")).toBe(true)
  expect(enumerable(Response, "json")).toBe(true)
  expect(enumerable(TextEncoder.prototype, "encode")).toBe(true)
  expect(enumerable(AbortSignal.prototype, "throwIfAborted")).toBe(true)
})

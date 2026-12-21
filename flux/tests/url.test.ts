// The URL global: the constructor with and without a base, its one failure,
// URL.parse and URL.canParse, every getter and setter, origin, the string
// forms, hosts (IDNA, IPv4, IPv6), the USVString step, and the Web IDL shape
// a library checks for. The WPT data runs in url-wpt.test.ts.
import { expect, test } from "flux:test"

// Node's custom inspect key: how the console prints a URL.
const INSPECT = Symbol.for("nodejs.util.inspect.custom")

test("a URL with a user part and a port gives every component", () => {
  let url = new URL("http://token@host:1234/")
  expect(url.href).toBe("http://token@host:1234/")
  expect(url.origin).toBe("http://host:1234")
  expect(url.protocol).toBe("http:")
  expect(url.username).toBe("token")
  expect(url.password).toBe("")
  expect(url.host).toBe("host:1234")
  expect(url.hostname).toBe("host")
  expect(url.port).toBe("1234")
  expect(url.pathname).toBe("/")
  expect(url.search).toBe("")
  expect(url.hash).toBe("")

  let full = new URL("https://user:pass@example.com:8443/a/b?x=1&y=2#frag")
  expect(full.password).toBe("pass")
  expect(full.pathname).toBe("/a/b")
  expect(full.search).toBe("?x=1&y=2")
  expect(full.hash).toBe("#frag")
})

test("a relative URL resolves against a string base and a URL base", () => {
  expect(new URL("../c?q", "http://example.com/a/b/").href).toBe("http://example.com/a/c?q")
  let base = new URL("https://api.example.com/v1/")
  expect(new URL("users/7", base).href).toBe("https://api.example.com/v1/users/7")
  expect(new URL("/root", base).href).toBe("https://api.example.com/root")
  expect(new URL("//other.example/x", base).href).toBe("https://other.example/x")
  // An absolute URL ignores the base; an undefined base is no base.
  expect(new URL("http://a.example/", "http://b.example/").host).toBe("a.example")
  expect(new URL("http://a.example/", undefined).href).toBe("http://a.example/")
})

test("a URL that does not parse is a TypeError naming the input", () => {
  expect(() => new URL("no scheme")).toThrow(TypeError)
  expect(() => new URL("no scheme")).toThrow("Invalid URL: no scheme")
  expect(() => new URL("/path")).toThrow(TypeError)
  expect(() => new URL("x", "not a base")).toThrow("Invalid URL: x with base not a base")
  expect(() => new URL("http://[::1")).toThrow(TypeError)
  // @ts-expect-error the url argument is required
  expect(() => new URL()).toThrow(TypeError)
  // A long input is cut in the message.
  let long = "x".repeat(10_000)
  let message = ""
  try {
    new URL(long)
  } catch (e) {
    message = (e as Error).message
  }
  expect(message.startsWith("Invalid URL: xxx")).toBe(true)
  expect(message.length).toBeLessThan(long.length)
})

test("URL.parse and URL.canParse answer without a throw", () => {
  expect(URL.parse("http://example.com/a")?.pathname).toBe("/a")
  expect(URL.parse("b", "http://example.com/a/")?.href).toBe("http://example.com/a/b")
  expect(URL.parse("no scheme")).toBeNull()
  expect(URL.parse("x", "y")).toBeNull()
  expect(URL.parse("http://example.com/") instanceof URL).toBe(true)
  expect(URL.canParse("http://example.com/")).toBe(true)
  expect(URL.canParse("x", "http://example.com/")).toBe(true)
  expect(URL.canParse("x")).toBe(false)
  // @ts-expect-error the url argument is required
  expect(() => URL.canParse()).toThrow(TypeError)
  // @ts-expect-error the url argument is required
  expect(() => URL.parse()).toThrow(TypeError)
})

test("every setter changes its component", () => {
  let url = new URL("http://example.com/a?x#y")
  url.protocol = "https"
  expect(url.href).toBe("https://example.com/a?x#y")
  url.username = "me"
  url.password = "secret"
  expect(url.href).toBe("https://me:secret@example.com/a?x#y")
  url.host = "other.example:8080"
  expect(url.host).toBe("other.example:8080")
  url.hostname = "third.example"
  expect(url.host).toBe("third.example:8080")
  url.port = "443"
  expect(url.port).toBe("")
  url.port = "9000"
  expect(url.port).toBe("9000")
  url.pathname = "b c"
  expect(url.pathname).toBe("/b%20c")
  url.search = "q=1"
  expect(url.search).toBe("?q=1")
  url.hash = "top"
  expect(url.hash).toBe("#top")
  expect(url.href).toBe("https://me:secret@third.example:9000/b%20c?q=1#top")
  url.search = ""
  url.hash = ""
  expect(url.href).toBe("https://me:secret@third.example:9000/b%20c")
  url.href = "http://new.example/"
  expect(url.hostname).toBe("new.example")
})

test("a refused setter changes nothing and does not throw", () => {
  let file = new URL("file:///tmp/x")
  file.port = "80"
  expect(file.href).toBe("file:///tmp/x")
  let http = new URL("http://example.com/")
  http.protocol = "mailto"
  http.port = "99999"
  http.host = ""
  expect(http.href).toBe("http://example.com/")
  let opaque = new URL("mailto:someone@example.com")
  opaque.hostname = "example.org"
  opaque.pathname = "/x"
  expect(opaque.href).toBe("mailto:someone@example.com")
})

test("the href setter throws on a value that is no URL", () => {
  let url = new URL("http://example.com/")
  expect(() => {
    url.href = "not a url"
  }).toThrow(TypeError)
  expect(url.href).toBe("http://example.com/")
})

test("origin of a special scheme, an opaque one and a blob URL", () => {
  expect(new URL("https://example.com:443/x").origin).toBe("https://example.com")
  expect(new URL("http://example.com:81/").origin).toBe("http://example.com:81")
  expect(new URL("data:text/plain,hi").origin).toBe("null")
  expect(new URL("file:///tmp/x").origin).toBe("null")
  expect(new URL("blob:https://example.com/0f3a").origin).toBe("https://example.com")
  expect(new URL("blob:data:x").origin).toBe("null")
})

test("toString, toJSON and JSON.stringify give the href", () => {
  let url = new URL("http://example.com/a b")
  expect(url.toString()).toBe("http://example.com/a%20b")
  expect(`${url}`).toBe("http://example.com/a%20b")
  expect(url.toJSON()).toBe("http://example.com/a%20b")
  expect(JSON.stringify({ url })).toBe('{"url":"http://example.com/a%20b"}')
})

test("hosts: IDNA, IPv4 forms and IPv6", () => {
  // U+00E9 (e with acute) in the host is punycode in the href.
  expect(new URL("http://caf\u00e9.example/").hostname).toBe("xn--caf-dma.example")
  expect(new URL("http://EXAMPLE.com/").hostname).toBe("example.com")
  expect(new URL("http://0x7f.1/").hostname).toBe("127.0.0.1")
  expect(new URL("http://2130706433/").hostname).toBe("127.0.0.1")
  expect(new URL("http://[0:0:0:0:0:0:0:1]:8080/").host).toBe("[::1]:8080")
  expect(new URL("http://[::1]/").hostname).toBe("[::1]")
  expect(() => new URL("http://256.256.256.256/")).toThrow(TypeError)
})

test("a lone surrogate becomes U+FFFD", () => {
  let url = new URL("http://example.com/\uD800")
  expect(url.pathname).toBe("/%EF%BF%BD")
  let search = new URL("http://example.com/")
  search.search = "a=\uDC00"
  expect(search.search).toBe("?a=%EF%BF%BD")
})

test("a NUL inside the input is part of it", () => {
  let url = new URL("http://example.com/a\u0000b")
  expect(url.pathname).toBe("/a%00b")
  expect(() => new URL("http://exa\u0000mple.com/")).toThrow(TypeError)
})

test("a URL argument is read through its string form", () => {
  let url = new URL(new URL("http://example.com/x"))
  expect(url.href).toBe("http://example.com/x")
  let stringish = { toString: () => "http://example.com/y" }
  expect(new URL(stringish as unknown as string).pathname).toBe("/y")
})

test("the Web IDL shape: instanceof, the class string, a foreign this", () => {
  let url = new URL("http://example.com/")
  expect(url instanceof URL).toBe(true)
  expect(Object.prototype.toString.call(url)).toBe("[object URL]")
  expect(Object.keys(url)).toEqual([])
  let getter = Object.getOwnPropertyDescriptor(URL.prototype, "href")
  expect(getter?.enumerable).toBe(true)
  expect(Object.getOwnPropertyDescriptor(URL.prototype, "toString")?.enumerable).toBe(true)
  expect(Object.getOwnPropertyDescriptor(URL, "canParse")?.enumerable).toBe(true)
  expect(() => getter?.get?.call({})).toThrow(TypeError)
  expect(() => URL.prototype.toString.call({})).toThrow(TypeError)
  // @ts-expect-error a class constructor needs new
  expect(() => URL("http://example.com/")).toThrow(TypeError)
  class AppUrl extends URL {}
  expect(new AppUrl("http://example.com/x").pathname).toBe("/x")
})

test("a member on another object throws Illegal invocation, not the engine's text", () => {
  let href = Object.getOwnPropertyDescriptor(URL.prototype, "href")
  expect(() => href?.get?.call({})).toThrow("URL.href: Illegal invocation")
  expect(() => href?.set?.call(new URLSearchParams(), "http://h/")).toThrow(
    "URL.href: Illegal invocation",
  )
  expect(() => URL.prototype.toJSON.call(null)).toThrow("URL.toJSON: Illegal invocation")
  expect(() => URLSearchParams.prototype.append.call({}, "a", "b")).toThrow(
    "URLSearchParams.append: Illegal invocation",
  )
  expect(() => URLSearchParams.prototype.entries.call(new URL("http://h/"))).toThrow(
    "URLSearchParams.entries: Illegal invocation",
  )
  expect(() => URLSearchParams.prototype.forEach.call({}, () => {})).toThrow(
    "URLSearchParams.forEach: Illegal invocation",
  )
  let keys = new URLSearchParams("a=1").keys()
  expect(() => keys.next.call({})).toThrow("URLSearchParams Iterator.next: Illegal invocation")
})

test("createObjectURL and revokeObjectURL are not there", () => {
  expect(typeof (URL as unknown as Record<string, unknown>).createObjectURL).toBe("undefined")
  expect(typeof (URL as unknown as Record<string, unknown>).revokeObjectURL).toBe("undefined")
})

test("the inspect method gives the href and the components", () => {
  let url = new URL("http://u:p@example.com:81/a?b#c")
  let view = (url as unknown as Record<symbol, () => unknown>)[INSPECT]!()
  expect(view).toEqual({
    href: "http://u:p@example.com:81/a?b#c",
    origin: "http://example.com:81",
    protocol: "http:",
    username: "u",
    password: "p",
    host: "example.com:81",
    hostname: "example.com",
    port: "81",
    pathname: "/a",
    search: "?b",
    hash: "#c",
  })
  expect(Object.getOwnPropertyDescriptor(URL.prototype, INSPECT)?.enumerable).toBe(false)
})

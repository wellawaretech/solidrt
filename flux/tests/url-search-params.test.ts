// The URLSearchParams global: each init form, every method, the sort, the
// iterators, the form-urlencoded serializer and parser, and the live link
// with the URL whose searchParams it is.
import { expect, test } from "flux:test"

// Node's custom inspect key: how the console prints the pairs.
const INSPECT = Symbol.for("nodejs.util.inspect.custom")

function pairs(params: URLSearchParams): [string, string][] {
  return [...params]
}

test("a string init, with and without its question mark", () => {
  expect(pairs(new URLSearchParams("a=1&b=2"))).toEqual([
    ["a", "1"],
    ["b", "2"],
  ])
  expect(pairs(new URLSearchParams("?a=1"))).toEqual([["a", "1"]])
  expect(pairs(new URLSearchParams("??a=1"))).toEqual([["?a", "1"]])
  expect(pairs(new URLSearchParams())).toEqual([])
  expect(pairs(new URLSearchParams(""))).toEqual([])
  expect(pairs(new URLSearchParams(undefined))).toEqual([])
})

test("a sequence of pairs, a record, a Map and another instance", () => {
  expect(
    pairs(
      new URLSearchParams([
        ["a", "1"],
        ["a", "2"],
      ]),
    ),
  ).toEqual([
    ["a", "1"],
    ["a", "2"],
  ])
  expect(pairs(new URLSearchParams({ x: "1", y: "2" }))).toEqual([
    ["x", "1"],
    ["y", "2"],
  ])
  expect(pairs(new URLSearchParams(new Map([["m", "v"]])))).toEqual([["m", "v"]])
  let original = new URLSearchParams("k=v")
  let copy = new URLSearchParams(original)
  original.append("k", "w")
  expect(pairs(copy)).toEqual([["k", "v"]])
  // Values are stringified as USVStrings.
  expect(pairs(new URLSearchParams({ n: 1 } as unknown as Record<string, string>))).toEqual([
    ["n", "1"],
  ])
})

test("a pair of the wrong length is a TypeError", () => {
  expect(() => new URLSearchParams([["a"]] as unknown as [string, string][])).toThrow(TypeError)
  expect(() => new URLSearchParams([["a", "b", "c"]] as unknown as [string, string][])).toThrow(
    TypeError,
  )
  expect(() => new URLSearchParams(["ab"] as unknown as [string, string][])).toThrow(TypeError)
})

test("append, get, getAll, has, set, delete and size", () => {
  let p = new URLSearchParams()
  p.append("a", "1")
  p.append("b", "2")
  p.append("a", "3")
  expect(p.size).toBe(3)
  expect(p.get("a")).toBe("1")
  expect(p.get("missing")).toBeNull()
  expect(p.getAll("a")).toEqual(["1", "3"])
  expect(p.getAll("missing")).toEqual([])
  expect(p.has("b")).toBe(true)
  expect(p.has("a", "3")).toBe(true)
  expect(p.has("a", "2")).toBe(false)
  expect(p.has("a", undefined)).toBe(true)
  p.set("a", "9")
  expect(pairs(p)).toEqual([
    ["a", "9"],
    ["b", "2"],
  ])
  p.set("c", "new")
  expect(p.toString()).toBe("a=9&b=2&c=new")
  p.append("b", "3")
  p.delete("b", "2")
  expect(p.toString()).toBe("a=9&c=new&b=3")
  p.delete("b")
  expect(p.toString()).toBe("a=9&c=new")
  expect(p.size).toBe(2)
  // @ts-expect-error append needs a name and a value
  expect(() => p.append("only")).toThrow(TypeError)
  // @ts-expect-error get needs a name
  expect(() => p.get()).toThrow(TypeError)
})

test("sort is stable and orders by UTF-16 code units", () => {
  let p = new URLSearchParams("z=1&a=2&z=0&a=1")
  p.sort()
  expect(p.toString()).toBe("a=2&a=1&z=1&z=0")
  // U+FFFD (one code unit) sorts after U+1F600 (a surrogate pair from
  // 0xD83D), which code point order would reverse.
  let q = new URLSearchParams()
  q.append("\uFFFD", "bmp")
  q.append("\u{1F600}", "astral")
  q.sort()
  expect([...q.values()]).toEqual(["astral", "bmp"])
})

test("the iterators, forEach and a change while iterating", () => {
  let p = new URLSearchParams("a=1&b=2")
  expect([...p.keys()]).toEqual(["a", "b"])
  expect([...p.values()]).toEqual(["1", "2"])
  expect([...p.entries()]).toEqual([
    ["a", "1"],
    ["b", "2"],
  ])
  expect(URLSearchParams.prototype[Symbol.iterator]).toBe(URLSearchParams.prototype.entries)
  let iterator = p.keys()
  expect(Object.prototype.toString.call(iterator)).toBe("[object URLSearchParams Iterator]")
  expect(iterator[Symbol.iterator]()).toBe(iterator)

  let seen: string[] = []
  p.forEach(function (this: unknown, value, name, params) {
    seen.push(`${name}=${value}`)
    expect(params).toBe(p)
    expect(this).toBe(seen)
  }, seen)
  expect(seen).toEqual(["a=1", "b=2"])

  // The iterator reads the live list: an append during the loop is visited.
  let visited: string[] = []
  for (let [name] of p) {
    visited.push(name)
    if (name === "a") p.append("c", "3")
  }
  expect(visited).toEqual(["a", "b", "c"])
  // A delete and a set while iterating show too, and so does a change of
  // the URL's query under its searchParams.
  let changed = new URLSearchParams("a=1&b=2&c=3&d=4")
  let names: string[] = []
  for (let [name] of changed) {
    names.push(name)
    if (name === "a") changed.delete("b")
    if (name === "c") changed.set("e", "5")
  }
  expect(names).toEqual(["a", "c", "d", "e"])
  let url = new URL("http://h/?x=1&y=2")
  let keys = url.searchParams.keys()
  expect(keys.next().value).toBe("x")
  url.search = "?p=1&q=2&r=3"
  expect([...keys]).toEqual(["q", "r"])
  // @ts-expect-error the callback must be a function
  expect(() => p.forEach(5)).toThrow(TypeError)
  // The iterator's next is a method: no prototype, not a constructor.
  let next = Object.getPrototypeOf(p.entries()).next
  expect("prototype" in next).toBe(false)
  expect(() => new next()).toThrow(TypeError)
})

// How long a loop over LONG_LIST_PAIRS pairs that changes the list on each
// step may take: linear work takes a few tens of ms, a list rebuilt per
// step seconds.
const LONG_LIST_PAIRS = 10000
const LONG_LIST_BUDGET_MS = 2000

test("a change on every step keeps iteration linear", () => {
  let p = new URLSearchParams()
  for (let i = 0; i < LONG_LIST_PAIRS; i++) p.append("k" + i, "v")
  let start = performance.now()
  let steps = 0
  for (let [name] of p) {
    steps++
    if (name.startsWith("k")) p.append("x", "1")
    if (steps >= LONG_LIST_PAIRS) break
  }
  expect(steps).toBe(LONG_LIST_PAIRS)
  expect(performance.now() - start < LONG_LIST_BUDGET_MS).toBe(true)
  // A delete of the pair just read: the next one moves into its place.
  let q = new URLSearchParams("a=1&b=2&c=3&d=4")
  let seen: string[] = []
  for (let [name] of q) {
    seen.push(name)
    q.delete(name)
  }
  expect(seen).toEqual(["a", "c"])
  expect(pairs(q)).toEqual([
    ["b", "2"],
    ["d", "4"],
  ])
})

test("the serializer: space as plus, the unreserved set, UTF-8 percent bytes", () => {
  let p = new URLSearchParams()
  p.append("q", "a b+c")
  p.append("safe", "*-._~!")
  p.append("e", "\u00e9\u{1F600}")
  p.append("&=", "?#")
  expect(p.toString()).toBe("q=a+b%2Bc&safe=*-._%7E%21&e=%C3%A9%F0%9F%98%80&%26%3D=%3F%23")
})

test("the parser: plus, a bad percent sequence, invalid UTF-8", () => {
  let p = new URLSearchParams("a=x+y&b=%zz&c=%41%&d=%FF&e&=f&&")
  expect(pairs(p)).toEqual([
    ["a", "x y"],
    ["b", "%zz"],
    ["c", "A%"],
    ["d", "\uFFFD"],
    ["e", ""],
    ["", "f"],
  ])
  // A lone surrogate in a value becomes U+FFFD.
  let lone = new URLSearchParams()
  lone.append("s", "\uD800")
  expect(lone.get("s")).toBe("\uFFFD")
})

test("a URLSearchParams in a template string, as a constant at module load", () => {
  let query = `https://api.example.com/v1/items?${new URLSearchParams({ limit: "10", cursor: "a b" })}`
  expect(query).toBe("https://api.example.com/v1/items?limit=10&cursor=a+b")
  expect(new URL(query).searchParams.get("cursor")).toBe("a b")
})

test("the live link with its URL, both ways", () => {
  let url = new URL("http://example.com/path?x=1#h")
  expect(url.searchParams).toBe(url.searchParams)
  expect(url.searchParams.get("x")).toBe("1")
  url.searchParams.append("y", "two words")
  expect(url.href).toBe("http://example.com/path?x=1&y=two+words#h")
  url.search = "?z=3"
  expect(pairs(url.searchParams)).toEqual([["z", "3"]])
  url.href = "http://example.com/?w=4"
  expect(url.searchParams.get("w")).toBe("4")
  url.searchParams.sort()
  url.searchParams.delete("w")
  // An emptied list removes the question mark.
  expect(url.href).toBe("http://example.com/")
  expect(url.search).toBe("")
  url.searchParams.set("k", "v")
  expect(url.search).toBe("?k=v")
})

test("the Web IDL shape and the inspect method", () => {
  let p = new URLSearchParams("a=1&a=2")
  expect(p instanceof URLSearchParams).toBe(true)
  expect(Object.prototype.toString.call(p)).toBe("[object URLSearchParams]")
  expect(Object.getOwnPropertyDescriptor(URLSearchParams.prototype, "append")?.enumerable).toBe(
    true,
  )
  expect(Object.getOwnPropertyDescriptor(URLSearchParams.prototype, "size")?.enumerable).toBe(true)
  expect(() => URLSearchParams.prototype.get.call({}, "a")).toThrow(TypeError)
  let view = (p as unknown as Record<symbol, () => unknown>)[INSPECT]!()
  expect(view).toEqual([
    ["a", "1"],
    ["a", "2"],
  ])
})

// More pairs than the engine takes as arguments of one call (65535): a list
// that size is never spread into a call.
const BEYOND_ARGUMENT_LIMIT = 70_000

function manyPairs(count: number, name: (i: number) => string): string {
  return Array.from({ length: count }, (_, i) => `${name(i)}=v`).join("&")
}

test("more pairs than a call takes arguments: init, delete, set, the search setter", () => {
  let init = new URLSearchParams(manyPairs(BEYOND_ARGUMENT_LIMIT, (i) => `k${i}`))
  expect(init.size).toBe(BEYOND_ARGUMENT_LIMIT)

  let deleting = new URLSearchParams(manyPairs(BEYOND_ARGUMENT_LIMIT, (i) => `k${i}`))
  deleting.delete("k0")
  expect(deleting.size).toBe(BEYOND_ARGUMENT_LIMIT - 1)
  expect(deleting.has("k0")).toBe(false)

  let setting = new URLSearchParams(
    manyPairs(BEYOND_ARGUMENT_LIMIT, (i) => (i % 2 ? "same" : `k${i}`)),
  )
  setting.set("same", "one")
  expect(setting.size).toBe(BEYOND_ARGUMENT_LIMIT / 2 + 1)
  expect(setting.getAll("same")).toEqual(["one"])

  let url = new URL("http://example.com/")
  let params = url.searchParams
  url.search = manyPairs(BEYOND_ARGUMENT_LIMIT, (i) => `k${i}`)
  expect(params.size).toBe(BEYOND_ARGUMENT_LIMIT)
  expect(params.get(`k${BEYOND_ARGUMENT_LIMIT - 1}`)).toBe("v")
})

test("a null iterator reads the init as a record", () => {
  let init = Object.defineProperty({ a: "b" }, Symbol.iterator, { value: null })
  expect(pairs(new URLSearchParams(init as unknown as Record<string, string>))).toEqual([
    ["a", "b"],
  ])
})

test("an enumerable symbol key in a record init is a TypeError", () => {
  let init = { a: "b", [Symbol("key")]: "c" }
  expect(() => new URLSearchParams(init as unknown as Record<string, string>)).toThrow(TypeError)
  // Symbol.iterator as an own enumerable key is one too, null or not: Web
  // IDL reads a record by every own enumerable key.
  let nullIterator = { [Symbol.iterator]: null, a: "b" }
  expect(() => new URLSearchParams(nullIterator as unknown as Record<string, string>)).toThrow(
    TypeError,
  )
  // A symbol key that is not enumerable is skipped.
  let hidden = Object.defineProperty({ a: "b" }, Symbol("key"), { value: "c" })
  expect(pairs(new URLSearchParams(hidden))).toEqual([["a", "b"]])
})

test("a string[][] init types and reads as pairs", () => {
  let rows: string[][] = [
    ["a", "1"],
    ["b", "2"],
  ]
  expect(new URLSearchParams(rows).toString()).toBe("a=1&b=2")
})

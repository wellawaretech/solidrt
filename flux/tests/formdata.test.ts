// FormData as the XMLHttpRequest standard says: every method, the order of
// the entries, live iteration, the rule that a Blob entry is a File, the
// filename argument, and the constructor without a form.
import { expect, test } from "flux:test"

test("append, get, getAll, has and delete keep the order", () => {
  let form = new FormData()
  form.append("a", "1")
  form.append("b", "2")
  form.append("a", "3")
  expect(form.get("a")).toBe("1")
  expect(form.getAll("a")).toEqual(["1", "3"])
  expect(form.get("missing")).toBeNull()
  expect(form.getAll("missing")).toEqual([])
  expect(form.has("b")).toBe(true)
  form.delete("a")
  expect(form.has("a")).toBe(false)
  expect([...form.keys()]).toEqual(["b"])
})

test("set replaces the first entry of a name and removes the others", () => {
  let form = new FormData()
  form.append("a", "1")
  form.append("b", "2")
  form.append("a", "3")
  form.set("a", "x")
  expect([...form]).toEqual([
    ["a", "x"],
    ["b", "2"],
  ])
  form.set("c", "new")
  expect([...form.keys()]).toEqual(["a", "b", "c"])
})

test("names and values are converted to strings", () => {
  let form = new FormData()
  form.append(1 as any, 2 as any)
  form.append("s", "\ud800")
  expect(form.get("1")).toBe("2")
  expect(form.get("s")).toBe("\ufffd")
  expect(() => form.append("only one" as any, undefined as any)).not.toThrow()
  expect(form.get("only one")).toBe("undefined")
  expect(() => (form.append as any)("a")).toThrow(TypeError)
})

test("a Blob entry is a File, named blob unless it is one", async () => {
  let form = new FormData()
  let blob = new Blob(["bytes"], { type: "text/plain" })
  form.append("b", blob)
  let entry = form.get("b") as File
  expect(entry instanceof File).toBe(true)
  expect(entry.name).toBe("blob")
  expect(entry.type).toBe("text/plain")
  expect(await entry.text()).toBe("bytes")
  let file = new File(["f"], "kept.txt", { lastModified: 5 })
  form.append("f", file)
  expect((form.get("f") as File).name).toBe("kept.txt")
  // A filename makes a new File over the same bytes.
  form.append("g", file, "renamed.txt")
  let renamed = form.get("g") as File
  expect(renamed).not.toBe(file)
  expect(renamed.name).toBe("renamed.txt")
  expect(renamed.lastModified).toBe(5)
  expect(await renamed.text()).toBe("f")
  form.set("b", blob, "named.bin")
  expect((form.get("b") as File).name).toBe("named.bin")
  // A filename with a value that is no Blob is the other overload's error.
  expect(() => (form.append as any)("x", "text", "name.txt")).toThrow(TypeError)
  expect(() => (form.set as any)("x", "text", "name.txt")).toThrow(TypeError)
})

test("iteration is live and in order", () => {
  let form = new FormData()
  form.append("a", "1")
  form.append("b", "2")
  let seen: string[] = []
  for (let [name, value] of form) {
    seen.push(`${name}=${value}`)
    if (name === "a") form.append("c", "3")
  }
  expect(seen).toEqual(["a=1", "b=2", "c=3"])
  expect([...form.values()]).toEqual(["1", "2", "3"])
  expect([...form.entries()]).toEqual([
    ["a", "1"],
    ["b", "2"],
    ["c", "3"],
  ])
  let calls: unknown[] = []
  let thisArg = {}
  form.forEach(function (this: unknown, value, name, target) {
    calls.push([value, name, target === form, this === thisArg])
  }, thisArg)
  expect(calls).toEqual([
    ["1", "a", true, true],
    ["2", "b", true, true],
    ["3", "c", true, true],
  ])
  expect(() => (form.forEach as any)(5)).toThrow(TypeError)
  let iterator = form.entries()
  expect(Object.prototype.toString.call(iterator)).toBe("[object FormData Iterator]")
  expect(typeof (iterator as any)[Symbol.iterator]).toBe("function")
})

test("the constructor takes no form", () => {
  expect(() => new FormData()).not.toThrow()
  expect(() => new (FormData as any)(undefined)).not.toThrow()
  expect(() => new (FormData as any)(null)).toThrow(TypeError)
  expect(() => new (FormData as any)({})).toThrow(TypeError)
  expect(() => (FormData as any)()).toThrow(TypeError)
  expect(Object.prototype.toString.call(new FormData())).toBe("[object FormData]")
})

test("a member on another object throws Illegal invocation, not the engine's text", () => {
  expect(() => (FormData.prototype.append as Function).call({}, "a", "b")).toThrow(
    "FormData.append: Illegal invocation",
  )
  expect(() => FormData.prototype.get.call(new URLSearchParams(), "a")).toThrow(
    "FormData.get: Illegal invocation",
  )
  expect(() => FormData.prototype.keys.call({})).toThrow("FormData.keys: Illegal invocation")
  let entries = new FormData().entries()
  expect(() => entries.next.call({})).toThrow("FormData Iterator.next: Illegal invocation")
})

test("an app subclasses FormData", () => {
  class Form extends FormData {
    add(name: string) {
      this.append(name, "on")
    }
  }
  let form = new Form()
  form.add("x")
  expect(form instanceof FormData).toBe(true)
  expect(form.get("x")).toBe("on")
})

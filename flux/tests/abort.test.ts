// AbortController and AbortSignal as the DOM Standard defines them: the
// signal is an EventTarget, aborts with a DOMException by default, and has
// AbortSignal.abort, .timeout and .any. That a pending timeout does not keep
// the engine alive is in flux/tests/time.rs (Rust sees the engine end),
// and that a dependent kept only by its listener survives a collection is
// in the flux unit tests (flux/src/tests/abort.rs), which can run the
// collector.
import { expect, test } from "flux:test"
import { serve } from "flux:http"

let sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

// The engine runs while something holds it; an AbortSignal.timeout does
// not, so a test waiting for one keeps a timer of its own.
async function whileHeld<T>(work: Promise<T>): Promise<T> {
  let keep = setTimeout(() => {}, 4000)
  try {
    return await work
  } finally {
    clearTimeout(keep)
  }
}

let aborted = (signal: AbortSignal) =>
  new Promise<Event>((resolve) => signal.addEventListener("abort", resolve, { once: true }))

test("two listeners and onabort each see one abort event", () => {
  let controller = new AbortController()
  let signal = controller.signal
  let order: string[] = []
  signal.addEventListener("abort", (event) =>
    order.push(`a:${event.type}:${event instanceof Event}`),
  )
  signal.onabort = () => order.push("handler")
  signal.addEventListener("abort", (event) => order.push(`b:${event.target === signal}`))
  controller.abort()
  controller.abort()
  expect(order).toEqual(["a:abort:true", "handler", "b:true"])
  expect(signal).toBeInstanceOf(EventTarget)
  expect(signal).toBeInstanceOf(AbortSignal as unknown as abstract new () => AbortSignal)
})

test("the default reason is an AbortError DOMException, and a given reason is kept", () => {
  let controller = new AbortController()
  expect(controller.signal.aborted).toBe(false)
  expect(controller.signal.reason).toBeUndefined()
  controller.abort()
  let reason = controller.signal.reason
  expect(reason).toBeInstanceOf(DOMException)
  expect(reason).toBeInstanceOf(Error)
  expect(reason.name).toBe("AbortError")
  expect(() => controller.signal.throwIfAborted()).toThrow(DOMException)

  for (let given of ["text", 0, null, { custom: true }]) {
    let c = new AbortController()
    c.abort(given)
    expect(c.signal.reason).toBe(given)
  }
})

test("aborting twice keeps the first reason and fires once", () => {
  let controller = new AbortController()
  let fired = 0
  controller.signal.onabort = () => fired++
  controller.abort("first")
  controller.abort("second")
  expect(controller.signal.reason).toBe("first")
  expect(fired).toBe(1)
})

test("AbortSignal.abort gives an aborted signal", () => {
  let signal = AbortSignal.abort()
  expect(signal.aborted).toBe(true)
  expect(signal.reason.name).toBe("AbortError")
  expect(AbortSignal.abort("why").reason).toBe("why")
  expect(() => new (AbortSignal as unknown as new () => AbortSignal)()).toThrow(TypeError)
})

test("AbortSignal.timeout aborts with a TimeoutError", async () => {
  let signal = AbortSignal.timeout(10)
  expect(signal.aborted).toBe(false)
  let event = await whileHeld(aborted(signal))
  expect(event.type).toBe("abort")
  expect(signal.reason).toBeInstanceOf(DOMException)
  expect(signal.reason.name).toBe("TimeoutError")
})

test("AbortSignal.timeout rejects a delay outside unsigned long long", () => {
  expect(() => AbortSignal.timeout(-1)).toThrow(TypeError)
  expect(() => AbortSignal.timeout(Number.NaN)).toThrow(TypeError)
  expect(() => AbortSignal.timeout(Number.POSITIVE_INFINITY)).toThrow(TypeError)
  expect(() => AbortSignal.timeout(2 ** 53)).toThrow(TypeError)
  expect(() => (AbortSignal.timeout as unknown as () => AbortSignal)()).toThrow(TypeError)
  expect(AbortSignal.timeout(0.5).aborted).toBe(false)
})

test("AbortSignal.any with an aborted source is aborted at once", () => {
  let signal = AbortSignal.any([new AbortController().signal, AbortSignal.abort("early")])
  expect(signal.aborted).toBe(true)
  expect(signal.reason).toBe("early")
})

test("AbortSignal.any aborts with its first source's reason", () => {
  let a = new AbortController()
  let b = new AbortController()
  let signal = AbortSignal.any([a.signal, b.signal])
  let order: string[] = []
  a.signal.addEventListener("abort", () => order.push("source"))
  signal.addEventListener("abort", () => order.push("dependent"))
  b.abort("b first")
  a.abort("a later")
  expect(signal.reason).toBe("b first")
  expect(order).toEqual(["dependent", "source"])
  let c = new AbortController()
  let d = AbortSignal.any([c.signal])
  let seen: string[] = []
  c.signal.addEventListener("abort", () => seen.push(`source:${d.aborted}`))
  d.addEventListener("abort", () => seen.push("dependent"))
  c.abort()
  expect(seen).toEqual(["source:true", "dependent"])
})

test("AbortSignal.any of an any follows the original sources", () => {
  let controller = new AbortController()
  let first = AbortSignal.any([controller.signal])
  let second = AbortSignal.any([first])
  let fired: string[] = []
  first.onabort = () => fired.push("first")
  second.onabort = () => fired.push("second")
  controller.abort("root")
  expect(second.reason).toBe("root")
  expect(fired).toEqual(["first", "second"])
})

test("AbortSignal.any takes AbortSignals only", () => {
  expect(() => AbortSignal.any([{} as AbortSignal])).toThrow(TypeError)
  expect(() => AbortSignal.any(1 as unknown as AbortSignal[])).toThrow(TypeError)
  expect(AbortSignal.any([]).aborted).toBe(false)
})

test("fetch aborts through an AbortSignal.any signal", async () => {
  let release: () => void = () => {}
  let server = serve({
    port: 0,
    fetch: () =>
      new Promise<Response>((resolve) => (release = () => resolve(new Response("late")))),
  })
  try {
    let controller = new AbortController()
    let pending = fetch(`http://127.0.0.1:${server.port}/`, {
      signal: AbortSignal.any([controller.signal]),
    })
    await sleep(20)
    controller.abort("stop")
    let reason: unknown = null
    await pending.catch((error) => (reason = error))
    expect(reason).toBe("stop")
  } finally {
    release()
    server.close()
  }
})

test("the inspect methods show the signal's state", () => {
  let key = Symbol.for("nodejs.util.inspect.custom")
  let controller = new AbortController()
  let inspect = (value: object) => (value as unknown as Record<symbol, () => object>)[key]!()
  expect(inspect(controller.signal)).toEqual({ aborted: false, reason: undefined })
  controller.abort("r")
  expect(inspect(controller.signal)).toEqual({ aborted: true, reason: "r" })
  expect(inspect(controller)).toEqual({ signal: controller.signal })
})

test("clearTimeout does not reach an AbortSignal.timeout timer", async () => {
  // The timeout's timer has an id of its own space: the app's next id, or
  // any other, never matches it.
  let id = setTimeout(() => {}, 0)
  let signal = AbortSignal.timeout(10)
  for (let offset = 1; offset <= 3; offset++) clearTimeout(id + offset)
  await whileHeld(aborted(signal))
  expect(signal.reason.name).toBe("TimeoutError")
})

test("AbortSignal and AbortController have the Web IDL shape", () => {
  let controller = new AbortController()
  expect(Object.prototype.toString.call(controller.signal)).toBe("[object AbortSignal]")
  expect(Object.prototype.toString.call(controller)).toBe("[object AbortController]")
  let enumerable = (proto: object) =>
    Object.entries(Object.getOwnPropertyDescriptors(proto))
      .filter(([, descriptor]) => descriptor.enumerable)
      .map(([name]) => name)
      .sort()
  expect(enumerable(AbortSignal.prototype)).toEqual([
    "aborted",
    "onabort",
    "reason",
    "throwIfAborted",
  ])
  expect(enumerable(AbortController.prototype)).toEqual(["abort", "signal"])
})

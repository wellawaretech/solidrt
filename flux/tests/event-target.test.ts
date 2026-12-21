// Event, EventTarget, CustomEvent and the HTML event classes: dispatch as
// the DOM Standard defines it for a target with no parent, the listener
// options, the event handler properties, and the constructors' init
// dictionaries.
import { expect, test } from "flux:test"

const INSPECT_CUSTOM = Symbol.for("nodejs.util.inspect.custom")

test("listeners run in the order they were added", () => {
  let target = new EventTarget()
  let order: string[] = []
  target.addEventListener("x", () => order.push("a"))
  target.addEventListener("x", () => order.push("b"))
  target.addEventListener("y", () => order.push("other type"))
  target.dispatchEvent(new Event("x"))
  expect(order).toEqual(["a", "b"])
})

test("adding the same listener twice adds it once", () => {
  let target = new EventTarget()
  let calls = 0
  let listener = () => calls++
  target.addEventListener("x", listener)
  target.addEventListener("x", listener)
  target.addEventListener("x", listener, { once: true })
  target.dispatchEvent(new Event("x"))
  expect(calls).toBe(1)
})

test("a once listener runs one time", () => {
  let target = new EventTarget()
  let calls = 0
  target.addEventListener("x", () => calls++, { once: true })
  target.dispatchEvent(new Event("x"))
  target.dispatchEvent(new Event("x"))
  expect(calls).toBe(1)
})

test("a listener removed during a dispatch does not run in it", () => {
  let target = new EventTarget()
  let order: string[] = []
  let later = () => order.push("later")
  target.addEventListener("x", () => {
    order.push("first")
    target.removeEventListener("x", later)
  })
  target.addEventListener("x", later)
  target.dispatchEvent(new Event("x"))
  expect(order).toEqual(["first"])
})

test("a listener added during a dispatch runs from the next one", () => {
  let target = new EventTarget()
  let order: string[] = []
  let added = false
  target.addEventListener("x", () => {
    order.push("first")
    if (!added) {
      added = true
      target.addEventListener("x", () => order.push("added"))
    }
  })
  target.dispatchEvent(new Event("x"))
  expect(order).toEqual(["first"])
  target.dispatchEvent(new Event("x"))
  expect(order).toEqual(["first", "first", "added"])
})

test("capture is part of a listener's identity, and capture listeners run first", () => {
  let target = new EventTarget()
  let order: string[] = []
  let listener = (event: Event) => order.push(`${event.eventPhase}`)
  target.addEventListener("x", () => order.push("bubble"))
  target.addEventListener("x", listener)
  target.addEventListener("x", listener, true)
  target.addEventListener("x", () => order.push("capture"), { capture: true })
  target.dispatchEvent(new Event("x"))
  expect(order).toEqual(["2", "capture", "bubble", "2"])
  order = []
  target.removeEventListener("x", listener, { capture: true })
  target.dispatchEvent(new Event("x"))
  expect(order).toEqual(["capture", "bubble", "2"])
})

test("a signal removes its listener when it aborts", () => {
  let target = new EventTarget()
  let controller = new AbortController()
  let calls = 0
  target.addEventListener("x", () => calls++, { signal: controller.signal })
  target.dispatchEvent(new Event("x"))
  controller.abort()
  target.dispatchEvent(new Event("x"))
  expect(calls).toBe(1)
})

test("an already aborted signal adds no listener", () => {
  let target = new EventTarget()
  let calls = 0
  target.addEventListener("x", () => calls++, { signal: AbortSignal.abort() })
  target.dispatchEvent(new Event("x"))
  expect(calls).toBe(0)
})

test("a signal option that is no AbortSignal throws", () => {
  let target = new EventTarget()
  expect(() => target.addEventListener("x", () => {}, { signal: {} as AbortSignal })).toThrow(
    TypeError,
  )
})

test("an object with handleEvent is a listener, called with itself as this", () => {
  let target = new EventTarget()
  let seen: unknown[] = []
  let listener = {
    handleEvent(event: Event) {
      seen.push(this, event.type)
    },
  }
  target.addEventListener("x", listener)
  target.dispatchEvent(new Event("x"))
  expect(seen[0]).toBe(listener)
  expect(seen[1]).toBe("x")
})

test("stopImmediatePropagation stops the listeners after it", () => {
  let target = new EventTarget()
  let order: string[] = []
  target.addEventListener("x", (event) => {
    order.push("a")
    event.stopImmediatePropagation()
  })
  target.addEventListener("x", () => order.push("b"))
  target.dispatchEvent(new Event("x"))
  expect(order).toEqual(["a"])
})

test("stopPropagation in a capture listener stops the others", () => {
  let target = new EventTarget()
  let order: string[] = []
  target.addEventListener(
    "x",
    (event) => {
      order.push("capture")
      event.stopPropagation()
    },
    true,
  )
  target.addEventListener("x", () => order.push("capture 2"), true)
  target.addEventListener("x", () => order.push("bubble"))
  target.dispatchEvent(new Event("x"))
  expect(order).toEqual(["capture", "capture 2"])
})

test("preventDefault cancels a cancelable event only, and not from a passive listener", () => {
  let target = new EventTarget()
  target.addEventListener("x", (event) => event.preventDefault())
  let plain = new Event("x")
  expect(target.dispatchEvent(plain)).toBe(true)
  expect(plain.defaultPrevented).toBe(false)
  let cancelable = new Event("x", { cancelable: true })
  expect(target.dispatchEvent(cancelable)).toBe(false)
  expect(cancelable.defaultPrevented).toBe(true)

  let passive = new EventTarget()
  passive.addEventListener("x", (event) => event.preventDefault(), { passive: true })
  let event = new Event("x", { cancelable: true })
  expect(passive.dispatchEvent(event)).toBe(true)
  expect(event.defaultPrevented).toBe(false)
})

test("dispatching an event that is being dispatched throws an InvalidStateError", () => {
  let target = new EventTarget()
  let thrown: unknown = null
  target.addEventListener("x", (event) => {
    try {
      target.dispatchEvent(event)
    } catch (error) {
      thrown = error
    }
  })
  target.dispatchEvent(new Event("x"))
  expect(thrown).toBeInstanceOf(DOMException)
  expect((thrown as DOMException).name).toBe("InvalidStateError")
})

test("dispatchEvent takes an Event only", () => {
  let target = new EventTarget()
  expect(() => target.dispatchEvent({ type: "x" } as Event)).toThrow(TypeError)
})

test("a throwing listener does not stop the next one, and its error is reported", () => {
  let target = new EventTarget()
  let order: string[] = []
  let reported: unknown = null
  addEventListener("error", (event) => {
    reported = event.error
    event.preventDefault()
  })
  let boom = new Error("listener threw")
  target.addEventListener("x", () => {
    throw boom
  })
  target.addEventListener("x", () => order.push("next"))
  target.dispatchEvent(new Event("x"))
  expect(order).toEqual(["next"])
  expect(reported).toBe(boom)
})

test("target, currentTarget, eventPhase and composedPath during and after a dispatch", () => {
  let target = new EventTarget()
  let event = new Event("x")
  let during: unknown[] = []
  target.addEventListener("x", (e) =>
    during.push(e.target, e.currentTarget, e.eventPhase, e.composedPath()),
  )
  expect(event.composedPath()).toEqual([])
  target.dispatchEvent(event)
  expect(during[0]).toBe(target)
  expect(during[1]).toBe(target)
  expect(during[2]).toBe(Event.AT_TARGET)
  expect((during[3] as unknown[])[0]).toBe(target)
  expect(event.target).toBe(target)
  expect(event.currentTarget).toBeNull()
  expect(event.eventPhase).toBe(Event.NONE)
  expect(event.composedPath()).toEqual([])
  expect(event.isTrusted).toBe(false)
})

test("CustomEvent carries its detail", () => {
  let target = new EventTarget()
  let detail: unknown = undefined
  target.addEventListener("x", (event) => (detail = (event as CustomEvent<{ n: number }>).detail))
  target.dispatchEvent(new CustomEvent("x", { detail: { n: 1 } }))
  expect(detail).toEqual({ n: 1 })
  expect(new CustomEvent("x").detail).toBeNull()
})

test("a subclass of EventTarget is a target", () => {
  class Counter extends EventTarget {
    count = 0
    increment() {
      this.count++
      this.dispatchEvent(new CustomEvent("change", { detail: this.count }))
    }
  }
  let counter = new Counter()
  let seen: number[] = []
  counter.addEventListener("change", (event) => seen.push((event as CustomEvent<number>).detail))
  counter.increment()
  counter.increment()
  expect(seen).toEqual([1, 2])
  expect(counter).toBeInstanceOf(EventTarget)
})

test("the methods throw on an object that is no target", () => {
  let fake = Object.create(EventTarget.prototype) as EventTarget
  expect(() => fake.addEventListener("x", () => {})).toThrow(TypeError)
})

test("event handler properties keep their place in the listener list", () => {
  let signal = new AbortController().signal
  let order: string[] = []
  signal.addEventListener("abort", () => order.push("first"))
  signal.onabort = () => order.push("handler")
  signal.addEventListener("abort", () => order.push("last"))
  // Replacing the handler keeps its place.
  signal.onabort = () => order.push("replaced")
  signal.dispatchEvent(new Event("abort"))
  expect(order).toEqual(["first", "replaced", "last"])
  // null takes it out; the next assignment comes back at the end.
  signal.onabort = null
  expect(signal.onabort).toBeNull()
  signal.onabort = () => order.push("again")
  order = []
  signal.dispatchEvent(new Event("abort"))
  expect(order).toEqual(["first", "last", "again"])
  // A value that is no object reads back as null.
  ;(signal as { onabort: unknown }).onabort = 5
  expect(signal.onabort).toBeNull()
})

test("a handler that returns false cancels the event", () => {
  let signal = new AbortController().signal
  signal.onabort = () => false as unknown as void
  let event = new Event("abort", { cancelable: true })
  expect(signal.dispatchEvent(event)).toBe(false)
})

test("the event constructors read their init dictionaries", () => {
  let event = new Event("x", { bubbles: true, cancelable: true, composed: true })
  expect([event.type, event.bubbles, event.cancelable, event.composed]).toEqual([
    "x",
    true,
    true,
    true,
  ])
  expect(typeof event.timeStamp).toBe("number")

  let message = new MessageEvent("message", { data: 1, origin: "ws://h", lastEventId: "7" })
  expect([
    message.data,
    message.origin,
    message.lastEventId,
    message.source,
    message.ports,
  ]).toEqual([1, "ws://h", "7", null, []])
  let empty = new MessageEvent("message")
  expect([empty.data, empty.origin, empty.lastEventId]).toEqual([null, "", ""])
  expect(Object.isFrozen(empty.ports)).toBe(true)
  expect(empty.ports).toBe(empty.ports)
  // flux has no window or MessagePort: an app's own source and ports are
  // kept as given, the ports frozen.
  let source = { name: "a source" }
  let port = { name: "a port" }
  let given = new MessageEvent("message", {
    source: source as unknown as null,
    ports: [port] as unknown as never[],
  })
  expect(given.source).toBe(source)
  expect(given.ports).toEqual([port])
  expect(Object.isFrozen(given.ports)).toBe(true)

  // The legacy codes, on the class and on an instance.
  expect([
    DOMException.INDEX_SIZE_ERR,
    DOMException.ABORT_ERR,
    DOMException.DATA_CLONE_ERR,
  ]).toEqual([1, 20, 25])
  let abort = new DOMException("m", "AbortError")
  expect([abort.code, abort.ABORT_ERR, abort.TIMEOUT_ERR]).toEqual([20, 20, 23])

  let close = new CloseEvent("close", { code: 1000, reason: "done", wasClean: true })
  expect([close.code, close.reason, close.wasClean]).toEqual([1000, "done", true])
  expect([new CloseEvent("close").code, new CloseEvent("close").reason]).toEqual([0, ""])

  let error = new Error("e")
  let errorEvent = new ErrorEvent("error", { message: "m", error, lineno: 3 })
  expect([
    errorEvent.message,
    errorEvent.filename,
    errorEvent.lineno,
    errorEvent.colno,
    errorEvent.error,
  ]).toEqual(["m", "", 3, 0, error])

  let promise = Promise.resolve()
  let rejection = new PromiseRejectionEvent("unhandledrejection", { promise, reason: 1 })
  expect(rejection.promise).toBe(promise)
  expect(rejection.reason).toBe(1)
  expect(
    () => new PromiseRejectionEvent("unhandledrejection", {} as PromiseRejectionEventInit),
  ).toThrow(TypeError)

  expect(() => new (Event as unknown as new () => Event)()).toThrow(TypeError)
  expect(() => new Event("x", 1 as unknown as EventInit)).toThrow(TypeError)
})

test("the phase constants are on Event and its instances", () => {
  expect([Event.NONE, Event.CAPTURING_PHASE, Event.AT_TARGET, Event.BUBBLING_PHASE]).toEqual([
    0, 1, 2, 3,
  ])
  expect(new Event("x").AT_TARGET).toBe(2)
})

test("the inspect method of an Event shows its type and public fields", () => {
  let inspect = (value: object) =>
    (value as unknown as Record<symbol, () => object>)[INSPECT_CUSTOM]!()
  expect(inspect(new Event("x", { cancelable: true }))).toMatchObject({
    type: "x",
    defaultPrevented: false,
    cancelable: true,
  })
  expect(inspect(new CustomEvent("x", { detail: 2 }))).toMatchObject({ type: "x", detail: 2 })
  expect(inspect(new CloseEvent("close", { code: 1000 }))).toMatchObject({
    type: "close",
    code: 1000,
    wasClean: false,
  })
  expect(inspect(new EventTarget())).toEqual({})
  class Store extends EventTarget {
    count = 3
  }
  expect(inspect(new Store())).toEqual({ count: 3 })
})

test("the classes have the Web IDL shape", () => {
  let tag = (value: unknown) => Object.prototype.toString.call(value)
  expect(tag(new Event("x"))).toBe("[object Event]")
  expect(tag(new EventTarget())).toBe("[object EventTarget]")
  expect(tag(new CustomEvent("x"))).toBe("[object CustomEvent]")
  expect(tag(new MessageEvent("x"))).toBe("[object MessageEvent]")
  expect(tag(new CloseEvent("x"))).toBe("[object CloseEvent]")
  expect(tag(new ErrorEvent("x"))).toBe("[object ErrorEvent]")
  let promise = Promise.resolve()
  expect(tag(new PromiseRejectionEvent("x", { promise }))).toBe("[object PromiseRejectionEvent]")
  let keys: string[] = []
  for (let key in new CustomEvent("x")) keys.push(key)
  expect(keys).toContain("detail")
  expect(keys).toContain("type")
  expect(keys).toContain("preventDefault")
  expect(Object.keys(EventTarget.prototype).sort()).toEqual([
    "addEventListener",
    "dispatchEvent",
    "removeEventListener",
  ])
  expect(globalThis).toBeInstanceOf(EventTarget)
  // Node's name for the global, not the inherited "EventTarget".
  expect(tag(globalThis)).toBe("[object global]")
})

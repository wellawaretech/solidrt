// The global object as an EventTarget: an uncaught error fires a
// cancelable `error` event on it first, `reportError` reports through the
// same path, and `onerror` is HTML's special handler. Under flux:test an
// uncaught error that no listener cancelled fails the test, so every case
// here cancels; that an uncancelled one reaches the log and the host, that
// a throw in an `error` listener does too, and the module's own throws, are
// in flux/tests/promises.rs. Each test takes its listeners off at its end.
import { expect, test } from "flux:test"

let sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

// Cancel every `error` event while `run` runs, and return them.
async function catching(run: () => Promise<void> | void): Promise<ErrorEvent[]> {
  let seen: ErrorEvent[] = []
  let listener = (event: ErrorEvent) => {
    seen.push(event)
    event.preventDefault()
  }
  addEventListener("error", listener)
  try {
    await run()
  } finally {
    removeEventListener("error", listener)
  }
  return seen
}

test("the global is an EventTarget", () => {
  expect(globalThis).toBeInstanceOf(EventTarget)
  expect(typeof addEventListener).toBe("function")
  expect(typeof removeEventListener).toBe("function")
  expect(typeof dispatchEvent).toBe("function")
  let seen = 0
  let listener = () => seen++
  addEventListener("custom", listener)
  dispatchEvent(new Event("custom"))
  globalThis.dispatchEvent(new Event("custom"))
  removeEventListener("custom", listener)
  dispatchEvent(new Event("custom"))
  expect(seen).toBe(2)
})

test("a throw in a timer callback fires error on the global with the thrown value", async () => {
  let boom = new Error("timer threw")
  let seen = await catching(async () => {
    setTimeout(() => {
      throw boom
    }, 0)
    await sleep(20)
  })
  expect(seen).toHaveLength(1)
  let event = seen[0]!
  expect(event).toBeInstanceOf(ErrorEvent)
  expect(event.error).toBe(boom)
  expect(event.message).toBe("Uncaught Error: timer threw")
  expect(event.cancelable).toBe(true)
  expect(event.isTrusted).toBe(true)
  expect([event.filename, event.lineno, event.colno]).toEqual(["", 0, 0])
})

test("the event's message words the thrown value as the browsers do", async () => {
  let thrown: unknown[] = [
    42,
    null,
    { a: 1 },
    "text",
    new DOMException("dm", "AbortError"),
    new TypeError("te"),
  ]
  let seen = await catching(async () => {
    for (let value of thrown) {
      setTimeout(() => {
        throw value
      }, 0)
    }
    await sleep(20)
  })
  expect(seen.map((event) => event.message)).toEqual([
    "Uncaught 42",
    "Uncaught null",
    "Uncaught [object Object]",
    "Uncaught text",
    "Uncaught AbortError: dm",
    "Uncaught TypeError: te",
  ])
  expect(seen[4]!.error).toBe(thrown[4])
})

test("onerror gets the message, source, line, column and error, and true cancels", async () => {
  let args: unknown[] = []
  onerror = (...received: unknown[]) => {
    args = received
    return true
  }
  try {
    let boom = new DOMException("handler sees it", "TimeoutError")
    setTimeout(() => {
      throw boom
    }, 0)
    await sleep(20)
    expect(args).toEqual(["Uncaught TimeoutError: handler sees it", "", 0, 0, boom])
  } finally {
    onerror = null
  }
})

test("reportError fires error on the global", async () => {
  let seen = await catching(() => reportError("a string"))
  expect(seen.map((event) => [event.error, event.message])).toEqual([
    ["a string", "Uncaught a string"],
  ])
  expect(() => (reportError as unknown as () => void)()).toThrow(TypeError)
})

test("the global's handler properties exist and start null", () => {
  expect(onerror).toBeNull()
  expect(onunhandledrejection).toBeNull()
  expect(onrejectionhandled).toBeNull()
})

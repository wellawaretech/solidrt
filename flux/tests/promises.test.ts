// Promises and async functions on the engine's job queue.
import { expect, test } from "flux:test"

test("Promise.resolve", async () => {
  expect(await Promise.resolve("resolved")).toBe("resolved")
})

test("a then chain", async () => {
  expect(
    await Promise.resolve(1)
      .then((v) => v + 1)
      .then((v) => v * 3),
  ).toBe(6)
})

test("catch", async () => {
  expect(await Promise.reject(new Error("boom")).catch((e: Error) => e.message)).toBe("boom")
})

test("Promise.all", async () => {
  expect(
    await Promise.all([Promise.resolve("a"), Promise.resolve("b"), Promise.resolve("c")]),
  ).toEqual(["a", "b", "c"])
})

test("an async function", async () => {
  let a = await Promise.resolve("hello")
  let b = await Promise.resolve(" world")
  expect(a + b).toBe("hello world")
})

// -- The global's rejection events --
// An unhandled rejection fires a cancelable `unhandledrejection` on the
// global first. Under flux:test one that no listener cancelled fails the
// test, so every case here cancels; that an uncancelled one reaches the log
// and the host is in flux/tests/promises.rs.

let sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

test("unhandledrejection carries the promise and the reason, in order", async () => {
  let seen: [unknown, boolean][] = []
  let listener = (event: PromiseRejectionEvent) => {
    seen.push([event.reason, event.promise instanceof Promise])
    event.preventDefault()
  }
  addEventListener("unhandledrejection", listener)
  let first = Promise.reject("first")
  Promise.reject("second")
  await sleep(5)
  removeEventListener("unhandledrejection", listener)
  expect(seen).toEqual([
    ["first", true],
    ["second", true],
  ])
  first.catch(() => {})
})

test("onunhandledrejection is the handler property", async () => {
  let reasons: unknown[] = []
  globalThis.onunhandledrejection = (event) => {
    reasons.push(event.reason)
    event.preventDefault()
  }
  Promise.reject(42)
  await sleep(5)
  globalThis.onunhandledrejection = null
  expect(reasons).toEqual([42])
})

test("rejectionhandled fires for a handler attached after the report", async () => {
  let handled: unknown[] = []
  let cancel = (event: PromiseRejectionEvent) => event.preventDefault()
  let onHandled = (event: PromiseRejectionEvent) => handled.push(event.reason)
  addEventListener("unhandledrejection", cancel)
  addEventListener("rejectionhandled", onHandled)
  let early = Promise.reject("early")
  early.catch(() => {})
  let late = Promise.reject("late")
  await sleep(5)
  late.catch(() => {})
  await sleep(5)
  removeEventListener("unhandledrejection", cancel)
  removeEventListener("rejectionhandled", onHandled)
  expect(handled).toEqual(["late"])
})

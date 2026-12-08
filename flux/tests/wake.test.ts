// flux:wake. The test host keeps the wakes in its engine instead of
// arming them, so every set answers at once with `exact` as asked, and no
// schedule file is read or written.
import { expect, test } from "flux:test"
import { cancelWake, scheduledWakes, scheduleWake } from "flux:wake"

// An hour and a day in ms: a wake far enough out that nothing fires.
const HOUR_MS = 3_600_000
const DAY_MS = 24 * HOUR_MS

test("scheduleWake resolves with the frozen record, exact as asked", async () => {
  let at = Date.now() + HOUR_MS
  let record = await scheduleWake("sync", { at, every: DAY_MS, data: "kind=sync", exact: true })
  expect(record).toEqual({ id: "sync", at, every: DAY_MS, data: "kind=sync", exact: true, missed: false })
  expect(Object.isFrozen(record)).toBe(true)
  let plain = await scheduleWake("plain", { at })
  expect(plain).toEqual({ id: "plain", at, data: "", exact: false, missed: false })
  expect("every" in plain).toBe(false)
})

test("a second set with the same id replaces the first", async () => {
  let at = Date.now() + HOUR_MS
  await scheduleWake("reminder", { at, data: "first" })
  await scheduleWake("reminder", { at: at + HOUR_MS, data: "second" })
  let list = await scheduledWakes()
  expect(list.map((record) => [record.id, record.data, record.at])).toEqual([["reminder", "second", at + HOUR_MS]])
})

test("scheduledWakes lists the wakes in the order they were first set", async () => {
  let at = Date.now() + HOUR_MS
  await scheduleWake("a", { at })
  await scheduleWake("b", { at })
  await scheduleWake("a", { at: at + 1 })
  expect((await scheduledWakes()).map((record) => record.id)).toEqual(["a", "b"])
})

test("cancelWake answers true, then false", async () => {
  await scheduleWake("once", { at: Date.now() + HOUR_MS })
  expect(await cancelWake("once")).toBe(true)
  expect(await cancelWake("once")).toBe(false)
  expect(await scheduledWakes()).toEqual([])
})

test("a bad id throws a TypeError", () => {
  expect(() => scheduleWake(42 as unknown as string, { at: 0 })).toThrow(TypeError)
  expect(() => scheduleWake(42 as unknown as string, { at: 0 })).toThrow("scheduleWake: pass the wake id as a string")
  expect(() => scheduleWake("", { at: 0 })).toThrow("scheduleWake: the wake id must not be empty")
  expect(() => cancelWake("")).toThrow(TypeError)
})

test("bad options throw", () => {
  expect(() => scheduleWake("x", null as unknown as { at: number })).toThrow(TypeError)
  expect(() => scheduleWake("x", { at: Number.NaN })).toThrow(RangeError)
  expect(() => scheduleWake("x", { at: Number.POSITIVE_INFINITY })).toThrow(RangeError)
  expect(() => scheduleWake("x", { at: -1 })).toThrow(RangeError)
  expect(() => scheduleWake("x", { at: 0, every: 0 })).toThrow(RangeError)
  expect(() => scheduleWake("x", { at: 0, every: 0 })).toThrow("scheduleWake: every must be a whole number of ms above zero")
  expect(() => scheduleWake("x", { at: 0, data: 1 as unknown as string })).toThrow(TypeError)
  expect(() => scheduleWake("x", { at: 0, exact: "yes" as unknown as boolean })).toThrow(TypeError)
})

test("the id prefix of notifications is reserved", async () => {
  await expect(scheduleWake("notify:x", { at: Date.now() + HOUR_MS })).rejects.toThrow(TypeError)
  await expect(scheduleWake("notify:x", { at: Date.now() + HOUR_MS })).rejects.toThrow(
    'scheduleWake: the id prefix "notify:" is reserved',
  )
})

test("the test host reports wakes available, and the exact-wake permission reads a state", () => {
  expect(Flux.availability("wake")).toBe("available")
  expect(["granted", "denied", "prompt"]).toContain(Flux.permission("exact-wake"))
})

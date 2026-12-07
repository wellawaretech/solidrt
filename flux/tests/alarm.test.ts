// flux:alarm. The test host keeps the alarms in its engine instead of
// arming them, so every set answers at once with `exact` as asked, and no
// schedule file is read or written.
import { expect, test } from "flux:test"
import { clearAlarm, listAlarms, setAlarm } from "flux:alarm"

// An hour and a day in ms: an alarm far enough out that nothing fires.
const HOUR_MS = 3_600_000
const DAY_MS = 24 * HOUR_MS

test("setAlarm resolves with the frozen record, exact as asked", async () => {
  let at = Date.now() + HOUR_MS
  let record = await setAlarm("sync", { at, every: DAY_MS, data: "kind=sync", exact: true })
  expect(record).toEqual({ id: "sync", at, every: DAY_MS, data: "kind=sync", exact: true, missed: false })
  expect(Object.isFrozen(record)).toBe(true)
  let plain = await setAlarm("plain", { at })
  expect(plain).toEqual({ id: "plain", at, data: "", exact: false, missed: false })
  expect("every" in plain).toBe(false)
})

test("a second set with the same id replaces the first", async () => {
  let at = Date.now() + HOUR_MS
  await setAlarm("reminder", { at, data: "first" })
  await setAlarm("reminder", { at: at + HOUR_MS, data: "second" })
  let list = await listAlarms()
  expect(list.map((record) => [record.id, record.data, record.at])).toEqual([["reminder", "second", at + HOUR_MS]])
})

test("listAlarms lists the alarms in the order they were first set", async () => {
  let at = Date.now() + HOUR_MS
  await setAlarm("a", { at })
  await setAlarm("b", { at })
  await setAlarm("a", { at: at + 1 })
  expect((await listAlarms()).map((record) => record.id)).toEqual(["a", "b"])
})

test("clearAlarm answers true, then false", async () => {
  await setAlarm("once", { at: Date.now() + HOUR_MS })
  expect(await clearAlarm("once")).toBe(true)
  expect(await clearAlarm("once")).toBe(false)
  expect(await listAlarms()).toEqual([])
})

test("a bad id throws a TypeError", () => {
  expect(() => setAlarm(42 as unknown as string, { at: 0 })).toThrow(TypeError)
  expect(() => setAlarm(42 as unknown as string, { at: 0 })).toThrow("setAlarm: pass the alarm id as a string")
  expect(() => setAlarm("", { at: 0 })).toThrow("setAlarm: the alarm id must not be empty")
  expect(() => clearAlarm("")).toThrow(TypeError)
})

test("bad options throw", () => {
  expect(() => setAlarm("x", null as unknown as { at: number })).toThrow(TypeError)
  expect(() => setAlarm("x", { at: Number.NaN })).toThrow(RangeError)
  expect(() => setAlarm("x", { at: Number.POSITIVE_INFINITY })).toThrow(RangeError)
  expect(() => setAlarm("x", { at: -1 })).toThrow(RangeError)
  expect(() => setAlarm("x", { at: 0, every: 0 })).toThrow(RangeError)
  expect(() => setAlarm("x", { at: 0, every: 0 })).toThrow("setAlarm: every must be a whole number of ms above zero")
  expect(() => setAlarm("x", { at: 0, data: 1 as unknown as string })).toThrow(TypeError)
  expect(() => setAlarm("x", { at: 0, exact: "yes" as unknown as boolean })).toThrow(TypeError)
})

test("the test host reports alarms available, and the exact-alarm permission reads a state", () => {
  expect(Flux.availability("alarm")).toBe("available")
  expect(["granted", "denied", "prompt"]).toContain(Flux.permission("exact-alarm"))
})

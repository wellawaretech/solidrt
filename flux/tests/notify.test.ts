// flux:notify. The test host keeps the notifications in its engine instead
// of posting them, so every set answers at once with `kind` as asked, and
// no store file is read or written.
import { cancelNotification, notifications, notify } from "flux:notify"
import { expect, test } from "flux:test"

// An hour and a day in ms: a notification far enough out that nothing fires.
const HOUR_MS = 3_600_000
const DAY_MS = 24 * HOUR_MS

test("notify resolves with the frozen record, the defaults filled", async () => {
  let record = await notify("hello", { title: "Hello" })
  expect(record).toEqual({
    id: "hello",
    title: "Hello",
    body: "",
    sound: "default",
    actions: [],
    kind: "notification",
    quiet: false,
  })
  expect(Object.isFrozen(record)).toBe(true)
  expect(Object.isFrozen(record.actions)).toBe(true)
  expect("at" in record).toBe(false)
  expect("every" in record).toBe(false)
})

test("notify gives back every option, kind as asked", async () => {
  let at = Date.now() + HOUR_MS
  let record = await notify("standup", {
    title: "Standup",
    body: "In five minutes",
    at,
    every: DAY_MS,
    sound: "none",
    actions: [{ id: "snooze", label: "Snooze" }, { id: "open", label: "Open", opens: true }],
    kind: "alarm",
    quiet: true,
  })
  expect(record).toEqual({
    id: "standup",
    title: "Standup",
    body: "In five minutes",
    at,
    every: DAY_MS,
    sound: "none",
    actions: [
      { id: "snooze", label: "Snooze", opens: false },
      { id: "open", label: "Open", opens: true },
    ],
    kind: "alarm",
    quiet: true,
  })
  expect(Object.isFrozen(record.actions[0])).toBe(true)
})

test("the alarm kind sounds as an alarm by default", async () => {
  let record = await notify("wake-up", { title: "Wake up", at: Date.now() + HOUR_MS, kind: "alarm" })
  expect(record.sound).toBe("alarm")
})

test("a second set with the same id replaces the first", async () => {
  let at = Date.now() + HOUR_MS
  await notify("reminder", { title: "First", at })
  await notify("reminder", { title: "Second", at: at + HOUR_MS })
  let list = await notifications()
  expect(list.map((record) => [record.id, record.title, record.at])).toEqual([["reminder", "Second", at + HOUR_MS]])
})

test("notifications lists the timed ones in the order they were first set", async () => {
  let at = Date.now() + HOUR_MS
  await notify("a", { title: "A", at })
  await notify("now", { title: "Now" })
  await notify("b", { title: "B", at })
  await notify("a", { title: "A again", at: at + 1 })
  expect((await notifications()).map((record) => record.id)).toEqual(["a", "b"])
})

test("cancelNotification answers true, then false", async () => {
  await notify("once", { title: "Once", at: Date.now() + HOUR_MS })
  expect(await cancelNotification("once")).toBe(true)
  expect(await cancelNotification("once")).toBe(false)
  expect(await notifications()).toEqual([])
})

test("a bad id throws a TypeError", async () => {
  expect(() => notify(42 as unknown as string, { title: "x" })).toThrow(TypeError)
  expect(() => notify(42 as unknown as string, { title: "x" })).toThrow("notify: pass the notification id as a string")
  expect(() => notify("", { title: "x" })).toThrow("notify: the notification id must not be empty")
  expect(() => cancelNotification("")).toThrow(TypeError)
  await expect(notify("notify:x", { title: "x" })).rejects.toThrow(TypeError)
  await expect(notify("notify:x", { title: "x" })).rejects.toThrow('notify: the id prefix "notify:" is reserved')
})

test("bad options throw", () => {
  let bad = (options: unknown) => () => notify("x", options as { title: string })
  expect(bad(null)).toThrow(TypeError)
  expect(bad({})).toThrow(TypeError)
  expect(bad({ title: "" })).toThrow("notify: title must not be empty")
  expect(bad({ title: 1 })).toThrow(TypeError)
  expect(bad({ title: "x", body: 1 })).toThrow(TypeError)
  expect(bad({ title: "x", at: Number.NaN })).toThrow(RangeError)
  expect(bad({ title: "x", at: Number.POSITIVE_INFINITY })).toThrow(RangeError)
  expect(bad({ title: "x", at: -1 })).toThrow(RangeError)
  expect(bad({ title: "x", at: 0, every: 0 })).toThrow(RangeError)
  expect(bad({ title: "x", every: DAY_MS })).toThrow(TypeError)
  expect(bad({ title: "x", every: DAY_MS })).toThrow("notify: every needs at, the time of the first one")
  expect(bad({ title: "x", sound: "loud" })).toThrow(TypeError)
  expect(bad({ title: "x", sound: "loud" })).toThrow('notify: unknown sound "loud"; one of default, alarm or none')
  expect(bad({ title: "x", kind: "siren" })).toThrow(TypeError)
  expect(bad({ title: "x", quiet: "yes" })).toThrow(TypeError)
  expect(bad({ title: "x", actions: "snooze" })).toThrow(TypeError)
})

test("bad actions throw", () => {
  let bad = (actions: unknown) => () => notify("x", { title: "x", actions: actions as [] })
  let action = (id: string) => ({ id, label: id })
  expect(bad([action("a"), action("b"), action("c"), action("d")])).toThrow(RangeError)
  expect(bad([action("a"), action("b"), action("c"), action("d")])).toThrow(
    "notify: a notification carries at most 3 actions",
  )
  expect(bad([action("a"), action("a")])).toThrow(TypeError)
  expect(bad([action("a"), action("a")])).toThrow('notify: the action id "a" is used twice')
  expect(bad([{ id: "", label: "x" }])).toThrow(TypeError)
  expect(bad([{ id: "a", label: "" }])).toThrow(TypeError)
  expect(bad([{ id: "a" }])).toThrow(TypeError)
  expect(bad([{ id: "a", label: "x", opens: 1 }])).toThrow(TypeError)
  expect(bad(["a"])).toThrow(TypeError)
})

test("the test host reports notifications available, and the permissions read a state", () => {
  expect(Flux.availability("notify")).toBe("available")
  expect(["granted", "denied", "prompt"]).toContain(Flux.permission("notify"))
  expect(["granted", "denied", "prompt"]).toContain(Flux.permission("alarm"))
})

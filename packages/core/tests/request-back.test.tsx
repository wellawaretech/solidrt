// requestBack runs the onBack stack from the app: the most recent handler
// first, the first that prevents ends it, and the return value says whether one
// did. It never takes the platform's default, which would end the app.

import { test, expect } from "@solidrt/test"
import { onBack, onQuit, requestBack } from "@solidrt/core"

test("requestBack offers a back to the handlers, the last one first, and says whether one took it", async (app) => {
  await app.mount(() => <text>here</text>)
  let seen: string[] = []
  let taken = ""
  let step = (name: string) =>
    onBack((e) => {
      seen.push(name)
      if (name === taken) e.preventDefault()
    })
  let quits = 0
  let cleanups = [step("screen"), step("dialog")]
  let offQuit = onQuit(() => {
    quits++
  })
  try {
    taken = "dialog"
    expect(requestBack()).toBe(true)
    expect(seen).toEqual(["dialog"])
    seen.length = 0
    taken = "screen"
    expect(requestBack()).toBe(true)
    expect(seen).toEqual(["dialog", "screen"])
    seen.length = 0
    taken = ""
    expect(requestBack()).toBe(false)
    expect(seen).toEqual(["dialog", "screen"])
  } finally {
    for (let cleanup of cleanups) cleanup()
  }
  // Nothing took it, and the app goes on: an exit would run onQuit first.
  expect(requestBack()).toBe(false)
  await app.frame()
  offQuit()
  expect(quits).toBe(0)
  expect(app.find({ text: "here" }).visible).toBe(true)
})

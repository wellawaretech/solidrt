import { test, expect } from "@solidrt/test"

// The entry is imported inside the test: importing it starts the app.
test("the app starts, comes to rest and counts taps", async app => {
  let root = await app.load(() => import("@/index.tsx"))
  await app.settle()
  expect(root.find({ text: "The Solid Runtime" }).visible).toBe(true)

  await app.tap(root.find({ text: "Taps: 0" }))
  expect(root.find({ text: "Taps: 1" }).visible).toBe(true)
})

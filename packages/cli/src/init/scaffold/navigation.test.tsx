import { test, expect } from "@solidrt/test"

test("About opens, and back returns home", async app => {
  let root = await app.load(() => import("@/index.tsx"))
  await app.tap(root.find({ text: "About" }))
  await app.settle()
  expect(root.find({ text: "About this app" }).visible).toBe(true)

  await app.tap(root.find({ text: "Back" }))
  await app.settle()
  expect(root.find({ text: "The Solid Runtime" }).visible).toBe(true)
})

import { file } from "flux:fs"
import { expect, test } from "@solidrt/test"
import { addBook, setRead } from "../src/books"

// From the title of a book to the middle of its check box.
const CHECK_BOX_OFFSET = 18

test("the check box marks a book as read", async (app) => {
  await addBook({ key: "OL1W", title: "Dune", author: "Frank Herbert" })
  let root = await app.load(() => import("../src/index.tsx"))
  await app.settle()
  let title = root.find({ text: "Dune" }).box
  await app.tap({ x: title.x - CHECK_BOX_OFFSET, y: title.y + title.height })
  await app.settle()
  await app.tap(root.find({ text: "Dune" }))
  await app.settle()
  expect(root.find({ text: "Mark as not read" }).visible).toBe(true)
})

test("the app saves the switch", async (app) => {
  let root = await app.load(() => import("../src/index.tsx"))
  await app.settle()
  await app.tap(root.find({ label: "hide finished" }))
  await app.settle()
  expect(await file("settings.json").json()).toEqual({ hideRead: true })
})

test("the app reads the saved switch when it starts", async (app) => {
  await addBook({ key: "OL1W", title: "Dune", author: "Frank Herbert" })
  await setRead("OL1W", true)
  await file("settings.json").write(JSON.stringify({ hideRead: true }))
  let root = await app.load(() => import("../src/index.tsx"))
  await app.settle()
  expect(root.find({ text: "No books to show." }).visible).toBe(true)
})

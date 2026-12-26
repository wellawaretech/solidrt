import { serve } from "flux:http"
import { expect, test } from "@solidrt/test"
import { addBook, catalog } from "../src/books"

let dune = { key: "OL1W", title: "Dune", author: "Frank Herbert" }
let emma = { key: "OL2W", title: "Emma", author: "Jane Austen" }

// Starts a catalog on this computer. It has one book, Dune.
function startCatalog(status = 200) {
  let found = [{ key: "/works/OL1W", title: "Dune", author_name: ["Frank Herbert"] }]
  let server = serve({
    port: 0,
    host: "127.0.0.1",
    fetch: (request) => {
      let docs = request.url.includes("q=dune") ? found : []
      return Response.json({ docs }, { status })
    },
  })
  catalog.url = `http://127.0.0.1:${server.port}`
  return server
}

test("a book from the search goes on the list", async (app) => {
  let server = startCatalog()
  let root = await app.load(() => import("../src/index.tsx"))
  await app.settle()
  expect(root.find({ text: "No books to show." }).visible).toBe(true)

  await app.tap(root.find({ text: "Add a book" }))
  await app.settle()
  await app.type("dune")
  await app.tap(root.find({ text: "Search" }))
  await app.settle()
  await app.tap(root.find({ text: "Add" }))
  await app.settle()

  expect(root.find({ text: "Reading list" }).visible).toBe(true)
  expect(root.find({ text: "Dune" }).visible).toBe(true)
  server.close()
})

test("a failed search shows the error and can start again", async (app) => {
  let broken = startCatalog(500)
  let root = await app.load(() => import("../src/index.tsx"))
  await app.settle()
  await app.tap(root.find({ text: "Add a book" }))
  await app.settle()
  await app.type("dune")
  await app.tap(root.find({ text: "Search" }))
  await app.settle()
  expect(root.find({ text: /The search failed/ }).visible).toBe(true)
  broken.close()

  let server = startCatalog()
  await app.tap(root.find({ text: "Try again" }))
  await app.settle()
  expect(root.find({ text: "Dune" }).visible).toBe(true)
  server.close()
})

test("the switch hides the finished books", async (app) => {
  await addBook(dune)
  await addBook(emma)
  let root = await app.load(() => import("../src/index.tsx"))
  await app.settle()

  await app.tap(root.find({ text: "Dune" }))
  await app.settle()
  await app.tap(root.find({ text: "Mark as read" }))
  await app.settle()
  await app.tap(root.find({ text: "Back" }))
  await app.settle()
  expect(root.find({ text: "Dune" }).visible).toBe(true)

  await app.tap(root.find({ label: "hide finished" }))
  await app.settle()
  expect(root.find({ text: "Dune" }).exists).toBe(false)
  expect(root.find({ text: "Emma" }).visible).toBe(true)
})

test("a removed book leaves the list", async (app) => {
  await addBook(dune)
  let root = await app.load(() => import("../src/index.tsx"))
  await app.settle()
  await app.tap(root.find({ text: "Dune" }))
  await app.settle()
  await app.tap(root.find({ text: "Remove" }))
  await app.settle()
  expect(root.find({ text: "No books to show." }).visible).toBe(true)
})

test("a link opens the screen of a book", async (app) => {
  await addBook(dune)
  let root = await app.load(() => import("../src/index.tsx"))
  await app.link("com.example.readinglist://book/OL1W")
  await app.settle()
  expect(root.find({ text: "Frank Herbert" }).visible).toBe(true)
  await app.back()
  await app.settle()
  expect(root.find({ text: "Reading list" }).visible).toBe(true)
})

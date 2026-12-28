# Test your app

A test starts your app without a window and uses it as a person does. Then it
reads what is on the screen. This guide tests the app from
[Screens and navigation](/guides/screens/).

## Run the tests

A new project has one test, in `tests/app.test.tsx`. Run it:

```sh
bun run test
```

This command is `sol test`. Do not use `bun test`: it cannot start a
SolidRT app. The test for the title of the new project fails now, because
you changed the app. Delete `tests/app.test.tsx`.

## Write the first test

Make the file `tests/reading-list.test.tsx`:

```tsx file=tests/reading-list.test.tsx from=examples/reading-list part
import { serve } from "flux:http"
import { expect, test } from "@solidrt/test"
import { addBook, catalog } from "../src/books"

let dune = { key: "OL1W", title: "Dune", author: "Frank Herbert" }
let emma = { key: "OL2W", title: "Emma", author: "Jane Austen" }
```

```tsx file=tests/reading-list.test.tsx from=examples/reading-list part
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
```

Each test has three parts:

1. **Prepare.** `addBook` is the function of the app. It writes to the
   database of the test. The storage is empty at the start of each test, so
   a test does not touch your own list.
2. **Do.** `app.load` starts the app. `app.tap` sends a real tap at the
   position of the element. If another element covers it, the test fails.
3. **Check.** `expect` compares what you read with what you expect.

## Find an element

| Call | Finds |
| --- | --- |
| `root.find({ text: "Dune" })` | The element with exactly this text |
| `root.find({ text: /search failed/ })` | The element with this text in it |
| `root.find({ label: "hide finished" })` | The element with this `label` prop |
| `root.findAll({ text: "Add" })` | All elements with this text |

Find an element by its text when it has text. A switch has no text. Thus,
the app gives it a `label`:

```tsx file=tests/reading-list.test.tsx from=examples/reading-list part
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
```

`find` must match one element. If it matches no element, or more than one,
the test fails and shows the texts that are there.

## Time in a test

A test does not use the clock of the computer. Time moves only when the test
moves it. Thus, a test gives the same result each time.

| Call | Result |
| --- | --- |
| `await app.settle()` | Runs the app until it has no more work: queries, requests and animations are complete |
| `await app.advance(500)` | Moves the time by 500 ms |
| `await app.frame(1)` | Runs one frame |

Use `settle` after each step that loads or animates. An app that always
animates never comes to rest: `settle` fails after 5 seconds of app time. For
such an app, use `advance`. `settle` also waits until all frames are drawn. It
fails if the renderer makes no progress for 5 seconds.

## Replace the network

A test must not use the real catalog. The app keeps the address of the
catalog in `catalog.url`, so the test can start its own server:

```tsx file=tests/reading-list.test.tsx from=examples/reading-list part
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
```

`serve` starts a server in the test. With `startCatalog(500)`, you can test
what the user sees when the search fails:

```tsx file=tests/reading-list.test.tsx from=examples/reading-list part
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
```

## Test a link and the Back button

```tsx file=tests/reading-list.test.tsx from=examples/reading-list part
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
```

`app.link` sends a link as the operating system does. Use the `appId` of your
own app. `app.back` is the Back button of the device.

## Test one component

`app.mount` shows a component without the remaining part of the app. You can
also set the size of the window:

```tsx
import { Button } from "@solidrt/components"
import { expect, test } from "@solidrt/test"

test(
  "a tap calls the handler",
  async (app) => {
    let taps = 0
    let root = await app.mount(() => <Button onPress={() => taps++}>Save</Button>)
    await app.tap(root.find({ text: "Save" }))
    expect(taps).toBe(1)
  },
  { size: [390, 844] },
)
```

A test can also give a picture to the camera, answer a file dialog, and
refuse a permission.

## When a test fails

The report shows:

- The error and its line in your source.
- All elements that were in the window, with their position.
- The path of a picture of the window.

Read these first. Usually, the cause is a missing `settle`, or a text that
occurs two times.

To run only some of the tests, give a part of the name:

```sh
bun run test --filter link
```

## Run the tests in CI

The tests need no display. Run these two commands on the CI computer:

```sh
bun run check
bun run test
```

`check` builds the app and examines the types.

## Next steps

- [Pack and share your app](/guides/shipping/): give the app to other
  people.
- [Build with an AI agent](/guides/ai-agent/): let an agent write and run
  the tests.

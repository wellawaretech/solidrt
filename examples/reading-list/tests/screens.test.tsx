import { Text } from "@solidrt/components"
import { Route, Router } from "@solidrt/router"
import { expect, test } from "@solidrt/test"
import { Screen } from "../src/screen"

test("an unknown link shows a message", async (app) => {
  let root = await app.load(() => import("../src/index.tsx"))
  await app.link("com.example.readinglist://nothing")
  await app.settle()
  expect(root.find({ text: "This screen does not exist." }).visible).toBe(true)
})

test("Back goes to the list when no screen is below", async (app) => {
  let root = await app.mount(() => (
    <Router initial="/book/OL1W">
      <Route path="/" component={() => <Text>The list</Text>} />
      <Route path="/book/$key" component={() => <Screen title="Book" />} />
    </Router>
  ))
  await app.settle()
  await app.tap(root.find({ text: "Back" }))
  await app.settle()
  expect(root.find({ text: "The list" }).visible).toBe(true)
})

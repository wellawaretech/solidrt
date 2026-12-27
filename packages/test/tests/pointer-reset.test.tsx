// The pointer the test host feeds a test is its own: a mouse one test left
// over its tree does not hover the next one's. The two tests are a pair in
// this order, the order the host runs a file's tests in (`--seed` seeds
// Math.random and nothing else), so without the reset the second would
// inherit the first's mouse. A file of their own, so no other test sits
// between them; run the file whole (a filter that keeps only the second
// proves nothing).

import { test, expect } from "../src/index.ts"

test("a mouse tap leaves its pointer over the tree", async app => {
  await app.mount(() => <view label="pad" width={100} height={100} onPointerDown={() => {}} />)
  await app.tap(app.find({ label: "pad" }))
})

test("the next test's mouse hovers only from its own gesture", async app => {
  let seen: string[] = []
  await app.mount(() => (
    <view
      label="pad"
      width={100}
      height={100}
      onPointerEnter={() => seen.push("enter")}
      onPointerDown={() => seen.push("down")}
    />
  ))
  await app.frame(2)
  expect(seen).toEqual([])
  await app.tap(app.find({ label: "pad" }))
  expect(seen).toEqual(["enter", "down"])
})

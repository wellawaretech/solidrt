// A scene inside a node with core's createTap, as an app nests a model
// viewer in a pressable card. With no onTap on the scene the scene's
// dispatch claims nothing in the arena, so the card taps; with one, the
// scene (the leaf, first on the path) claims the pointer and the tap is
// the scene's alone. The dispatch's arena rules themselves are in
// dispatch.test.ts; this is the components' glue under the app runtime.
// packages/2d/tests/tap-components.test.tsx is the same one dimension down.

import { test, expect } from "@solidrt/test"
import { createTap, pct } from "@solidrt/core"
import { PerspectiveCamera, Scene } from "../src/index.ts"

test("a scene with no onTap leaves the tap to the pressable around it", async app => {
  let cardTaps = 0
  let root = await app.mount(() => {
    let tap = createTap({ onTap: () => cardTaps++ })
    return (
      <view ref={tap.ref} width={pct(100)} height={pct(100)} {...tap.handlers}>
        <Scene label="viewer">
          <PerspectiveCamera />
        </Scene>
      </view>
    )
  })
  await app.tap(root.find({ kind: "texture" }))
  expect(cardTaps).toBe(1)
})

test("a scene with an onTap takes the tap from the pressable around it", async app => {
  let cardTaps = 0
  let sceneTaps = 0
  let root = await app.mount(() => {
    let tap = createTap({ onTap: () => cardTaps++ })
    return (
      <view ref={tap.ref} width={pct(100)} height={pct(100)} {...tap.handlers}>
        <Scene label="viewer" onTap={() => sceneTaps++}>
          <PerspectiveCamera />
        </Scene>
      </view>
    )
  })
  await app.tap(root.find({ kind: "texture" }))
  expect(sceneTaps).toBe(1)
  expect(cardTaps).toBe(0)
})

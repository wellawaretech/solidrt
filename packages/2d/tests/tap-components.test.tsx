// A sprite layer inside a node with core's createTap, as an app nests a
// map in a pressable card. With no onTap on the layer the layer's
// dispatch claims nothing in the arena, so the card taps; with one, the
// layer (the leaf, first on the path) claims the pointer and the tap is
// the layer's alone. The dispatch's arena rules themselves are in
// dispatch.test.ts; this is the components' glue under the app runtime.
// packages/3d/tests/tap-components.test.tsx is the same one dimension up.

import { test, expect } from "@solidrt/test"
import { createTap, pct } from "@solidrt/core"
import { createAtlas, SpriteLayer } from "../src/index.ts"

// The atlas: one opaque white texel.
const ATLAS = { width: 1, height: 1, data: new Uint8Array([255, 255, 255, 255]) }

test("a layer with no onTap leaves the tap to the pressable around it", async app => {
  let cardTaps = 0
  let root = await app.mount(() => {
    let tap = createTap({ onTap: () => cardTaps++ })
    let atlas = createAtlas(ATLAS, { label: "tap-components-atlas" })
    return (
      <view ref={tap.ref} width={pct(100)} height={pct(100)} {...tap.handlers}>
        <SpriteLayer atlases={[atlas]} label="map" />
      </view>
    )
  })
  await app.tap(root.find({ kind: "texture" }))
  expect(cardTaps).toBe(1)
})

test("a layer with an onTap takes the tap from the pressable around it", async app => {
  let cardTaps = 0
  let layerTaps = 0
  let root = await app.mount(() => {
    let tap = createTap({ onTap: () => cardTaps++ })
    let atlas = createAtlas(ATLAS, { label: "tap-components-atlas" })
    return (
      <view ref={tap.ref} width={pct(100)} height={pct(100)} {...tap.handlers}>
        <SpriteLayer atlases={[atlas]} label="map" onTap={() => layerTaps++} />
      </view>
    )
  })
  await app.tap(root.find({ kind: "texture" }))
  expect(layerTaps).toBe(1)
  expect(cardTaps).toBe(0)
})

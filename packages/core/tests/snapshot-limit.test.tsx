// A snapshot boundary whose texture would pass the GPU's texture limit
// (`limits.maxTextureSize`) paints as if it had no boundary: no texture,
// its content culled by the scroller it sits in, and the tree record says
// `snapshotInline: true`. Shrunk under the limit it rasterizes again, and
// the GPU inventory lists its texture, labelled `snapshot` with its node,
// which the stats' `textures` count holds too.

import { test, expect } from "@solidrt/test"
import { createSignal, For } from "@solidrt/core"
import { limits } from "@solidrt/core/gpu"

const WIDTH = 120
const SCROLLER_HEIGHT = 200
const ROW_HEIGHT = 50
const ROWS = 20
// Past the limit by this many logical px: over it at any display scale of
// 1 or more.
const PAST_LIMIT = ROW_HEIGHT
// Under the limit: the rows past it overflow the box.
const SHORT = 400

type TextureEntry = {
  id?: number
  node?: number
  label?: string
  width: number
  height: number
  byteLength: number
}

function snapshotEntries(gpu: Record<string, unknown>, node: number): TextureEntry[] {
  return (gpu.textures as TextureEntry[]).filter((t) => t.node === node)
}

test("a snapshot boundary over the texture limit paints as if it had none", async (app) => {
  let [height, setHeight] = createSignal(limits.maxTextureSize + PAST_LIMIT)
  let rows = Array.from({ length: ROWS }, (_, i) => i)
  await app.mount(() => (
    <view width={WIDTH} height={SCROLLER_HEIGHT} overflow="hidden">
      <view
        label="content"
        repaintBoundary="snapshot"
        width={WIDTH}
        height={height()}
        flexShrink={0}
      >
        <For each={rows}>
          {() => <rect width={WIDTH} height={ROW_HEIGHT} flexShrink={0} color="#336699" />}
        </For>
      </view>
    </view>
  ))
  await app.settle()
  let content = app.find({ label: "content" })
  expect(content.props.snapshotInline).toBe(true)
  // Culled like any subtree: the rows the scroller does not show are not
  // painted.
  expect(app.stats().nodesPainted as number).toBeLessThan(ROWS)
  expect(snapshotEntries(app.gpu(), content.record.id)).toEqual([])
  let texturesOver = app.stats().textures as number

  setHeight(SHORT)
  await app.settle()
  expect(app.find({ label: "content" }).props.snapshotInline).toBeUndefined()
  let entries = snapshotEntries(app.gpu(), content.record.id)
  expect(entries.length).toBe(1)
  let entry = entries[0]!
  expect(entry.label).toBe("snapshot")
  expect(entry.id).toBeUndefined()
  expect(entry.byteLength).toBe(entry.width * entry.height * 4)
  expect(entry.height).toBeGreaterThanOrEqual(SHORT)
  expect(app.stats().textures as number).toBe(texturesOver + 1)
})

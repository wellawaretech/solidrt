// A text sized from the window's width mounts with no error and draws. A
// test's first render runs before the window's size has reached it, so
// the width reads 0 there and the text's font size is 0 for that render:
// a size of 0 draws nothing and is no error (as CSS font-size: 0), and the
// real size follows. Once the size is there, the first read of
// windowSize() is that size, never a 0 x 0 placeholder.

import { test, expect } from "@solidrt/test"
import { windowSize } from "@solidrt/core"

// The test host's window width when a test names no size.
const BASE_WIDTH = 1280
// The text's size as a share of the window's width.
const WIDTH_SHARE = 10

function inked(pixels: { width: number; height: number; data: Uint8Array }): number {
  let count = 0
  for (let i = 3; i < pixels.data.length; i += 4) if (pixels.data[i]! > 0) count++
  return count
}

test("a text sized from the window's width mounts and draws", async app => {
  let win = await app.mount(() => (
    <window alignItems="center" justifyContent="center">
      <text fontSize={windowSize().width / WIDTH_SHARE} color="#ffffff">Hello, world!</text>
    </window>
  ))
  let text = win.find({ text: "Hello, world!" })
  expect(text.props.fontSize).toBe(BASE_WIDTH / WIDTH_SHARE)
  expect(inked(await app.painted(text))).toBeGreaterThan(0)
})

test("a text at fontSize 0 draws nothing and takes no room", async app => {
  let block = await app.mount(() => (
    <view>
      <text fontSize={0} color="#ffffff">Hidden</text>
    </view>
  ))
  let text = block.find({ text: "Hidden" })
  expect(text.box.height).toBe(0)
  expect(inked(await app.painted(block))).toBe(0)
})

test("the first read of windowSize, once the window is there, is its size", async app => {
  let seen: number[] = []
  function size(): number {
    let width = windowSize().width
    seen.push(width)
    return width / WIDTH_SHARE
  }
  // A frame first, so the window's size has reached the engine before
  // anything reads it; then a render whose first read is in its JSX, as
  // an app's render is on a display.
  await app.frame()
  await app.mount(() => (
    <text fontSize={size()} color="#ffffff">
      Late
    </text>
  ))
  expect(seen[0]).toBe(BASE_WIDTH)
})

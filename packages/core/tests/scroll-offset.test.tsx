// The live scroll offset (getScrollOffset): the value a viewport is painted
// at, where the scrollY prop holds the destination of its transition. The
// frame order it documents is pinned here: the runtime steps the element
// tracks after the frame's callbacks and before the layout, so a frame
// callback reads the last frame's offset and onLayout this frame's. The
// scroll primitive's own geometry (position, range, viewportSize) is in the
// offset's units, whatever scale the viewport is drawn at.

import { test, expect } from "@solidrt/test"
import {
  createScroll,
  createSignal,
  getScrollOffset,
  onBeforeRender,
  onFrame,
  onLayout,
} from "@solidrt/core"
import type { Scroll, ScrollOffset } from "@solidrt/core"
import { shiftScroll } from "flux:rendertree"

const VIEWPORT = 100
const CONTENT = 1000
const TARGET = 400
const TWEEN_MS = 200
// Frames read of the running tween: fewer than its 12 at 60 fps.
const FRAMES_READ = 5

type Node = { id: number }

test("a frame callback reads the last frame's offset, onLayout this frame's", async (app) => {
  let [y, setY] = createSignal(0)
  let viewport: Node | undefined
  let read = () => (viewport ? getScrollOffset(viewport)!.y : 0)
  let frames: { onFrame: number; beforeRender: number; onLayout: number }[] = []
  await app.mount(() => {
    onFrame(() => frames.push({ onFrame: read(), beforeRender: NaN, onLayout: NaN }))
    onBeforeRender(() => void (frames.at(-1)!.beforeRender = read()))
    onLayout(() => {
      // The mount lays out before the first frame callback.
      if (frames.length > 0) frames.at(-1)!.onLayout = read()
    })
    return (
      <view
        ref={(n: Node) => (viewport = n)}
        width={VIEWPORT}
        height={VIEWPORT}
        overflow="hidden"
        transition={{ scrollY: { duration: TWEEN_MS, curve: "linear" } }}
        scrollY={y()}
      >
        <view width={VIEWPORT} height={CONTENT} flexShrink={0} />
      </view>
    )
  })
  await app.frame(2)
  setY(TARGET)
  // The frame that applies the write starts the track at 0.
  await app.frame()
  frames.length = 0
  await app.frame(FRAMES_READ)
  expect(frames.length).toBe(FRAMES_READ)
  for (let [i, frame] of frames.entries()) {
    expect(frame.beforeRender).toBe(frame.onFrame)
    expect(frame.onLayout).toBeGreaterThan(frame.onFrame)
    expect(frame.onLayout).toBeLessThan(TARGET)
    if (i > 0) expect(frame.onFrame).toBe(frames[i - 1]!.onLayout)
  }
})

test("getScrollOffset answers for a view only, and zero before a scroll", async (app) => {
  let plain = app.ref()
  let text = app.ref()
  let locked = app.ref()
  let plainNode: Node | undefined
  let textNode: Node | undefined
  let xNode: Node | undefined
  let [shown, setShown] = createSignal(true)
  await app.mount(() => (
    <view>
      {shown() ? (
        <view ref={(n: Node) => (plain(n), (plainNode = n))} width={1} height={1} />
      ) : null}
      <text ref={(n: Node) => (text(n), (textNode = n))}>a</text>
      <view ref={(n: Node) => (locked(n), (xNode = n))} scrollX={3} width={1} height={1} />
    </view>
  ))
  expect(getScrollOffset(plainNode!)).toEqual({ x: 0, y: 0 })
  expect(getScrollOffset(xNode!)).toEqual({ x: 3, y: 0 })
  expect(getScrollOffset(textNode!)).toBeNull()
  setShown(false)
  await app.frame(2)
  expect(getScrollOffset(plainNode!)).toBeNull()
})

test("createScroll measures in the offset's units under a scale, and follows the viewport's size", async (app) => {
  let viewport: Node | undefined
  let content: Node | undefined
  let scroll: Scroll | undefined
  let [height, setHeight] = createSignal(VIEWPORT)
  await app.mount(() => {
    scroll = createScroll(
      () => viewport,
      () => content,
    )
    return (
      <view scale={2} width={VIEWPORT}>
        <view
          ref={(n: Node) => (viewport = n)}
          width={VIEWPORT}
          height={height()}
          overflow="hidden"
          transition={{ scrollY: { duration: TWEEN_MS, curve: "linear" } }}
          scrollY={scroll.offset().y}
        >
          <view ref={(n: Node) => (content = n)} height={CONTENT} flexShrink={0} />
        </view>
      </view>
    )
  })
  expect(scroll!.range()).toEqual({ x: 0, y: CONTENT - VIEWPORT })
  expect(scroll!.viewportSize()).toEqual({ width: VIEWPORT, height: VIEWPORT })
  expect(scroll!.position()).toEqual({ x: 0, y: 0 } satisfies ScrollOffset)

  scroll!.scrollTo({ y: TARGET })
  await app.frame(FRAMES_READ)
  // The destination, and where the content is drawn on the way to it.
  expect(scroll!.offset().y).toBe(TARGET)
  expect(scroll!.position().y).toBeGreaterThan(0)
  expect(scroll!.position().y).toBeLessThan(TARGET)
  await app.settle()
  expect(scroll!.position().y).toBe(TARGET)

  setHeight(2 * VIEWPORT)
  await app.frame(2)
  expect(scroll!.viewportSize()).toEqual({ width: VIEWPORT, height: 2 * VIEWPORT })
  expect(scroll!.range()).toEqual({ x: 0, y: CONTENT - 2 * VIEWPORT })
})

test("a shift before the viewport exists moves the offset alone, and stops at 0", async (app) => {
  let scroll = createScroll(
    () => undefined,
    () => undefined,
  )
  scroll.shiftBy({ y: 40 })
  await app.frame()
  expect(scroll.offset()).toEqual({ x: 0, y: 40 })
  scroll.shiftBy({ x: 5, y: -60 })
  await app.frame()
  expect(scroll.offset()).toEqual({ x: 0, y: 0 })
})

test("shiftScroll answers with the new destination, for a view only, and refuses what is no number", async (app) => {
  let view: Node | undefined
  let text: Node | undefined
  await app.mount(() => (
    <view>
      <view ref={(n: Node) => (view = n)} scrollX={3} scrollY={10} width={1} height={1} />
      <text ref={(n: Node) => (text = n)}>a</text>
    </view>
  ))
  expect(shiftScroll(view!.id, 1, -4)).toEqual({ x: 4, y: 6 })
  expect(getScrollOffset(view!)).toEqual({ x: 4, y: 6 })
  expect(shiftScroll(text!.id, 1, 1)).toBeNull()
  expect(() => shiftScroll(view!.id, NaN, 0)).toThrow(TypeError)
  expect(() => shiftScroll(view!.id, 0, Infinity)).toThrow(TypeError)
  expect(getScrollOffset(view!)).toEqual({ x: 4, y: 6 })
})

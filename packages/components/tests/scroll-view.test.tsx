// ScrollView's scrollRef hands out the scroll handle the way every ref
// does: during mount, outside any owner, so a signal setter passed straight
// in writes without tripping Solid's owned-scope guard (core's callRef).
// The handle is then the live geometry: the range follows the content's
// overflow, an instant scrollTo lands in the next frame. `pixelSnap`
// reaches the outer view, the per-scroller opt-out of whole-pixel scroll.
// A finger that lands on a moving list holds it where it is drawn, at any
// scale of the view.
// Layout and scroll offsets are GPU-side tree state, so this is an app
// test.

import { test, expect } from "@solidrt/test"
import { createSignal } from "@solidrt/core"
import type { Scroll } from "@solidrt/core"
import { ScrollView } from "../src/index.ts"

// The viewport and the content it clips: three viewports of overflow.
const VIEWPORT = 100
const CONTENT = 400
const TARGET_Y = 50

test("scrollRef takes a signal setter and hands out the live handle at mount", async app => {
  let [scroll, setScroll] = createSignal<Scroll>()
  await app.mount(() => (
    <ScrollView scrollRef={setScroll} layout={{ width: VIEWPORT, height: VIEWPORT }}>
      <view width={VIEWPORT} height={CONTENT} />
    </ScrollView>
  ))
  expect(scroll()).toBeDefined()
  expect(scroll()!.range()).toEqual({ x: 0, y: CONTENT - VIEWPORT })
  expect(scroll()!.offset()).toEqual({ x: 0, y: 0 })

  scroll()!.scrollTo({ y: TARGET_Y, behavior: "instant" })
  await app.settle()
  expect(scroll()!.offset()).toEqual({ x: 0, y: TARGET_Y })
})

test("pixelSnap reaches the outer view", async app => {
  let snapped = app.ref()
  let unsnapped = app.ref()
  await app.mount(() => (
    <view>
      <ScrollView ref={snapped} layout={{ width: VIEWPORT, height: VIEWPORT }}>
        <view width={VIEWPORT} height={CONTENT} />
      </ScrollView>
      <ScrollView ref={unsnapped} pixelSnap={false} layout={{ width: VIEWPORT, height: VIEWPORT }}>
        <view width={VIEWPORT} height={CONTENT} />
      </ScrollView>
    </view>
  ))
  expect(snapped.props.pixelSnap).toBeUndefined()
  expect(unsnapped.props.pixelSnap).toBe(false)
})

// A list drawn at twice its size, long enough that the glide to LONG_TARGET
// is well under way after GLIDE_FRAMES.
const SCALE = 2
const LONG_CONTENT = 2000
const LONG_TARGET = 1200
const GLIDE_FRAMES = 5
// How far a held list may stand from where the finger found it, px.
const HOLD_SLACK = 0.5

test("a finger on a moving list holds it where it is drawn, under a scale too", async app => {
  let scroll: Scroll | undefined
  let list = app.ref()
  await app.mount(() => (
    <ScrollView
      ref={list}
      scrollRef={s => (scroll = s)}
      layout={{ width: VIEWPORT, height: VIEWPORT }}
      style={{ scale: SCALE, x: VIEWPORT, y: VIEWPORT }}
    >
      <view width={VIEWPORT} height={LONG_CONTENT} />
    </ScrollView>
  ))
  scroll!.scrollTo({ y: LONG_TARGET })
  await app.frame(GLIDE_FRAMES)
  let found = scroll!.position().y
  expect(found).toBeGreaterThan(HOLD_SLACK)
  expect(found).toBeLessThan(LONG_TARGET - HOLD_SLACK)

  let box = list.box
  let at = { x: box.x + box.width / 2, y: box.y + box.height / 2 }
  await app.input([{ type: "pointer", action: "down", ...at }])
  await app.frame(GLIDE_FRAMES)
  expect(Math.abs(scroll!.position().y - found)).toBeLessThanOrEqual(HOLD_SLACK)
  expect(Math.abs(scroll!.offset().y - found)).toBeLessThanOrEqual(HOLD_SLACK)
  await app.input([{ type: "pointer", action: "up", ...at }])
})

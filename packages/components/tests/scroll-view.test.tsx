// ScrollView's scrollRef hands out the scroll handle the way every ref
// does: during mount, outside any owner, so a signal setter passed straight
// in writes without tripping Solid's owned-scope guard (core's callRef).
// The handle is then the live geometry: the range follows the content's
// overflow, an instant scrollTo lands in the next frame. `pixelSnap`
// reaches the outer view, the per-scroller opt-out of whole-pixel scroll.
// A finger that lands on a moving list holds it where it is drawn, at any
// scale of the view. A shift moves the content and the glide in flight, so
// the glide it leaves is the one it found, moved. `onScroll` reports where
// the content is drawn, not where it is going.
// Layout and scroll offsets are GPU-side tree state, so this is an app
// test.

import { test, expect } from "@solidrt/test"
import type { Locator, TestApp } from "@solidrt/test"
import { createSignal, flush } from "@solidrt/core"
import type { Scroll, ScrollOffset } from "@solidrt/core"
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

// ---- shiftBy ----

// The frames of a glide that are compared, and where in it the shift lands.
const COMPARED_FRAMES = 90
const SHIFT_FRAME = 6
const SHIFT = 130
// What two runs of one glide may differ by, px: the pan's velocity comes
// from float frame times that differ per run.
const RUN_SLACK = 0.05
const WHEEL = 600
// A finger's fling: this far up in this time, in the list's own box.
const FLING_FROM = 90
const FLING_TO = 20
const FLING_MS = 60

type Glide = { offsets: number[]; ends: string[] }

/**
 * Two equal lists, each set off with `start` in its turn; the second is
 * shifted on its way. Both glides, as the offset of every frame.
 */
async function glides(
  app: TestApp,
  start: (list: Locator) => Promise<void>,
): Promise<[plain: Glide, shifted: Glide]> {
  let lists = [0, 1].map(() => ({
    ref: app.ref(),
    scroll: undefined as Scroll | undefined,
    ends: [] as string[],
  }))
  await app.mount(() => (
    <view flexDirection="row">
      {lists.map(list => (
        <ScrollView
          ref={list.ref}
          scrollRef={s => (list.scroll = s)}
          onTransitionEnd={e => list.ends.push(e.property)}
          layout={{ width: VIEWPORT, height: VIEWPORT }}
        >
          <view width={VIEWPORT} height={10 * LONG_CONTENT} />
        </ScrollView>
      ))}
    </view>
  ))
  let run = async (list: (typeof lists)[0], shift: number): Promise<Glide> => {
    let scroll = list.scroll!
    scroll.scrollTo({ y: LONG_CONTENT, behavior: "instant" })
    await app.settle()
    await start(list.ref)
    let offsets: number[] = []
    for (let frame = 0; frame < COMPARED_FRAMES; frame++) {
      if (frame === SHIFT_FRAME && shift !== 0) {
        let destination = scroll.offset().y
        let behavior = scroll.behavior()
        scroll.shiftBy({ y: shift })
        flush()
        expect(scroll.offset().y).toBe(Math.fround(destination + shift))
        expect(scroll.behavior()).toBe(behavior)
      }
      await app.frame()
      offsets.push(scroll.position().y)
    }
    await app.settle()
    expect(scroll.position().y).toBe(Math.fround(scroll.offset().y))
    return { offsets, ends: list.ends }
  }
  return [await run(lists[0]!, 0), await run(lists[1]!, SHIFT)]
}

function expectShifted([plain, shifted]: [Glide, Glide]): void {
  // The glide is under way at the shift.
  expect(plain.offsets.at(-1)! - plain.offsets[SHIFT_FRAME]!).toBeGreaterThan(SHIFT / 10)
  for (let [frame, offset] of plain.offsets.entries()) {
    let want = offset + (frame >= SHIFT_FRAME ? SHIFT : 0)
    expect(Math.abs(shifted.offsets[frame]! - want)).toBeLessThan(RUN_SLACK)
  }
  expect(plain.ends).toEqual(["scrollY"])
  expect(shifted.ends).toEqual(["scrollY"])
}

test("a wheel glide shifted on its way is the same glide, moved", async app => {
  let wheel = async (list: Locator) => {
    let at = { x: list.box.x + 1, y: list.box.y + 1 }
    await app.input([{ type: "wheel", ...at, deltaX: 0, deltaY: WHEEL }])
  }
  expectShifted(await glides(app, wheel))
})

test("a fling shifted on its way is the same fling, moved", async app => {
  let fling = async (list: Locator) => {
    let { x, y } = list.box
    let [from, to] = [FLING_FROM, FLING_TO].map(at => ({ x: x + 1, y: y + at }))
    await app.drag(from!, to!, { durationMs: FLING_MS })
  }
  expectShifted(await glides(app, fling))
})

for (let by of ["scrollTo", "scrollBy"] as const) {
  test(`${by} during a fling ends it: the view glides there as it does at rest`, async app => {
    let scroll: Scroll | undefined
    let view = app.ref()
    await app.mount(() => (
      <ScrollView
        ref={view}
        scrollRef={s => (scroll = s)}
        layout={{ width: VIEWPORT, height: VIEWPORT }}
      >
        <view width={VIEWPORT} height={10 * LONG_CONTENT} />
      </ScrollView>
    ))
    /** The frames that a scroll to `y` takes from now on. */
    let glide = async (y: number) => {
      scroll![by]({ y: by === "scrollTo" ? y : y - scroll!.offset().y })
      let frames = 0
      for (; scroll!.position().y !== y && frames < 1000; frames++) await app.frame()
      return frames
    }
    let atRest = await glide(LONG_CONTENT)
    let { x, y } = view.box
    let [from, to] = [FLING_FROM, FLING_TO].map(at => ({ x: x + 1, y: y + at }))
    await app.drag(from!, to!, { durationMs: FLING_MS })
    await app.frame(SHIFT_FRAME)
    expect(scroll!.offset().y - scroll!.position().y).toBeGreaterThan(SHIFT)
    expect(await glide(LONG_CONTENT / 2)).toBeLessThan(1.5 * atRest)
  })
}

for (let by of [SHIFT, -SHIFT]) {
  test(`a wheel of ${by} during a fling scrolls from where the content is`, async app => {
    let scroll!: Scroll
    let view = app.ref()
    await app.mount(() => (
      <ScrollView
        ref={view}
        scrollRef={s => (scroll = s)}
        layout={{ width: VIEWPORT, height: VIEWPORT }}
      >
        <view width={VIEWPORT} height={10 * LONG_CONTENT} />
      </ScrollView>
    ))
    scroll.scrollTo({ y: LONG_CONTENT, behavior: "instant" })
    await app.settle()
    let { x, y } = view.box
    let [from, to] = [FLING_FROM, FLING_TO].map(at => ({ x: x + 1, y: y + at }))
    await app.drag(from!, to!, { durationMs: FLING_MS })
    await app.frame(SHIFT_FRAME)
    let painted = scroll.position().y
    expect(scroll.offset().y - painted).toBeGreaterThan(SHIFT)
    await app.input([{ type: "wheel", ...to!, deltaX: 0, deltaY: by }])
    await app.settle()
    expect(Math.abs(scroll.position().y - painted - by)).toBeLessThan(RUN_SLACK)
  })
}

test("a shift under a finger moves the content, and the drag goes on from there", async app => {
  let scroll: Scroll | undefined
  await app.mount(() => (
    <ScrollView scrollRef={s => (scroll = s)} layout={{ width: VIEWPORT, height: VIEWPORT }}>
      <view width={VIEWPORT} height={LONG_CONTENT} />
    </ScrollView>
  ))
  let move = (y: number) => ({ type: "pointer", action: "move", x: 1, y }) as const
  // The first move past the slop starts the pan, the next one scrolls.
  await app.input([{ type: "pointer", action: "down", x: 1, y: FLING_FROM }])
  await app.input([move(FLING_TO + 20)])
  await app.input([move(FLING_TO)])
  let dragged = scroll!.position().y
  expect(dragged).toBeGreaterThan(0)
  scroll!.shiftBy({ y: SHIFT })
  await app.frame()
  expect(scroll!.position().y).toBe(dragged + SHIFT)
  await app.input([move(FLING_TO - 10)])
  expect(scroll!.position().y).toBe(dragged + SHIFT + 10)
  await app.input([{ type: "pointer", action: "cancel", x: 1, y: FLING_TO - 10 }])
})

test("scrolls and shifts of one batch add up", async app => {
  let scroll: Scroll | undefined
  await app.mount(() => (
    <ScrollView scrollRef={s => (scroll = s)} layout={{ width: VIEWPORT, height: VIEWPORT }}>
      <view width={VIEWPORT} height={LONG_CONTENT} />
    </ScrollView>
  ))
  scroll!.scrollBy({ y: 100 })
  scroll!.scrollBy({ y: 50 })
  scroll!.shiftBy({ y: SHIFT })
  await app.settle()
  expect(scroll!.offset().y).toBe(150 + SHIFT)
  expect(scroll!.position().y).toBe(150 + SHIFT)

  // The start of the content is where a shift stops; the range, at the next
  // layout.
  scroll!.shiftBy({ y: -LONG_CONTENT })
  await app.settle()
  expect(scroll!.position().y).toBe(0)
  scroll!.shiftBy({ y: 2 * LONG_CONTENT })
  await app.settle()
  expect(scroll!.offset().y).toBe(LONG_CONTENT - VIEWPORT)
  expect(scroll!.position().y).toBe(LONG_CONTENT - VIEWPORT)

  // The locked axis does not move.
  scroll!.shiftBy({ x: SHIFT })
  await app.settle()
  expect(scroll!.offset().x).toBe(0)
  expect(scroll!.position().x).toBe(0)
})

// ---- onScroll ----

test("onScroll says where the content is drawn, in every frame of a glide and a drag", async app => {
  let scroll: Scroll | undefined
  let told: ScrollOffset[] = []
  let list = app.ref()
  await app.mount(() => (
    <ScrollView
      ref={list}
      scrollRef={s => (scroll = s)}
      onScroll={at => told.push(at)}
      layout={{ width: VIEWPORT, height: VIEWPORT }}
    >
      <view width={VIEWPORT} height={LONG_CONTENT} />
    </ScrollView>
  ))
  expect(told).toEqual([])
  scroll!.scrollTo({ y: LONG_TARGET })
  for (let frame = 0; frame < GLIDE_FRAMES; frame++) {
    let before = scroll!.position().y
    let count = told.length
    await app.frame()
    expect(told.length - count).toBe(scroll!.position().y === before ? 0 : 1)
  }
  expect(told.length).toBeGreaterThan(1)
  expect(told.at(-1)).toEqual(scroll!.position())
  expect(told.at(-1)!.y).toBeLessThan(scroll!.offset().y)
  await app.settle()
  expect(told.at(-1)).toEqual({ x: 0, y: LONG_TARGET })

  let glided = told.length
  await app.drag({ x: 1, y: FLING_FROM }, { x: 1, y: FLING_TO }, { durationMs: FLING_MS })
  expect(told.length).toBeGreaterThan(glided)
  expect(told.at(-1)).toEqual(scroll!.position())
})

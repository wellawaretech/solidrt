// An element with an enter animation (`from`) is at its `from` in the first
// frame that paints it, wherever in the frame it was mounted: by a frame
// callback, by a post-layout handler of any round or by a transition's end.
// Read from the painted pixels: a red box fades in over a black one, so the
// red channel is its opacity, frame by frame.

import { test, expect } from "@solidrt/test"
import type { RefLocator, TestApp } from "@solidrt/test"
import { createSignal, flush, getScrollOffset, onFrame, onLayout, Show } from "@solidrt/core"
import type { Element, TransitionEndEvent } from "@solidrt/core"

const SIZE = 20
const FADE_MS = 200
const FRAME_MS = 1000 / 60
// How far a channel of a painted pixel may be off its exact value.
const PIXEL_SLACK = 2

/** The red channel of a linear fade in, `frame` frames after its first. */
function faded(frame: number): number {
  return 255 * Math.min(1, (frame * FRAME_MS) / FADE_MS)
}

function expectFade(reds: number[], held = 0) {
  let off = reds.map((red, k) => Math.abs(red - faded(Math.max(0, k - held))))
  expect([Math.max(...off) <= PIXEL_SLACK, reds]).toEqual([true, reds])
}

/** The red channel in the middle of each box of the row, as each of the next
 * `count` frames painted it. */
async function redsOf(
  app: TestApp,
  row: RefLocator,
  boxes: number,
  count: number,
): Promise<number[][]> {
  let reds: number[][] = Array.from({ length: boxes }, () => [])
  for (let frame = 0; frame < count; frame++) {
    let { width, data } = await app.painted(row)
    for (let k = 0; k < boxes; k++) {
      reds[k]!.push(data[((SIZE / 2) * width + (k + 0.5) * SIZE) * 4]!)
    }
  }
  return reds
}

function Fade(props: { exit?: boolean; onEnd?: (e: TransitionEndEvent) => void }) {
  return (
    <view
      width={SIZE}
      height={SIZE}
      opacity={1}
      transition={{
        opacity: {
          duration: FADE_MS,
          curve: "linear",
          from: 0,
          ...(props.exit ? { exit: 0 } : {}),
        },
      }}
      onTransitionEnd={(e: TransitionEndEvent) => props.onEnd?.(e)}
    >
      <d-rect color="#ff0000" />
    </view>
  )
}

/** The boxes of a test, side by side and painted together. */
function Row(props: { row: RefLocator; children: Element }) {
  return (
    <view ref={props.row} flexDirection="row" alignSelf="flex-start">
      {props.children}
    </view>
  )
}

/** A black box; its children mount over it while `on`. */
function Box(props: { on: boolean; children: Element }) {
  return (
    <view width={SIZE} height={SIZE}>
      <d-rect color="#000000" />
      <Show when={props.on}>{props.children}</Show>
    </view>
  )
}

test("an element mounted in onFrame, onLayout and onResize is at its from in that frame's paint", async (app) => {
  let row = app.ref()
  let [height, setHeight] = createSignal(10)
  let [inFrame, setInFrame] = createSignal(false)
  let [inLayout, setInLayout] = createSignal(false)
  let [inResize, setInResize] = createSignal(false)
  let go = false
  await app.mount(() => {
    onFrame(() => {
      if (go) setInFrame(true)
    })
    onLayout(() => {
      if (go) setInLayout(true)
    })
    return (
      <view>
        <view height={height()} onResize={(e) => setInResize(e.height === 11)} />
        <Row row={row}>
          <Box on={inFrame()}>
            <Fade />
          </Box>
          <Box on={inLayout()}>
            <Fade />
          </Box>
          <Box on={inResize()}>
            <Fade />
          </Box>
        </Row>
      </view>
    )
  })
  await app.frame()
  go = true
  setHeight(11)
  for (let red of await redsOf(app, row, 3, 5)) expectFade(red)
})

test("an element mounted in a later round is at its from in that frame's paint", async (app) => {
  let row = app.ref()
  let [height, setHeight] = createSignal(10)
  let [first, setFirst] = createSignal(false)
  let [second, setSecond] = createSignal(false)
  await app.mount(() => (
    <view>
      <view height={height()} onResize={(e) => setFirst(e.height === 11)} />
      <view height={first() ? 5 : 6} onResize={(e) => setSecond(e.height === 5)} />
      <Row row={row}>
        <Box on={first()}>
          <Fade />
        </Box>
        <Box on={second()}>
          <Fade />
        </Box>
      </Row>
    </view>
  ))
  setHeight(11)
  for (let red of await redsOf(app, row, 2, 5)) expectFade(red)
})

test("an element that a transition's end mounts enters to its end value, and ends once", async (app) => {
  let row = app.ref()
  let [scale, setScale] = createSignal(1)
  let [on, setOn] = createSignal(false)
  let ends: string[] = []
  await app.mount(() => (
    <view>
      <view
        width={SIZE}
        height={SIZE}
        scale={scale()}
        transition={{ scale: { duration: 100, curve: "linear" } }}
        onTransitionEnd={() => {
          // Mounted at once, between the advance and the gate that takes the
          // frame request of these writes.
          setOn(true)
          flush()
        }}
      />
      <Row row={row}>
        <Box on={on()}>
          <Fade onEnd={(e) => ends.push(e.property)} />
        </Box>
      </Row>
    </view>
  ))
  await app.settle()
  setScale(2)
  let before = app.time
  await app.settle()
  expect(app.time - before).toBeGreaterThan(100 + FADE_MS - FRAME_MS)
  expect(row.pixel(SIZE / 2, SIZE / 2)[0]).toBe(255)
  expect(ends).toEqual(["opacity"])
})

test("an element mounted in onTransitionEnd is at its from in the first frame that shows it", async (app) => {
  let row = app.ref()
  let [scroll, setScroll] = createSignal(0)
  let [on, setOn] = createSignal(false)
  let node: { id: number } | undefined
  await app.mount(() => {
    // A post-layout handler flushes what the end wrote, so the element mounts
    // between the frame's advance and its paint.
    onLayout(() => {})
    return (
      <view>
        <view
          ref={(n: { id: number }) => (node = n)}
          width={SIZE}
          height={SIZE}
          overflow="hidden"
          transition={{ scrollY: { duration: 100, curve: "linear" } }}
          onTransitionEnd={() => setOn(true)}
          scrollY={scroll()}
        >
          <view height={200} flexShrink={0} />
        </view>
        <Row row={row}>
          <Box on={on()}>
            <Fade />
          </Box>
        </Row>
      </view>
    )
  })
  await app.settle()
  setScroll(50)
  let reds: number[] = []
  while (!on()) reds = (await redsOf(app, row, 1, 1))[0]!
  expect(getScrollOffset(node!)!.y).toBe(50)
  expectFade([...reds, ...(await redsOf(app, row, 1, 4))[0]!])
})

test("an element that a later round removes never enters", async (app) => {
  let row = app.ref()
  let [height, setHeight] = createSignal(10)
  let [asked, setAsked] = createSignal(false)
  let [refused, setRefused] = createSignal(false)
  let ends: string[] = []
  await app.mount(() => (
    <view>
      <view height={height()} onResize={(e) => setAsked(e.height === 11)} />
      <view height={asked() ? 5 : 6} onResize={(e) => setRefused(e.height === 5)} />
      <Row row={row}>
        <Box on={asked() && !refused()}>
          <Fade exit onEnd={(e) => ends.push(e.property)} />
        </Box>
      </Row>
    </view>
  ))
  await app.settle()
  setHeight(11)
  let [reds] = await redsOf(app, row, 1, 5)
  expect([asked(), refused(), reds]).toEqual([true, true, [0, 0, 0, 0, 0]])
  await app.settle()
  expect(ends).toEqual([])
})

test("the elements that enter in one frame share one stagger cascade, whatever round mounted them", async (app) => {
  let row = app.ref()
  let [on, setOn] = createSignal(false)
  let [first, setFirst] = createSignal(false)
  let [second, setSecond] = createSignal(false)
  await app.mount(() => (
    <view transition={{ stagger: 2 * FRAME_MS }}>
      <view height={on() ? 11 : 10} onResize={(e) => setFirst(e.height === 11)} />
      <view height={first() ? 5 : 6} onResize={(e) => setSecond(e.height === 5)} />
      <Row row={row}>
        <Box on={on()}>
          <Fade />
        </Box>
        <Box on={first()}>
          <Fade />
        </Box>
        <Box on={second()}>
          <Fade />
        </Box>
      </Row>
    </view>
  ))
  setOn(true)
  let reds = await redsOf(app, row, 3, 8)
  for (let [k, red] of reds.entries()) expectFade(red, 2 * k)
})

test("a layout slide on an app at rest keeps the frames coming", async (app) => {
  let [height, setHeight] = createSignal(10)
  await app.mount(() => (
    <view>
      <view height={height()} />
      <view
        width={SIZE}
        height={SIZE}
        transition={{ layout: { duration: FADE_MS, curve: "linear" } }}
      >
        <d-rect color="#ff0000" />
      </view>
    </view>
  ))
  await app.settle()
  setHeight(60)
  let before = app.time
  await app.settle()
  expect(app.time - before).toBeGreaterThan(FADE_MS - FRAME_MS)
})

test("a transitioned property written NaN starts no motion, so the app comes to rest", async (app) => {
  let [scale, setScale] = createSignal(1)
  let ends: string[] = []
  await app.mount(() => (
    <view
      width={SIZE}
      height={SIZE}
      scale={scale()}
      transition={{ scale: { duration: 100, curve: "linear" } }}
      onTransitionEnd={(e: TransitionEndEvent) => ends.push(e.property)}
    />
  ))
  await app.settle()
  setScale(NaN)
  let since = app.time
  await app.settle({ maxMs: 1000 })
  expect(app.time - since).toBeLessThan(2 * FRAME_MS)
  expect(ends).toEqual([])
})

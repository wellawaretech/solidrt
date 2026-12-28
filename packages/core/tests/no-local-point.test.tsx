// A press whose node loses its place under the pointer: a perspective puts
// the pointer behind the eye, or an ancestor's scale goes to 0. The event
// has no point in that frame then, and the recognizers skip it: no delta,
// and the next move with a point carries the way from the last one.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createSignal } from "solid-js"
import { createInputMap, createLongPress, createPan, createPointerFeed, createTransform } from "@solidrt/core"
import type { PointerEvent } from "@solidrt/core"

// Longer than a long press's hold.
const HOLD_MS = 600

let touch = (action: "down" | "move" | "up", x: number, y: number) =>
  ({ type: "pointer", action, x, y, pointerType: "touch", pointerId: 1 }) as const

type Handlers = ReturnType<typeof createPan>["handlers"]

// A 400 x 400 area holding a node with `handlers`, the area's scale in the
// test's hands.
async function mountScaled(app: TestApp, make: () => Handlers) {
  let [scale, setScale] = createSignal(1)
  await app.mount(() => (
    <view width={400} height={400} scale={scale()}>
      <view width={400} height={400} {...make()} />
    </view>
  ))
  return setScale
}

// Down at 100, 100 and on to 200, 100; the scale at 0 while the finger goes
// to 260, back at 1 for the move to 300.
async function dragThroughNothing(app: TestApp, setScale: (scale: number) => void, holdMs = 0) {
  await app.input([touch("down", 100, 100)])
  await app.advance(holdMs)
  await app.input([touch("move", 150, 100)])
  await app.input([touch("move", 200, 100)])
  setScale(0)
  await app.frame()
  await app.input([touch("move", 260, 100)])
  setScale(1)
  await app.frame()
  await app.input([touch("move", 300, 100)])
  await app.input([touch("up", 300, 100)])
}

let sum = (deltas: number[]) => deltas.reduce((total, d) => total + d, 0)

test("a pan skips the moves that have no point in its parent", async app => {
  let deltas: number[] = []
  let ends = 0
  let setScale = await mountScaled(app, () => createPan({ onPanMove: dx => deltas.push(dx), onPanEnd: () => ends++ }).handlers)
  await dragThroughNothing(app, setScale)
  expect(deltas.every(Number.isFinite)).toBe(true)
  expect(sum(deltas)).toBe(150)
  expect(ends).toBe(1)
})

test("a fired long press skips the moves that have no point in its parent", async app => {
  let deltas: number[] = []
  let setScale = await mountScaled(app, () => createLongPress({ onLongPressMove: dx => deltas.push(dx) }).handlers)
  await dragThroughNothing(app, setScale, HOLD_MS)
  expect(deltas.every(Number.isFinite)).toBe(true)
  expect(sum(deltas)).toBe(200)
})

test("a transform keeps the finger's last point where a move has none", async app => {
  let deltas: number[] = []
  let focal: number[] = []
  let setScale = await mountScaled(
    app,
    () =>
      createTransform({
        onTransformMove: t => {
          deltas.push(t.dx)
          focal.push(t.x)
        },
      }).handlers,
  )
  await dragThroughNothing(app, setScale)
  expect(deltas.every(Number.isFinite)).toBe(true)
  expect(focal.every(Number.isFinite)).toBe(true)
  expect(sum(deltas)).toBe(150)
})

test("a pan dragged behind the eye of a perspective gives finite deltas", async app => {
  let deltas: number[] = []
  let raw: (number | null)[] = []
  await app.mount(() => (
    <view width={800} height={400}>
      <view position="absolute" left={100} top={100} width={200} height={200} perspective={150} rotateY={1}>
        <view
          width={200}
          height={200}
          {...createPan({ onPanMove: dx => deltas.push(dx) }).handlers}
        >
          <view width={200} height={200} onPointerMove={e => raw.push(e.parentX)} />
        </view>
      </view>
    </view>
  ))
  await app.input([touch("down", 200, 200)])
  for (let x = 220; x <= 780; x += 20) await app.input([touch("move", x, 200)])
  await app.input([touch("up", 780, 200)])
  // The drag did go where the node has no point.
  expect(raw.includes(null)).toBe(true)
  expect(deltas.length).toBeGreaterThan(0)
  expect(deltas.every(Number.isFinite)).toBe(true)
})

// A second button pressed on a frozen path can go down where the node has
// no point: no part of the feed takes that press, so its lift is no swipe.
test("a pointer feed takes no press that has no point on its node", async app => {
  let swipes = 0
  let feed!: ReturnType<typeof createPointerFeed>
  await app.mount(() => {
    feed = createPointerFeed({ layout: () => ({ width: 400, height: 400 }) })
    let input = createInputMap({ next: "button" })
    input.bind("next", feed.swipe("Right"))
    input.onPress("next", () => swipes++)
    return <view />
  })
  let event = (at: number, x: number, onNode: boolean) => {
    let point = onNode ? { localX: x, localY: 100, parentX: x, parentY: 100 } : { localX: null, localY: null, parentX: null, parentY: null }
    return { timeStamp: at, predicted: false, clientX: x, clientY: 100, ...point, movementX: 0, movementY: 0, currentTarget: 1, target: 1, pointerId: 1, pointerType: "touch", button: 0, shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, stopPropagation() {}, getCoalescedEvents() { return this.predicted ? [] : [this] } } as PointerEvent
  }
  let flick = (start: number, landsOnNode: boolean) => {
    feed.handlers.onPointerDown(event(start, 100, landsOnNode))
    for (let i = 1; i <= 5; i++) feed.handlers.onPointerMove(event(start + i * 10, 100 + i * 40, true))
    feed.handlers.onPointerUp(event(start + 50, 300, true))
  }
  flick(1000, false)
  await app.frame()
  expect(swipes).toBe(0)
  flick(2000, true)
  await app.frame()
  expect(swipes).toBe(1)
})

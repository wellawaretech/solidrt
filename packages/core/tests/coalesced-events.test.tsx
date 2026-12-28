// PointerEvent.getCoalescedEvents: the positions a move stands for, in the
// frames of the node whose handler runs, once each; and createTransform,
// which reads a lift's speed from them (createPan and createSwipe:
// gesture.test.ts).

import { test, expect } from "@solidrt/test"
import { collectGarbage } from "flux:process"
import type { PointerEvent } from "@solidrt/core"
import { createTransform } from "@solidrt/core"

const SIZE = 100
const INSET = 20

let touch = (action: string, x: number, y = 50) => ({ type: "pointer" as const, action, x, y, pointerType: "touch" })
let xs = (events: PointerEvent[], field: "clientX" | "localX" | "parentX" | "movementX") => events.map(e => e[field])

test("a move lists what it stands for in each handler's own frame", async app => {
  let seen: Record<string, PointerEvent[]> = {}
  let latest: PointerEvent | undefined
  await app.mount(() => (
    <view width={SIZE * 2} height={SIZE} paddingLeft={INSET} onPointerMove={e => (seen.outer = e.getCoalescedEvents())}>
      <view
        width={SIZE}
        height={SIZE}
        transform={[2, 0, 0, 2, 0, 0]}
        onPointerDown={e => (seen.down = e.getCoalescedEvents())}
        onPointerMove={e => {
          seen.inner = e.getCoalescedEvents()
          latest = { ...e }
        }}
      />
    </view>
  ))
  await app.input([touch("down", 40), touch("move", 44), touch("move", 50), touch("move", 60)])
  await app.settle()
  expect(seen.down).toEqual([])
  expect(xs(seen.inner!, "clientX")).toEqual([44, 50, 60])
  expect(xs(seen.outer!, "localX")).toEqual([44, 50, 60])
  expect(xs(seen.inner!, "parentX")).toEqual([44, 50, 60])
  expect(xs(seen.inner!, "localX")[2]).toBe(latest!.localX)
  // Two window pixels are one of the scaled node's.
  let local = xs(seen.inner!, "localX") as number[]
  expect([local[1]! - local[0]!, local[2]! - local[1]!]).toEqual([3, 5])
  expect(xs(seen.inner!, "movementX")).toEqual([4, 6, 10])
  expect(latest!.movementX).toBe(20)
  expect(seen.inner![0]!.getCoalescedEvents()).toEqual([])
  // One that covers nothing else lists itself.
  await app.input([touch("move", 62)])
  await app.settle()
  expect(xs(seen.inner!, "clientX")).toEqual([62])
  expect(xs(seen.inner!, "movementX")).toEqual([2])
  await app.input([touch("up", 62)])
})

const FRAME_MS = 1000 / 60

test("createTransform: a drag's lift reads the speed of its moves", async app => {
  let ends: number[] = []
  let moved = 0
  let Pad = () => {
    let transform = createTransform({ onTransformMove: m => (moved += m.dx), onTransformEnd: v => ends.push(v.vx) })
    return <view width={SIZE * 4} height={SIZE} {...transform.handlers} />
  }
  await app.mount(() => <Pad />)
  await app.input([touch("down", 10)])
  // Two positions a frame, 12 px a frame: an input runs one.
  for (let i = 1; i <= 10; i++) await app.input([touch("move", 4 + i * 12), touch("move", 10 + i * 12)])
  await app.input([touch("up", 130)])
  expect(ends.length).toBe(1)
  expect(Math.abs(ends[0]! - (12 * 1000) / FRAME_MS)).toBeLessThan(1)
  expect(moved).toBeGreaterThan(90)
})

// The rest hands createTransform events of its own, each finger's positions
// at stated times; `end` is the frame that closes their batch, which takes a
// real move (on a view beside it).
type At = [x: number | null, at: number]
let finger = (pointerId: number, positions: At[], predicted: number | null = null): PointerEvent => {
  let event = (x: number | null, timeStamp: number) =>
    ({ timeStamp, predicted: false, clientX: x ?? 0, clientY: 0, localX: x, localY: x && 0, parentX: x, parentY: x && 0, movementX: 0, movementY: 0, currentTarget: 1, target: 1, pointerId, pointerType: "touch", button: 0, shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, stopPropagation() {}, preventDefault() {} }) as unknown as PointerEvent
  let events = positions.map(([x, at]) => event(x, at))
  let [x, at] = positions.at(-1)!
  let own = predicted === null ? event(x, at) : event(predicted, at + FRAME)
  own.predicted = predicted !== null
  own.getCoalescedEvents = () => (own.predicted ? [] : events)
  return own
}

// ms per batch and px/s of every drag below: 10 px a batch.
const FRAME = 16
const SPEED = (10 * 1000) / FRAME

async function mountTransform(app: any) {
  let ends: number[] = []
  let handlers!: ReturnType<typeof createTransform>["handlers"]
  let Pad = () => {
    handlers = createTransform({ onTransformEnd: v => ends.push(v.vx) }).handlers
    return <view width={SIZE} height={SIZE} />
  }
  await app.mount(() => <Pad />)
  let nudge = 0
  let end = async () => {
    nudge = 1 - nudge
    await app.input([{ type: "pointer", action: "move", x: 50 + nudge, y: 50 }])
  }
  return { handlers, ends, end }
}

let near = (vx: number) => expect(Math.abs(vx - SPEED)).toBeLessThan(SPEED * 0.02)

test("createTransform: fingers reported at interleaved times are read in time order", async app => {
  let { handlers, ends, end } = await mountTransform(app)
  handlers.onPointerDown(finger(1, [[0, 0]]))
  handlers.onPointerDown(finger(2, [[100, 0]]))
  let at = 0
  for (let i = 1; i <= 8; i++) {
    at = i * FRAME
    let x = i * 10
    handlers.onPointerMove(finger(1, [[x - 5, at - 8], [x, at]]))
    handlers.onPointerMove(finger(2, [[100 + x - 7.5, at - 12], [100 + x - 2.5, at - 4]]))
    await end()
  }
  handlers.onPointerUp(finger(1, [[80, at]]))
  handlers.onPointerUp(finger(2, [[180, at]]))
  near(ends[0]!)
})

test("createTransform: a finger that joins or leaves is no motion", async app => {
  let { handlers, ends, end } = await mountTransform(app)
  handlers.onPointerDown(finger(1, [[0, 0]]))
  let at = 0
  let drag = async (from: number, to: number, ids: number[]) => {
    for (let i = from; i <= to; i++) {
      at = i * FRAME
      for (let id of ids) handlers.onPointerMove(finger(id, [[(id - 1) * 300 + i * 10, at]]))
      await end()
    }
  }
  await drag(1, 4, [1])
  handlers.onPointerDown(finger(2, [[340, at]]))
  await drag(5, 6, [1, 2])
  handlers.onPointerUp(finger(2, [[360, at]]))
  await drag(7, 8, [1])
  handlers.onPointerUp(finger(1, [[80, at]]))
  near(ends[0]!)
})

test("createTransform: a predicted move and a position without a point are not in the speed", async app => {
  let { handlers, ends, end } = await mountTransform(app)
  handlers.onPointerDown(finger(1, [[0, 0]]))
  let at = 0
  for (let i = 1; i <= 8; i++) {
    at = i * FRAME
    handlers.onPointerMove(finger(1, i === 5 ? [[null, at - 8], [i * 10, at]] : [[i * 10, at]]))
    await end()
  }
  handlers.onPointerMove(finger(1, [[80, at]], 200))
  await end()
  handlers.onPointerUp(finger(1, [[80, at]]))
  near(ends[0]!)
})

test("createTransform: a press that ended without a gesture leaves nothing to the next", async app => {
  let { handlers, ends, end } = await mountTransform(app)
  // Moves under the slop, then a lift, and a press far away right after.
  handlers.onPointerDown(finger(1, [[500, 0]]))
  handlers.onPointerMove(finger(1, [[501, 4]]))
  await end()
  handlers.onPointerMove(finger(1, [[502, 8]]))
  await end()
  handlers.onPointerUp(finger(1, [[502, 8]]))
  handlers.onPointerDown(finger(1, [[0, 10]]))
  let at = 10
  for (let i = 1; i <= 4; i++) {
    at = 10 + i * FRAME
    handlers.onPointerMove(finger(1, [[i * 10, at]]))
    await end()
  }
  handlers.onPointerUp(finger(1, [[40, at]]))
  near(ends[0]!)
})

// Bytes a run of events may leave for a collection: far less than one kept
// event each.
const EVENTS = 200
const STRAY_BYTES = EVENTS * 100

test("a dispatched event leaves nothing for the garbage collection", async app => {
  let listed = 0
  let Pad = () => {
    let transform = createTransform({})
    return (
      <view
        width={SIZE * 4}
        height={SIZE}
        {...transform.handlers}
        onPointerEnter={() => {}}
        onPointerLeave={() => {}}
        onWheel={() => {}}
      >
        <view width={SIZE * 4} height={SIZE} onPointerMove={e => (listed += e.getCoalescedEvents().length)} />
      </view>
    )
  }
  await app.mount(() => <Pad />)
  let gesture = async () => {
    await app.input([touch("down", 10)])
    for (let i = 0; i < EVENTS / 2; i++) await app.input([touch("move", 20 + 2 * i), touch("move", 21 + 2 * i)])
    await app.input([touch("up", 20), { type: "wheel", x: 10, y: 10, deltaX: 0, deltaY: 1 }])
  }
  // Once ahead, for what is made on first use.
  await gesture()
  collectGarbage()
  let before = listed
  await gesture()
  expect(listed - before).toBe(EVENTS)
  expect(collectGarbage().freedBytes!).toBeLessThan(STRAY_BYTES)
})

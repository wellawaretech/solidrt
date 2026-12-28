// PointerEvent.getCoalescedEvents: the positions a move stands for, in the
// frames of the node whose handler runs, once each; and createTransform,
// which reads a lift's speed from them (createPan and createSwipe:
// gesture.test.ts).

import { test, expect } from "@solidrt/test"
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

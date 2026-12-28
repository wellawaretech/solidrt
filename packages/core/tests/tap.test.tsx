// createTap in a real tree: a row inside a scroller built on core alone
// (createPan on the list, createTap on the row). A tap on the row fires
// it; a drag that starts on the row is the list's: the pan crossing its
// slop steals the pointer and the row's tap is cancelled, so the lift
// fires nothing. Without a pan around it the row keeps the drag (a
// button's rule, not a slop rule) and fires on a lift inside, and not on
// a lift outside. A claim whose node left the tree mid-press is dropped
// at the pointer's next press (after its up, or after a down of the same
// button whose up was lost), and a second mouse button pressed during a
// press is a chord: the press keeps its claim and lasts to the last
// lift. Then the arena relation on synthetic events: a refused claim, a
// pointer cancel, a pending double-tap, an unmount.

import { test, expect } from "@solidrt/test"
import { createRoot, flush } from "@solidjs/signals"
import { createSignal, Show } from "solid-js"
import { arena, createPan, createTap, pct } from "@solidrt/core"
import type { ArenaOwner, PointerEvent } from "@solidrt/core"

// The row's height, and how far the drags travel: well past the pan slop.
const ROW_HEIGHT = 60
const DRAG = 120

test("a drag that starts on a row scrolls the list and never taps the row", async app => {
  let taps = 0
  let pans = 0
  let root = await app.mount(() => {
    let pan = createPan({ axis: "vertical", onPanStart: () => pans++ })
    let tap = createTap({ onTap: () => taps++ })
    return (
      <view label="list" width={pct(100)} height={pct(100)} {...pan.handlers}>
        <view label="row" ref={tap.ref} width={pct(100)} height={ROW_HEIGHT} {...tap.handlers} />
      </view>
    )
  })
  let row = root.find({ label: "row" })
  await app.tap(row)
  expect(taps).toBe(1)
  expect(pans).toBe(0)
  let { x, y, width } = row.box
  let start = { x: x + width / 2, y: y + ROW_HEIGHT / 2 }
  await app.drag(start, { x: start.x, y: start.y + DRAG })
  expect(pans).toBe(1)
  expect(taps).toBe(1)
  // The pan let the pointer go at the lift: the next tap is the row's.
  await app.tap(row)
  expect(taps).toBe(2)
})

test("without a pan around it, a drag keeps the tap and fires on a lift inside only", async app => {
  let taps = 0
  let root = await app.mount(() => {
    let tap = createTap({ onTap: () => taps++ })
    return (
      <view width={pct(100)} height={pct(100)}>
        <view label="row" ref={tap.ref} width={pct(100)} height={ROW_HEIGHT} {...tap.handlers} />
      </view>
    )
  })
  let { x, y, width } = root.find({ label: "row" }).box
  let start = { x: x + width / 4, y: y + ROW_HEIGHT / 2 }
  await app.drag(start, { x: start.x + width / 2, y: start.y })
  expect(taps).toBe(1)
  await app.drag(start, { x: start.x, y: start.y + DRAG })
  expect(taps).toBe(1)
})

test("a claim whose node left mid-press is dropped at the next press", async app => {
  let taps = 0
  let cancelled = 0
  let root = await app.mount(() => {
    let [shown, setShown] = createSignal(true)
    let tap = createTap({ onTap: () => taps++ })
    // A claimant whose node goes away on its own down, as a view's
    // dispatch does when the app removes the leaf mid-press: the up
    // reaches no handler, so nothing releases the claim.
    let owner: ArenaOwner = { cancel: () => cancelled++ }
    return (
      <view width={pct(100)} height={pct(100)} flexDirection="row">
        <Show when={shown()}>
          <view
            label="trap"
            width={pct(50)}
            height={ROW_HEIGHT}
            onPointerDown={(e: PointerEvent) => {
              arena.claim(e.pointerId, owner)
              setShown(false)
            }}
          />
        </Show>
        <view label="row" ref={tap.ref} width={pct(50)} height={ROW_HEIGHT} {...tap.handlers} />
      </view>
    )
  })
  await app.tap(root.find({ label: "trap" }))
  expect(cancelled).toBe(0)
  // Found after the trap is gone: the row has moved into its place.
  await app.tap(root.find({ label: "row" }))
  expect(cancelled).toBe(1)
  expect(taps).toBe(1)
})

test("a second mouse button during a press is a chord: the press goes on to the last lift", async app => {
  let taps = 0
  let tap!: ReturnType<typeof createTap>
  let root = await app.mount(() => {
    tap = createTap({ onTap: () => taps++ })
    return (
      <view width={pct(100)} height={pct(100)}>
        <view label="row" ref={tap.ref} width={pct(50)} height={ROW_HEIGHT} {...tap.handlers} />
      </view>
    )
  })
  let { x, y, width } = root.find({ label: "row" }).box
  let at = { x: x + width / 2, y: y + ROW_HEIGHT / 2 }
  let off = { x: x + width * 2 - 1, y: at.y }
  await app.input([
    { type: "pointer", action: "down", ...at, button: 0 },
    { type: "pointer", action: "down", ...at, button: 2 },
    { type: "pointer", action: "up", ...at, button: 2 },
  ])
  // The right button's lift neither fires nor ends the press.
  expect(taps).toBe(0)
  expect(tap.pressed()).toBe(true)
  await app.input([{ type: "pointer", action: "up", ...at, button: 0 }])
  expect(taps).toBe(1)
  // A press that leaves the node after a chord still hears its own lift
  // off the node: no tap, and pressed retracts.
  await app.input([
    { type: "pointer", action: "down", ...at, button: 0 },
    { type: "pointer", action: "down", ...at, button: 2 },
    { type: "pointer", action: "up", ...at, button: 2 },
    { type: "pointer", action: "move", ...off },
    { type: "pointer", action: "up", ...off, button: 0 },
  ])
  expect(taps).toBe(1)
  expect(tap.pressed()).toBe(false)
})

test("the same button down again while held is a fresh press: a lost up's claim is dropped", async app => {
  let cancelled = 0
  let root = await app.mount(() => {
    let owner: ArenaOwner = { cancel: () => cancelled++ }
    return (
      <view
        label="pad"
        width={pct(100)}
        height={ROW_HEIGHT}
        onPointerDown={(e: PointerEvent) => {
          arena.claim(e.pointerId, owner)
        }}
      />
    )
  })
  let { x, y, width } = root.find({ label: "pad" }).box
  let at = { x: x + width / 2, y: y + ROW_HEIGHT / 2 }
  await app.input([{ type: "pointer", action: "down", ...at, button: 0 }])
  expect(cancelled).toBe(0)
  // No up came for that down.
  await app.input([{ type: "pointer", action: "down", ...at, button: 0 }])
  expect(cancelled).toBe(1)
  await app.input([{ type: "pointer", action: "up", ...at, button: 0 }])
})

// A synthetic event at (x, y); no ref is attached, so every position is
// inside.
let ev = (pointerId: number, x: number, y: number, button = 0): PointerEvent =>
  ({ timeStamp: 0, predicted: false, clientX: x, clientY: y, localX: x, localY: y, parentX: x, parentY: y, movementX: 0, movementY: 0, currentTarget: 1, target: 1, pointerId, pointerType: "touch", button, shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, stopPropagation() {}, getCoalescedEvents() { return this.predicted ? [] : [this] } }) as PointerEvent

test("the arena relation: a refused claim, a pointer cancel, a pending double-tap, an unmount", async () => {
  let taps: string[] = []
  let other: ArenaOwner = { cancel() {} }
  let dispose!: () => void
  let tap = createRoot(d => {
    dispose = d
    return createTap({ onTap: at => taps.push(`${at.clientX},${at.clientY}`) })
  })
  // The unmount cleanup registers once the root settles.
  flush()
  // A secondary button never taps.
  tap.handlers.onPointerDown(ev(70, 5, 5, 2))
  tap.handlers.onPointerUp(ev(70, 5, 5, 2))
  // A pointer another recognizer holds is not this tap's.
  arena.claim(71, other)
  tap.handlers.onPointerDown(ev(71, 5, 5))
  tap.handlers.onPointerUp(ev(71, 5, 5))
  arena.release(71, other)
  // The system taking the touch away ends the tap without firing.
  tap.handlers.onPointerDown(ev(72, 5, 5))
  tap.handlers.onPointerCancel(ev(72, 5, 5))
  tap.handlers.onPointerUp(ev(72, 5, 5))
  expect(taps).toEqual([])
  // A double-tap pending on the pointer holds the firing until it loses.
  arena.pend(73, other)
  tap.handlers.onPointerDown(ev(73, 5, 6))
  tap.handlers.onPointerUp(ev(73, 5, 6))
  expect(taps).toEqual([])
  arena.decide(73, other, false)
  expect(taps).toEqual(["5,6"])
  // An unmount drops a firing still held, and gives the pointer back.
  arena.pend(74, other)
  tap.handlers.onPointerDown(ev(74, 5, 7))
  tap.handlers.onPointerUp(ev(74, 5, 7))
  tap.handlers.onPointerDown(ev(75, 5, 8))
  dispose()
  arena.decide(74, other, false)
  expect(taps).toEqual(["5,6"])
  expect(arena.claim(75, other)).toBe(true)
  arena.release(75, other)
})

// The time scale contract (types.d.ts TransitionProps.timeScale, AGENTS.md
// animation) pinned against a running app: a sequence declared with
// transitions on a `<view timeScale>` holds while paused and resumes from
// where it stopped - a delayed `from` waits, a running tween stops - and a
// frozen subtree asks for no frames. A child declaring 1 keeps running, an
// exit ghost waits under a frozen panel, and removing the frozen panel
// itself never strands it. `timeRate(ref)` reads the effective rate.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createSignal, Show, timeRate } from "@solidrt/core"
import * as tree from "flux:rendertree"

// The sequence: a square that comes in 1 s after the mount and slides
// from x 0 to 400 over 4 s, linear, so app time in ms maps to x / 10.
const DELAY = 1000
const DURATION = 4000
const TARGET_X = 400
// Frames land on the 60 fps grid and a pause or resume lands between them,
// so a read is within a few frames of its time.
const FRAME_MS = 1000 / 60
const SLACK_FRAMES = 3
const SLACK = (TARGET_X / DURATION) * FRAME_MS * SLACK_FRAMES
// An exit's slide.
const EXIT_MS = 500
const EXIT_X = 100

let x = (app: TestApp, label: string) => (app.find({ label }).props.x as number | undefined) ?? 0

test("a paused sequence holds a delayed from and a running tween, and resumes from there", async app => {
  let [paused, setPaused] = createSignal(true)
  await app.mount(() => (
    <view flex={1} timeScale={paused() ? 0 : 1}>
      <d-view
        label="mover"
        x={TARGET_X}
        transition={{ x: { duration: DURATION, curve: "linear", from: { value: 0, delay: DELAY } } }}
      >
        <d-rect w={40} h={40} color="#fff" />
      </d-view>
    </view>
  ))
  // Mounted paused: it sits at its from, and the delay does not count.
  await app.advance(2 * DELAY)
  expect(x(app, "mover")).toBe(0)
  await app.settle({ maxMs: 100 })

  setPaused(false)
  await app.advance(DELAY + DURATION / 2)
  expect(Math.abs(x(app, "mover") - TARGET_X / 2)).toBeLessThan(SLACK)

  // Paused mid-slide: it stops where it is, with no frames asked for.
  setPaused(true)
  await app.frame()
  let held = x(app, "mover")
  await app.advance(DURATION)
  expect(x(app, "mover")).toBe(held)
  await app.settle({ maxMs: 100 })

  setPaused(false)
  await app.advance(DURATION / 4)
  expect(Math.abs(x(app, "mover") - (held + TARGET_X / 4))).toBeLessThan(SLACK)
  await app.settle()
  expect(x(app, "mover")).toBe(TARGET_X)
})

test("a child declaring 1 keeps running inside a frozen panel", async app => {
  let [target, setTarget] = createSignal(0)
  await app.mount(() => (
    <view flex={1} timeScale={0}>
      <d-view label="frozen" x={target()} transition={{ x: { duration: DURATION, curve: "linear" } }}>
        <d-rect w={40} h={40} color="#fff" />
      </d-view>
      <d-view label="live" timeScale={1} x={target()} transition={{ x: { duration: DURATION, curve: "linear" } }}>
        <d-rect w={40} h={40} color="#fff" />
      </d-view>
    </view>
  ))
  setTarget(TARGET_X)
  await app.advance(DURATION / 2)
  expect(x(app, "frozen")).toBe(0)
  expect(Math.abs(x(app, "live") - TARGET_X / 2)).toBeLessThan(SLACK)
})

test("an exit ghost waits under a frozen panel and leaves on resume", async app => {
  let [shown, setShown] = createSignal(true)
  let [paused, setPaused] = createSignal(true)
  await app.mount(() => (
    <view flex={1} timeScale={paused() ? 0 : 1}>
      <Show when={shown()}>
        <d-view label="ghost" transition={{ x: { duration: EXIT_MS, curve: "linear", exit: EXIT_X } }}>
          <d-rect w={40} h={40} color="#fff" />
        </d-view>
      </Show>
    </view>
  ))
  setShown(false)
  await app.advance(2 * EXIT_MS)
  expect(app.find({ label: "ghost" }).exists).toBe(true)
  expect(x(app, "ghost")).toBe(0)
  await app.settle({ maxMs: 100 })
  setPaused(false)
  await app.settle()
  expect(app.find({ label: "ghost" }).exists).toBe(false)
})

test("removing the frozen panel itself never strands it", async app => {
  let [shown, setShown] = createSignal(true)
  await app.mount(() => (
    <view flex={1}>
      <Show when={shown()}>
        <view label="panel" timeScale={0}>
          <d-view label="card" transition={{ x: { duration: EXIT_MS, curve: "linear", exit: EXIT_X } }}>
            <d-rect w={40} h={40} color="#fff" />
          </d-view>
        </view>
      </Show>
    </view>
  ))
  setShown(false)
  await app.frame()
  expect(app.find({ label: "panel" }).exists).toBe(true)
  // It leaves at the rate of the live parent it leaves from.
  await app.settle({ maxMs: 2 * EXIT_MS })
  expect(app.find({ label: "panel" }).exists).toBe(false)
})

test("timeRate reads the effective rate, null once the element is gone", async app => {
  let [shown, setShown] = createSignal(true)
  let [scale, setScale] = createSignal<number | null>(0.5)
  let panel!: { id: number }
  let inner!: { id: number }
  await app.mount(() => (
    <view flex={1}>
      <Show when={shown()}>
        <view label="panel" ref={el => (panel = el)} timeScale={scale()}>
          <d-view ref={el => (inner = el)} />
        </view>
      </Show>
    </view>
  ))
  expect(timeRate(panel)).toBe(0.5)
  expect(timeRate(inner)).toBe(0.5)
  setScale(0)
  await app.frame()
  expect(timeRate(inner)).toBe(0)
  setScale(null)
  await app.frame()
  expect(timeRate(panel)).toBe(1)
  expect(app.find({ label: "panel" }).props.timeScale).toBe(undefined)
  setShown(false)
  await app.settle()
  expect(timeRate(panel)).toBe(null)
})

test("a value that is no rate throws a TypeError and stores nothing", async app => {
  let node!: { id: number }
  await app.mount(() => <view label="panel" ref={el => (node = el)} timeScale={0.5} />)
  for (let bad of [-1, Number.NaN, Number.POSITIVE_INFINITY, "fast"]) {
    expect(() => tree.setProperty(node.id, "timeScale", bad)).toThrow(TypeError)
  }
  expect(() => tree.setProperty(node.id, "timeScale", -1)).toThrow(
    "<view>: timeScale must be a finite number >= 0, or null; got -1",
  )
  expect(() => tree.setProperty(node.id, "timeScale", "fast")).toThrow('got "fast"')
  // Named as a script names it, the same words as the 2d and 3d checks.
  expect(() => tree.setProperty(node.id, "timeScale", true)).toThrow("got true")
  expect(() => tree.setProperty(node.id, "timeScale", {})).toThrow("got object")
  expect(timeRate(node)).toBe(0.5)
  expect(app.find({ label: "panel" }).props.timeScale).toBe(0.5)
})

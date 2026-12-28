// The touch tuning: the fallback, the app's override and its read-back,
// the per-pointer-type choice the recognizers make, the test window's
// `touch` and `pointsPerMm` options standing in for the platform, and an
// unchanged platform value not republished. App tests, for the options;
// nothing here waits on time.

import { test, expect } from "@solidrt/test"
import { env, flush, pointsPerMm, runtimePolicies, setTouch, touch } from "@solidrt/core"
import { pastSlop } from "../src/gesture.ts"
import { setPlatformTouch } from "../src/touch.ts"
import type { PointerEvent } from "../src/types"

// A synthetic event of `pointerType` at (x, y).
let ev = (pointerType: string, x: number, y: number): PointerEvent =>
  ({ timeStamp: 0, clientX: x, clientY: y, localX: x, localY: y, parentX: x, parentY: y, movementX: 0, movementY: 0, currentTarget: 1, target: 1, pointerId: 1, pointerType, button: 0, shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, stopPropagation() {}, getCoalescedEvents() { return this.predicted ? [] : [this] } }) as PointerEvent

let down = { clientX: 0, clientY: 0 }

test("the fallback: no platform values, no density", () => {
  expect(touch().source).toBe("runtime")
  expect(touch().tapSlop).toBe(10)
  expect(touch().panSlop).toBe(8)
  expect(touch().doubleTapSlop).toBe(100)
  expect(touch().swipeMinDistance).toBe(24)
  expect(touch().swipeMinVelocity).toBe(300)
  expect(runtimePolicies.touch.tapSlop).toBe(10)
  expect(pointsPerMm()).toBe(null)
  expect(env.pointsPerMm).toBe(null)
})

test("setTouch overrides, merges, reads back and resets", () => {
  expect(touch().tapSlop).toBe(10)
  setTouch({ tapSlop: 40 })
  setTouch({ panSlop: 20 })
  flush()
  expect(touch().tapSlop).toBe(40)
  expect(touch().panSlop).toBe(20)
  expect(touch().doubleTapSlop).toBe(100)
  expect(touch().source).toBe("app")
  setTouch(null)
  flush()
  expect(touch().tapSlop).toBe(10)
  expect(touch().source).toBe("runtime")
})

test("setTouch validates", () => {
  expect(() => setTouch({ tapSlop: -1 })).toThrow("tapSlop")
  expect(() => setTouch({ tapSlop: Infinity })).toThrow("tapSlop")
  expect(() => setTouch({ tapSlop: Number.NaN })).toThrow("tapSlop")
  expect(() => setTouch({ source: "app" } as never)).toThrow("unknown field")
  expect(() => setTouch({ slop: 4 } as never)).toThrow("unknown field")
  expect(touch().source).toBe("runtime")
})

test("touch reads the tuning, a mouse or pen keeps the constant", () => {
  setTouch({ tapSlop: 40 })
  flush()
  // 20 points of travel: past the tap slop for a mouse (10), within it
  // for a finger (40).
  expect(pastSlop(ev("touch", 20, 0), down)).toBe(false)
  expect(pastSlop(ev("mouse", 20, 0), down)).toBe(true)
  expect(pastSlop(ev("pen", 20, 0), down)).toBe(true)
})

test(
  "the touch and pointsPerMm options stand in for the platform",
  () => {
    expect(touch().source).toBe("platform")
    expect(touch().tapSlop).toBe(24)
    expect(touch().panSlop).toBe(8)
    expect(pointsPerMm()).toBe(6)
    expect(env.pointsPerMm).toBe(6)
    setTouch({ panSlop: 2 })
    flush()
    expect(touch().source).toBe("app")
    expect(touch().tapSlop).toBe(24)
    setTouch(null)
    flush()
    expect(touch().source).toBe("platform")
    expect(touch().panSlop).toBe(8)
  },
  { touch: { tapSlop: 24 }, pointsPerMm: 6 },
)

test(
  "the platform's values arriving again change nothing",
  () => {
    // Every engine build delivers them twice (the replay, the init events):
    // the same values keep the same object, so no reader re-runs.
    let before = touch()
    setPlatformTouch({ tapSlop: 24 })
    flush()
    expect(touch()).toBe(before)
    setPlatformTouch({ tapSlop: 30 })
    flush()
    expect(touch()).not.toBe(before)
    expect(touch().tapSlop).toBe(30)
  },
  { touch: { tapSlop: 24 } },
)

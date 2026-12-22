// The anchor of a detached box (anchorX/anchorY on d-rect, d-oval,
// d-texture and d-shader), pinned against a running tree: a two-joint arm
// built from a table of two parts, one d-view per joint and each part at
// 0, 0 with its anchor, draws the same pixels as the same arm placed by
// offset arithmetic at every joint angle, and a pointer hits a part
// inside its anchored box and not where the unanchored box would sit.

import { test, expect } from "@solidrt/test"
import { createSignal } from "solid-js"
import { createTexture } from "@solidrt/core"
import type { PointerEvent } from "@solidrt/core"

// Each holder's size, and where the shoulder sits in it.
const SIZE = 160
const SHOULDER_X = 40
const SHOULDER_Y = 80
// The elbow's place along the upper arm, in the shoulder's frame.
const ELBOW = 48
// The sheet: a 16 x 8 texture, its top half the upper arm (red), its
// bottom half the lower arm (blue), drawn 4 px a texel.
const SHEET_W = 16
const SHEET_H = 8
const SCALE = 4

// The parts, as a packer's table would hold them: each one's rect in the
// sheet, its drawn size and where its joint is (the anchor). Data: no
// offset arithmetic anywhere in the anchored arm.
const PARTS = {
  upper: { srcX: 0, srcY: 0, srcW: 14, srcH: 4, w: 14 * SCALE, h: 4 * SCALE, anchorX: 0.1, anchorY: 0.5 },
  lower: { srcX: 0, srcY: 4, srcW: 12, srcH: 4, w: 12 * SCALE, h: 4 * SCALE, anchorX: 0.125, anchorY: 0.5 },
}

function sheet(): Uint8Array {
  let data = new Uint8Array(SHEET_W * SHEET_H * 4)
  for (let y = 0; y < SHEET_H; y++) {
    for (let x = 0; x < SHEET_W; x++) data.set(y < SHEET_H / 2 ? [255, 0, 0, 255] : [0, 0, 255, 255], (y * SHEET_W + x) * 4)
  }
  return data
}

test("a two-joint arm placed by anchors draws as the offset arithmetic does, at every angle", async app => {
  let [shoulder, setShoulder] = createSignal(0)
  let [elbow, setElbow] = createSignal(0)
  let root = await app.mount(() => {
    let texture = createTexture(sheet(), SHEET_W, SHEET_H, { filter: "nearest", label: "arm-sheet" })
    // The twin: centered nothing, each part moved off its joint by hand.
    let offset = (p: typeof PARTS.upper) => ({
      srcX: p.srcX,
      srcY: p.srcY,
      srcW: p.srcW,
      srcH: p.srcH,
      w: p.w,
      h: p.h,
      x: -p.anchorX * p.w,
      y: -p.anchorY * p.h,
    })
    return (
      <view flexDirection="row">
        <view label="anchored" width={SIZE} height={SIZE}>
          <d-view x={SHOULDER_X} y={SHOULDER_Y} rotate={shoulder()}>
            <d-texture src={texture} {...PARTS.upper} />
            <d-view x={ELBOW} rotate={elbow()}>
              <d-texture src={texture} {...PARTS.lower} />
            </d-view>
          </d-view>
        </view>
        <view label="offset" width={SIZE} height={SIZE}>
          <d-view x={SHOULDER_X} y={SHOULDER_Y} rotate={shoulder()}>
            <d-texture src={texture} {...offset(PARTS.upper)} />
            <d-view x={ELBOW} rotate={elbow()}>
              <d-texture src={texture} {...offset(PARTS.lower)} />
            </d-view>
          </d-view>
        </view>
      </view>
    )
  })
  for (let [a, b] of [
    [0, 0],
    [0.6, -1.1],
    [-0.9, 2.4],
  ] as const) {
    setShoulder(a)
    setElbow(b)
    await app.frame()
    let anchored = root.find({ label: "anchored" }).pixels()
    let offset = root.find({ label: "offset" }).pixels()
    let lit = 0
    let differing = 0
    for (let i = 0; i < anchored.data.length; i++) {
      if (anchored.data[i] !== offset.data[i]) differing++
      if (i % 4 === 3 && anchored.data[i]! > 0) lit++
    }
    expect(lit).toBeGreaterThan(0)
    expect(differing).toBe(0)
  }
})

test("a pointer hits an anchored box inside it, and not where the unanchored box would sit", async app => {
  let hits: string[] = []
  let root = await app.mount(() => (
    <view label="holder" width={SIZE} height={SIZE}>
      <d-rect
        label="part"
        x={SHOULDER_X}
        y={SHOULDER_Y}
        w={40}
        h={20}
        anchorX={0.5}
        anchorY={1}
        color="tomato"
        onPointerDown={(_: PointerEvent) => hits.push("part")}
      />
    </view>
  ))
  let { x, y } = root.find({ label: "holder" }).box
  // The box stands on (SHOULDER_X, SHOULDER_Y): (20, 60)..(60, 80).
  await app.tap({ x: x + SHOULDER_X, y: y + SHOULDER_Y - 10 })
  expect(hits).toEqual(["part"])
  // Where the box would be without the anchor: below and right of the
  // point. Nothing.
  await app.tap({ x: x + SHOULDER_X + 30, y: y + SHOULDER_Y + 10 })
  expect(hits).toEqual(["part"])
  // The tree reports the anchored box and the anchor props.
  let part = root.find({ label: "part" })
  expect(part.props.anchorX).toBe(0.5)
  expect(part.props.anchorY).toBe(1)
  expect(part.box.x - x).toBe(SHOULDER_X - 20)
  expect(part.box.y - y).toBe(SHOULDER_Y - 20)
})

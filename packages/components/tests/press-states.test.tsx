// The states createPress reports are the ones to draw: hover only for a pointer
// that hovers, nothing pressed or hovered while disabled, and focusVisible
// under the focusRing policy. The controls and an app's own Pressable draw by
// them, so the rules are tested here once. A Card has its own hover, by the same
// rule.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createSignal, setFocus } from "@solidrt/core"
import { Card, Checkbox, Pressable, createFocusNav, setPolicy } from "../src/index.ts"
import type { PressState } from "../src/index.ts"

const WIDTH = 160
const HEIGHT = 40
const INSIDE = { x: WIDTH / 2, y: HEIGHT / 2 }
const OUTSIDE = { x: WIDTH * 2, y: HEIGHT * 2 }

let [disabled, setDisabled] = createSignal(false)

/** A Pressable at the origin; `on()` names the states that are true. */
async function probe(app: TestApp) {
  setDisabled(false)
  let node!: { id: number }
  let state!: PressState
  let presses = 0
  await app.mount(() => {
    let nav = createFocusNav()
    return (
      <window {...nav.handlers}>
        <Pressable
          ref={(n) => (node = n)}
          focusable
          disabled={disabled()}
          onPress={() => presses++}
          layout={{ width: WIDTH, height: HEIGHT }}
        >
          {(s: PressState) => {
            state = s
            return <text>{s.hovered ? "hovered" : "idle"}</text>
          }}
        </Pressable>
      </window>
    )
  })
  let pointer = async (action: "move" | "down" | "up", at: object, pointerType = "mouse") => {
    await app.input([{ type: "pointer", action, ...at, pointerType }])
    await app.frame()
  }
  return {
    pointer,
    node: () => node,
    presses: () => presses,
    on: () =>
      (["pressed", "hovered", "focused", "focusVisible"] as const).filter((name) => state[name]),
  }
}

test("a mouse hovers and presses", async (app) => {
  let { pointer, on } = await probe(app)
  await pointer("move", INSIDE)
  expect(on()).toEqual(["hovered"])
  expect(app.find({ text: "hovered" }).exists).toBe(true)
  await pointer("down", INSIDE)
  expect(on().slice(0, 2)).toEqual(["pressed", "hovered"])
  await pointer("up", INSIDE)
  await pointer("move", OUTSIDE)
  expect(on().filter((name) => name === "pressed" || name === "hovered")).toEqual([])
})

test("a finger presses and never hovers", async (app) => {
  setPolicy({ interaction: "hybrid" })
  try {
    let { pointer, on, presses } = await probe(app)
    await pointer("down", INSIDE, "touch")
    expect(on()).toContain("pressed")
    // The router enters a finger into a node when it moves.
    await pointer("move", { x: INSIDE.x + 1, y: INSIDE.y }, "touch")
    expect(on()).toContain("pressed")
    expect(on().includes("hovered")).toBe(false)
    await pointer("up", INSIDE, "touch")
    expect(on().includes("hovered")).toBe(false)
    expect(presses()).toBe(1)
  } finally {
    setPolicy({ interaction: undefined })
  }
})

test("a finger does not end the hover of a mouse that rests there", async (app) => {
  setPolicy({ interaction: "hybrid" })
  try {
    let { pointer, on } = await probe(app)
    await pointer("move", INSIDE)
    await pointer("down", INSIDE, "touch")
    await pointer("move", { x: INSIDE.x + 1, y: INSIDE.y }, "touch")
    await pointer("up", INSIDE, "touch")
    expect(on()).toContain("hovered")
  } finally {
    setPolicy({ interaction: undefined })
  }
})

test("a Card shows its glare for a mouse and not for a finger", async (app) => {
  setPolicy({ interaction: "hybrid" })
  try {
    await app.mount(() => (
      <window>
        <view label="host">
          <Card lift layout={{ width: WIDTH, height: HEIGHT }}>
            {null}
          </Card>
        </view>
      </window>
    ))
    // The Card's face is the first rect, the glare over it the second.
    let glare = () => app.find({ label: "host" }).findAll({ kind: "rect" })[1]!.props.color
    let hidden = glare()
    let touch = { type: "pointer", pointerType: "touch" } as const
    await app.input([
      { ...touch, action: "down", ...INSIDE },
      { ...touch, action: "move", x: INSIDE.x + 1, y: INSIDE.y },
    ])
    await app.settle()
    expect(glare()).toBe(hidden)
    await app.input([{ ...touch, action: "up", ...INSIDE }])
    await app.input([{ type: "pointer", action: "move", ...INSIDE }])
    await app.settle()
    expect(glare()).toBe("gradient(radial)")
    // A finger that comes and goes leaves the mouse's glare.
    await app.input([
      { ...touch, action: "down", ...INSIDE },
      { ...touch, action: "move", x: INSIDE.x + 1, y: INSIDE.y },
      { ...touch, action: "up", ...INSIDE },
    ])
    await app.settle()
    expect(glare()).toBe("gradient(radial)")
  } finally {
    setPolicy({ interaction: undefined })
  }
})

test("the touch policy has no hover, a mouse or not", async (app) => {
  setPolicy({ interaction: "touch" })
  try {
    let { pointer, on } = await probe(app)
    await pointer("move", INSIDE)
    expect(on()).toEqual([])
  } finally {
    setPolicy({ interaction: undefined })
  }
})

test("a control that is disabled under the pointer is neither pressed nor hovered", async (app) => {
  let { pointer, on, presses } = await probe(app)
  await pointer("move", INSIDE)
  await pointer("down", INSIDE)
  setDisabled(true)
  await app.frame()
  expect(on().filter((name) => name === "pressed" || name === "hovered")).toEqual([])
  await pointer("up", INSIDE)
  expect(presses()).toBe(0)
})

test("focusVisible is the focus under the focusRing policy", async (app) => {
  let { on, node } = await probe(app)
  try {
    setPolicy({ focusRing: false })
    setFocus(node().id)
    await app.frame()
    expect(on()).toEqual(["focused"])
    setPolicy({ focusRing: true })
    await app.frame()
    expect(on()).toEqual(["focused", "focusVisible"])
    setFocus(null)
    await app.frame()
    expect(on()).toEqual([])
  } finally {
    setPolicy({ focusRing: undefined })
  }
})

test("a Checkbox that is disabled under the pointer is drawn at rest", async (app) => {
  setPolicy({ motion: "normal" })
  setDisabled(false)
  let changes: boolean[] = []
  try {
    await app.mount(() => (
      <window>
        <view label="host">
          <Checkbox disabled={disabled()} onChange={(on) => changes.push(on)} />
        </view>
      </window>
    ))
    // The host is the first view, the Checkbox's root the second. Its size is
    // no measure: the first pointer event sets the density.
    let root = () => app.find({ label: "host" }).findAll({ kind: "view" })[1]!
    let at = { x: root().box.width / 2, y: root().box.height / 2 }
    await app.input([{ type: "pointer", action: "down", ...at }])
    await app.settle()
    expect(root().props.scale).toBeLessThan(1)
    setDisabled(true)
    await app.settle()
    expect(root().props.scale).toBe(1)
    await app.input([{ type: "pointer", action: "up", ...at }])
    await app.settle()
    expect(changes).toEqual([])
  } finally {
    setPolicy({ motion: undefined })
  }
})

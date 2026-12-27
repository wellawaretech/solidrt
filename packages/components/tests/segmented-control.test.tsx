// A SegmentedControl mounts without a reactive-read warning, also over
// options held in a store, and its selected segment follows a controlled
// value and a keyboard cycle. The selection shows in the label colors and
// the focus moves through the real key pipeline, so this is an app test.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createSignal, createStore, onLayout, parseColor } from "@solidrt/core"
import { SegmentedControl, createFocusNav, theme } from "../src/index.ts"

const OPTIONS = [
  { value: "a", label: "Alpha" },
  { value: "b", label: "Beta" },
  { value: "c", label: "Gamma" },
]

// The code Solid's dev build opens the untracked-read warning with.
const STRICT_READ = "[STRICT_READ_UNTRACKED]"

// Collects every console warning while `body` runs.
async function collectWarnings(body: () => Promise<void>): Promise<string[]> {
  let warnings: string[] = []
  let warn = console.warn
  console.warn = (...args: unknown[]) => {
    warnings.push(args.map(String).join(" "))
  }
  try {
    await body()
  } finally {
    console.warn = warn
  }
  return warnings
}

// The label color of the segment showing `label`, packed for comparison
// (the record and the theme spell a color differently).
let labelColor = (app: TestApp, label: string) =>
  parseColor(String(app.find({ text: label }).props.color))

test("mounting over plain or store-backed options warns no untracked read", async app => {
  let [store] = createStore({ options: OPTIONS.map(o => ({ ...o })) })
  let warnings = await collectWarnings(async () => {
    await app.mount(() => (
      <view>
        <SegmentedControl options={OPTIONS} defaultValue="a" />
        <SegmentedControl options={store.options} defaultValue="a" />
      </view>
    ))
    await app.settle()
  })
  expect(warnings.filter(w => w.includes(STRICT_READ))).toEqual([])
})

test("the selected segment follows a controlled value", async app => {
  let [value, setValue] = createSignal("a")
  await app.mount(() => <SegmentedControl options={OPTIONS} value={value()} onChange={setValue} />)
  await app.settle()
  expect(labelColor(app, "Alpha")).toBe(parseColor(theme.color.onPrimary))
  expect(labelColor(app, "Gamma")).toBe(parseColor(theme.color.text))
  setValue("c")
  await app.settle()
  expect(labelColor(app, "Alpha")).toBe(parseColor(theme.color.text))
  expect(labelColor(app, "Gamma")).toBe(parseColor(theme.color.onPrimary))
})

test("a keyboard cycle moves the selection", async app => {
  let [value, setValue] = createSignal("a")
  await app.mount(() => {
    let nav = createFocusNav()
    return (
      <window {...nav.handlers}>
        <SegmentedControl options={OPTIONS} value={value()} onChange={setValue} />
      </window>
    )
  })
  // The first Tab focuses Alpha, the second Beta.
  await app.key("Tab")
  await app.key("Tab")
  await app.key("Enter")
  await app.settle()
  expect(value()).toBe("b")
  expect(labelColor(app, "Beta")).toBe(parseColor(theme.color.onPrimary))
  expect(labelColor(app, "Alpha")).toBe(parseColor(theme.color.text))
})

// The width of the control, which its segments share equally.
const CONTROL_WIDTH = 400

test("options built inline on every read still place the indicator under the selected segment", async app => {
  let names = ["Alpha", "Beta"]
  await app.mount(() => (
    <view width={CONTROL_WIDTH}>
      <SegmentedControl options={names.map(label => ({ value: label, label }))} defaultValue="Beta" />
    </view>
  ))
  await app.settle()
  // The indicator is the rect in the accent color; a segment has rects of
  // its own on the same box.
  let accent = parseColor(theme.color.primary)
  let indicator = app.findAll({ kind: "rect" }).find(rect => parseColor(String(rect.props.color)) === accent)
  let half = CONTROL_WIDTH / names.length
  expect(indicator?.box.x).toBe(half)
  expect(indicator?.box.width).toBe(half)
})

test("the first frame queues one timer, however many layout rounds it has", async app => {
  let [rows, setRows] = createSignal(1)
  let timers = 0
  let rounds = 0
  let real = globalThis.setTimeout
  globalThis.setTimeout = ((...args: Parameters<typeof real>) => {
    timers++
    return real(...args)
  }) as typeof real
  try {
    await app.mount(() => {
      onLayout(() => {
        rounds++
        setRows(n => Math.min(n + 1, 3))
      })
      return (
        <view>
          <view height={rows()} />
          <SegmentedControl options={OPTIONS} defaultValue="a" />
        </view>
      )
    })
    await app.settle()
  } finally {
    globalThis.setTimeout = real
  }
  expect(rounds).toBeGreaterThan(2)
  expect(timers).toBe(1)
})

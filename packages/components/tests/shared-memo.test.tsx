// The memos the components share for the app's life: the policies, the type
// roles, the fades and the light's axis. The first read of one can come from
// anywhere an app reads: a component, the callback of an effect, a handler
// while an action is in flight. Every test runs in an engine of its own, so
// its first read is the app's.

import { test, expect } from "@solidrt/test"
import { Show, action, createEffect, createRenderEffect, createSignal } from "@solidrt/core"
import { policy, setPolicy, setTheme, theme, typeStyle } from "../src/index.ts"
import { themeAxis } from "../src/light.ts"
import { colorFade } from "../src/motion.tsx"

const HEADING_SIZE = 40
const FADE_MS = 700

// What the shared memos give, by the state each derives from.
let values: Record<string, { read: () => unknown; change: () => void }> = {
  "a policy": {
    read: () => policy.textScale,
    change: () => setPolicy({ textScale: 2 }),
  },
  "a type role": {
    read: () => typeStyle("heading").fontSize,
    change: () =>
      setTheme({ text: { ...theme.text, heading: { ...theme.text.heading, size: HEADING_SIZE } } }),
  },
  "a fade": {
    read: () => JSON.stringify(colorFade()),
    change: () => setTheme({ motion: { ...theme.motion, base: FADE_MS } }),
  },
  "the light's axis": {
    read: () => JSON.stringify(themeAxis()),
    change: () => setTheme({ light: { ...theme.light, direction: [1, 0, -1] } }),
  },
}

let effects = { createEffect, createRenderEffect }

for (let [name, { read, change }] of Object.entries(values)) {
  for (let kind of ["createEffect", "createRenderEffect"] as const) {
    test(`the callback of ${kind} can be the first to read ${name}, and follows a change`, async (app) => {
      let [turn, setTurn] = createSignal(0)
      let seen: unknown[] = []
      let Reader = () => {
        effects[kind](turn, () => void seen.push(read()))
        return <view width={1} height={1} />
      }
      await app.mount(() => <Reader />)
      expect(seen.length).toBe(1)
      change()
      setTurn(1)
      await app.frame()
      expect(seen.length).toBe(2)
      expect(seen[1]).not.toBe(seen[0])
      expect(seen[1]).toBe(read())
    })
  }

  test(`${name} outlives the component that read it first`, async (app) => {
    let [first, setFirst] = createSignal(true)
    let Reader = () => <text>{String(read())}</text>
    await app.mount(() => (
      <view>
        <Show when={first()} fallback={<Reader />}>
          <Reader />
        </Show>
      </view>
    ))
    let before = app.find({ kind: "text" }).text
    setFirst(false)
    await app.frame()
    expect(app.find({ kind: "text" }).text).toBe(before)
    change()
    await app.frame()
    expect(app.find({ kind: "text" }).text).not.toBe(before)
    expect(app.find({ kind: "text" }).text).toBe(String(read()))
  })

  test(`${name} can be read first while an action holds its change: the value on screen, then the new one`, async (app) => {
    let land = () => {}
    let [late, setLate] = createSignal(false)
    let Reader = () => <text>{String(read())}</text>
    await app.mount(() => <view>{late() ? <Reader /> : null}</view>)
    let done = action(function* () {
      change()
      yield new Promise<void>((resolve) => (land = resolve))
    })()
    await app.frame()
    // A plain read, as a handler's, and a component mounted during the hold.
    let held = String(read())
    setLate(true)
    await app.frame()
    expect(app.find({ kind: "text" }).text).toBe(held)
    land()
    await done
    await app.frame()
    expect(String(read())).not.toBe(held)
    expect(app.find({ kind: "text" }).text).toBe(String(read()))
  })
}

test("a shared memo that reads another for the first time reports nothing", async (app) => {
  // Solid warns when a memo is made on an ancestor of the running code.
  let warned: string[] = []
  let warn = console.warn
  console.warn = (...args: unknown[]) => void warned.push(args.join(" "))
  try {
    await app.mount(() => (
      <text>
        {Object.values(values)
          .map(({ read }) => String(read()))
          .join()}
      </text>
    ))
  } finally {
    console.warn = warn
  }
  expect(warned).toEqual([])
})

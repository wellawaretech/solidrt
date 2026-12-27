// The components that put their caller's props on a root view hand over only
// the ones that are set. A prop set after the mount reaches the view, one
// that changes is replaced and one that goes away is cleared; the
// component's own values on that view hold beside them.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createSignal, getFocusables, setFocus } from "@solidrt/core"
import { Image, Pressable, ScrollView, View } from "../src/index.ts"
import type { InputProps, LayoutProps } from "@solidrt/core"
import type { StyleProps } from "../src/types.ts"

const BOX: LayoutProps = { width: 200, height: 60 }
const FOCUS_NAMES = ["onFocus", "onBlur", "onKeyDown", "onKeyUp", "onTextInput"] as const
const POINTER_NAMES = [
  "onPointerEnter",
  "onPointerLeave",
  "onPointerDown",
  "onPointerUp",
  "onPointerCancel",
  "onPointerMove",
  "onWheel",
] as const

type Props = InputProps & { layout?: LayoutProps; style?: StyleProps }

let hosts: Record<string, { ui: (props: () => Props) => unknown; names: readonly string[] }> = {
  View: { ui: (props) => <View {...props()} />, names: [...POINTER_NAMES, ...FOCUS_NAMES] },
  Pressable: {
    ui: (props) => <Pressable {...props()} />,
    names: [...POINTER_NAMES, ...FOCUS_NAMES],
  },
  ScrollView: { ui: (props) => <ScrollView {...props()} />, names: POINTER_NAMES },
  Image: {
    ui: (props) => <Image src="none.png" onError={() => {}} {...props()} />,
    names: [...POINTER_NAMES, ...FOCUS_NAMES],
  },
}

// The component's root view: the first view in the box it is mounted in.
let rootView = (app: TestApp) => app.findAll({ kind: "view" })[1]!

async function mountHost(app: TestApp, name: string) {
  let [props, setProps] = createSignal<Props>({ layout: BOX })
  await app.mount(() => <view>{hosts[name]!.ui(props) as any}</view>)
  let child = () => rootView(app)
  return {
    child,
    set: async (next: Props) => {
      setProps(() => next)
      await app.frame()
    },
  }
}

for (let [name, host] of Object.entries(hosts)) {
  test(`${name}: layout and style set later, changed and taken away`, async (app) => {
    let { child, set } = await mountHost(app, name)
    expect(child().box.width).toBe(200)
    await set({ layout: { width: 120, height: 60 }, style: { opacity: 0.5, x: 10, y: 4 } })
    expect(child().box).toMatchObject({ x: 10, y: 4, width: 120, height: 60 })
    expect(child().props).toMatchObject({ opacity: 0.5, x: 10, y: 4 })
    await set({ layout: BOX, style: { opacity: 0.25, scale: 2 } })
    // Pressable animates its scale by default.
    await app.settle()
    expect(child().props).toMatchObject({ opacity: 0.25, scale: 2 })
    await set({ layout: BOX })
    await app.settle()
    expect(child().box).toMatchObject({ x: 0, y: 0, width: 200, height: 60 })
    expect(child().props.opacity).toBeUndefined()
  })

  test(`${name}: handlers set later are heard and dropped`, async (app) => {
    let heard = new Set<string>()
    let { child, set } = await mountHost(app, name)
    let handlers = Object.fromEntries(
      host.names.map((handler) => [handler, () => heard.add(handler)]),
    ) as InputProps
    let at = { x: 5, y: 5 }
    let away = { x: 900, y: 600 }
    let drive = async () => {
      heard.clear()
      await app.input([{ type: "pointer", action: "move", ...at }])
      await app.tap(at)
      await app.input([{ type: "pointer", action: "down", ...at }])
      await app.input([{ type: "pointer", action: "cancel", ...at }])
      await app.input([{ type: "wheel", ...at, deltaX: 0, deltaY: 10 }])
      setFocus(child().record.id)
      await app.frame()
      await app.key("a")
      await app.type("b")
      setFocus(null)
      await app.input([{ type: "pointer", action: "move", ...away }])
      return [...heard].sort()
    }
    expect(await drive()).toEqual([])
    await set({ layout: BOX, ...handlers })
    expect(await drive()).toEqual([...host.names].sort())
    await set({ layout: BOX })
    expect(await drive()).toEqual([])
  })
}

test("View: every transform key of its style reaches the view", async (app) => {
  let style: StyleProps = {
    x: 1,
    y: 2,
    scale: 2,
    scaleX: 3,
    scaleY: 4,
    rotate: 0.1,
    rotateX: 0.2,
    rotateY: 0.3,
    perspective: 500,
    originX: 6,
    originY: 7,
    clipRadius: 8,
    opacity: 0.5,
  }
  let { child, set } = await mountHost(app, "View")
  await set({ layout: BOX, style })
  let shown = child().props
  for (let key of Object.keys(style)) expect(shown[key]).toBeDefined()
})

test("Image clips to a border radius, over its layout's own overflow", async (app) => {
  let { child, set } = await mountHost(app, "Image")
  expect(child().props.overflow).toBeUndefined()
  await set({ layout: BOX, style: { borderRadius: 9 } })
  expect(child().props.overflow).toBe("hidden")
  await set({ layout: { ...BOX, overflow: "scroll" } })
  expect(child().props.overflow).toBe("scroll")
})

test("Pressable: a style function follows the press, disabled takes no pointer, and focusable is opt-in", async (app) => {
  let presses = 0
  let downs = 0
  let [disabled, setDisabled] = createSignal(false)
  await app.mount(() => (
    <view>
      <Pressable
        layout={BOX}
        focusable
        pointerEvents="auto"
        disabled={disabled()}
        onPress={() => (presses += 1)}
        onPointerDown={() => (downs += 1)}
        style={(state) => ({ opacity: state.pressed ? 0.5 : 1 })}
      />
    </view>
  ))
  let child = () => rootView(app)
  await app.input([{ type: "pointer", action: "down", x: 5, y: 5 }])
  expect(child().props.opacity).toBe(0.5)
  await app.input([{ type: "pointer", action: "up", x: 5, y: 5 }])
  expect(child().props.opacity ?? 1).toBe(1)
  expect(presses).toBe(1)
  expect(getFocusables()).toContain(child().record.id)
  setDisabled(true)
  await app.frame()
  await app.tap({ x: 5, y: 5 })
  expect(presses).toBe(1)
  expect(downs).toBe(1)
  expect(getFocusables()).not.toContain(child().record.id)
})

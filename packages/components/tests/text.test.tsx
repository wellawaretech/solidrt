// Text: every prop follows its caller for the life of the component (set at
// the mount, later, changed, taken away), on the node that owns it - the box
// and the transform on the wrapper view, the font and the color on the text
// node - and so do the theme and the policies. A mounted Text runs again only
// when a value it draws changes.

import { test, expect } from "@solidrt/test"
import type { TestApp } from "@solidrt/test"
import { createSignal, gamepads, parseColor, setFocus } from "@solidrt/core"
import {
  Text,
  darkTheme,
  defaultPolicyResolver,
  lightTheme,
  policy,
  setPolicy,
  setPolicyResolver,
  setTheme,
  theme,
  typeStyle,
} from "../src/index.ts"
import type { TextProps } from "../src/index.ts"

let packed = (color: unknown) => parseColor(String(color))

// Mounts one Text whose props are a signal, so a key appears, changes and
// goes the way a caller's spread makes it. `box` is the wrapper view (what
// `ref` hands out), `text` the text node.
async function mountText(app: TestApp, initial: TextProps) {
  let [props, setProps] = createSignal<TextProps>(initial)
  let box = app.ref()
  await app.mount(() => (
    <Text ref={box} {...props()}>
      copy
    </Text>
  ))
  return {
    box,
    text: app.find({ text: "copy", kind: "text" }),
    set: async (next: TextProps) => {
      setProps(() => next)
      await app.frame()
    },
  }
}

const LINEAR_MS = 200
const HALF_MS = LINEAR_MS / 2
// Longer than the theme's own fade, to tell the two apart by their length.
const LONG_FADE_MS = 600

// How long the app stays in motion, ms of app time.
async function timeToRest(app: TestApp): Promise<number> {
  let start = Date.now()
  await app.settle()
  return Date.now() - start
}

let linear = { duration: LINEAR_MS, curve: "linear" as const }

test("ref hands out the wrapper view, which holds the text node", async (app) => {
  let { box, text } = await mountText(app, {})
  expect(box.record.kind).toBe("view")
  expect(text.record.id).not.toBe(box.record.id)
  expect(box.find({ text: "copy", kind: "text" }).exists).toBe(true)
})

test("a style prop set later reaches the wrapper, changes there and goes away", async (app) => {
  let { box, set } = await mountText(app, {})
  expect(box.props.opacity).toBeUndefined()
  await set({ style: { opacity: 0.5, x: 10, y: 4, scale: 2, rotate: 1 } })
  expect(box.props).toMatchObject({ opacity: 0.5, x: 10, y: 4, scale: 2, rotate: 1 })
  await set({ style: { opacity: 0.25 } })
  expect(box.props.opacity).toBe(0.25)
  expect(box.box).toMatchObject({ x: 0, y: 0 })
  expect({ x: 0, y: 0, scale: 1, rotate: 0, ...box.props }).toMatchObject({
    x: 0,
    y: 0,
    scale: 1,
    rotate: 0,
  })
  await set({})
  expect(box.props.opacity).toBeUndefined()
})

test("layout: the box fields go on the wrapper, the font fields on the text, and each goes away", async (app) => {
  // The renderer warns about a prop an element does not take, a font on a view.
  let warned: string[] = []
  let warn = console.warn
  console.warn = (...args: unknown[]) => void warned.push(args.join(" "))
  let { box, text, set } = await mountText(app, { layout: { width: 200 } })
  let body = typeStyle("body")
  expect(box.box.width).toBe(200)
  await set({
    layout: {
      width: 120,
      padding: 8,
      fontSize: 30,
      fontWeight: 700,
      fontStyle: "italic",
      lineHeight: 2,
      textAlign: "center",
      maxLines: 1,
    },
  })
  expect(box.box.width).toBe(120)
  expect(text.box.x - box.box.x).toBe(8)
  expect(text.props).toMatchObject({
    fontSize: 30,
    fontWeight: 700,
    fontStyle: "italic",
    lineHeight: 2,
    textAlign: "center",
    maxLines: 1,
  })
  expect(box.props.fontSize).toBeUndefined()
  await set({ layout: { width: 120 } })
  expect(text.box.x - box.box.x).toBe(0)
  expect(text.props).toMatchObject({
    fontSize: body.fontSize,
    fontWeight: body.fontWeight,
    lineHeight: body.lineHeight,
  })
  expect(text.props.maxLines).toBeUndefined()
  expect(text.props.textAlign).toBeUndefined()
  console.warn = warn
  expect(warned.filter((line) => line.includes("Ignoring property"))).toEqual([])
})

test("handlers and pointerEvents set later are heard, replaced and dropped", async (app) => {
  let heard: string[] = []
  let { box, set } = await mountText(app, { layout: { width: 200, height: 60 } })
  let layout = { width: 200, height: 60 }
  await app.tap(box)
  expect(heard).toEqual([])
  await set({
    layout,
    onPointerDown: () => heard.push("down"),
    onPointerUp: () => heard.push("up"),
  })
  await app.tap(box)
  expect(heard).toEqual(["down", "up"])
  await set({ layout, onPointerDown: () => heard.push("other") })
  await app.tap(box)
  expect(heard).toEqual(["down", "up", "other"])
  await set({ layout, onPointerDown: () => heard.push("none"), pointerEvents: "none" })
  await app.tap({ x: box.box.x + 5, y: box.box.y + 5 })
  expect(heard).toEqual(["down", "up", "other"])
  await set({ layout, onPointerDown: () => heard.push("again") })
  await app.tap(box)
  expect(heard).toEqual(["down", "up", "other", "again"])
  await set({ layout })
  await app.tap(box)
  expect(heard).toEqual(["down", "up", "other", "again"])
})

test("every handler a Text takes is forwarded, set at the mount or later", async (app) => {
  let names = [
    "onPointerEnter",
    "onPointerLeave",
    "onPointerDown",
    "onPointerUp",
    "onPointerCancel",
    "onPointerMove",
    "onWheel",
    "onFocus",
    "onBlur",
    "onKeyDown",
    "onKeyUp",
    "onTextInput",
  ] as const
  let heard = new Set<string>()
  let handlers = Object.fromEntries(names.map((name) => [name, () => heard.add(name)])) as TextProps
  let { box, set } = await mountText(app, {})
  await set({ ...handlers, layout: { width: 200, height: 60 } })
  let at = { x: box.box.x + 5, y: box.box.y + 5 }
  await app.input([{ type: "pointer", action: "move", ...at }])
  await app.tap(at)
  await app.input([{ type: "pointer", action: "down", ...at }])
  await app.input([{ type: "pointer", action: "cancel", ...at }])
  await app.input([{ type: "wheel", ...at, deltaX: 0, deltaY: 10 }])
  setFocus(box.record.id)
  await app.frame()
  await app.key("a")
  await app.type("b")
  setFocus(null)
  await app.input([{ type: "pointer", action: "move", x: 900, y: 600 }])
  expect([...heard].sort()).toEqual([...names].sort())
})

test("variant, color and muted change the text in place", async (app) => {
  let { text, set } = await mountText(app, {})
  let id = text.record.id
  await set({ variant: "title", muted: true })
  await app.settle()
  expect(text.props.fontSize).toBe(typeStyle("title").fontSize)
  expect(packed(text.props.color)).toBe(packed(theme.color.textMuted))
  await set({ variant: "title", muted: true, color: "danger" })
  await app.settle()
  expect(packed(text.props.color)).toBe(packed(theme.color.danger))
  await set({ style: { color: "#123456" } })
  await app.settle()
  expect(packed(text.props.color)).toBe(packed("#123456"))
  expect(text.props.fontSize).toBe(typeStyle("body").fontSize)
  expect(text.record.id).toBe(id)
})

test("a theme change reaches a mounted Text: the type scale, the family, the color and the fade", async (app) => {
  let { text } = await mountText(app, { variant: "caption" })
  setTheme({ text: { caption: { size: 19, lineHeight: 1.7, weight: 800 }, fontFamily: "mono" } })
  await app.frame()
  expect(text.props).toMatchObject({
    fontSize: 19,
    lineHeight: 1.7,
    fontWeight: 800,
    fontFamily: "mono",
  })
  // The fade takes the theme's new duration.
  setTheme({ motion: { base: LONG_FADE_MS } })
  await app.settle()
  setTheme({ color: { text: "#ff0000" } })
  expect(await timeToRest(app)).toBeGreaterThan(LONG_FADE_MS / 2)
  expect(packed(text.props.color)).toBe(packed("#ff0000"))
  setTheme(lightTheme)
  await app.settle()
  expect(packed(text.props.color)).toBe(packed(lightTheme.color.text))
  setTheme(darkTheme)
  await app.settle()
  expect(text.props.fontSize).toBe(darkTheme.text.caption.size)
})

test("policy.textScale scales the role's and an explicit font size, and policy.motion gates the fade", async (app) => {
  let { text, set } = await mountText(app, {})
  setPolicy({ textScale: 2 })
  await app.frame()
  expect(text.props.fontSize).toBe(theme.text.body.size * 2)
  await set({ layout: { fontSize: 11 } })
  expect(text.props.fontSize).toBe(22)
  setPolicy({ textScale: undefined })
  await app.frame()
  expect(text.props.fontSize).toBe(11)

  await app.settle()
  await set({ color: "danger" })
  expect(await timeToRest(app)).toBeGreaterThan(theme.motion.base / 2)
  setPolicy({ motion: "none" })
  await app.settle()
  await set({ color: "primary" })
  expect(await timeToRest(app)).toBeLessThan(theme.motion.base / 2)
  setPolicy({ motion: undefined })
  await app.settle()
  await set({ color: "danger" })
  expect(await timeToRest(app)).toBeGreaterThan(theme.motion.base / 2)
})

test("transitions run on the node that owns the property, and their end events name it", async (app) => {
  let ended: string[] = []
  let base: TextProps = {
    transition: { opacity: linear, color: linear },
    onTransitionEnd: (e) => ended.push(e.property),
  }
  let { box, text, set } = await mountText(app, {
    ...base,
    style: { opacity: 1, color: "#000000" },
  })
  await app.settle()
  ended.length = 0
  await set({ ...base, style: { opacity: 0, color: "#ffffff" } })
  await app.advance(HALF_MS)
  expect(ended).toEqual([])
  await app.settle()
  expect(ended.sort()).toEqual(["color", "opacity"])
  expect(box.props.opacity).toBe(0)
  expect(packed(text.props.color)).toBe(packed("#ffffff"))
})

test("a transition declared in the same update as the value animates it; a value taken away snaps", async (app) => {
  let ended: string[] = []
  let onTransitionEnd: TextProps["onTransitionEnd"] = (e) => ended.push(e.property)
  let { box, set } = await mountText(app, { onTransitionEnd, style: { opacity: 0.2 } })
  await app.settle()
  ended.length = 0
  await set({ onTransitionEnd, transition: { opacity: linear }, style: { opacity: 1 } })
  expect(await timeToRest(app)).toBeGreaterThan(HALF_MS)
  expect(ended).toEqual(["opacity"])
  await set({ onTransitionEnd, transition: { opacity: linear }, style: { opacity: 0.2 } })
  await app.settle()
  ended.length = 0
  await set({ onTransitionEnd, transition: { opacity: linear } })
  expect(box.props.opacity).toBeUndefined()
  await app.settle()
  expect(ended).toEqual([])
})

test("a shorthand transition times both nodes, null turns the theme's fade off, and taking it away brings it back", async (app) => {
  let shorthand = `${LONG_FADE_MS}ms linear`
  let { set } = await mountText(app, { color: "text", style: { opacity: 1 } })
  await app.settle()
  let timed = async (props: TextProps) => {
    await set(props)
    return timeToRest(app)
  }
  expect(
    await timed({ color: "danger", transition: shorthand, style: { opacity: 1 } }),
  ).toBeGreaterThan(LONG_FADE_MS / 2)
  expect(
    await timed({ color: "danger", transition: shorthand, style: { opacity: 0.5 } }),
  ).toBeGreaterThan(LONG_FADE_MS / 2)
  expect(await timed({ color: "primary", transition: null, style: { opacity: 1 } })).toBeLessThan(
    theme.motion.base / 2,
  )
  let faded = await timed({ color: "danger", style: { opacity: 1 } })
  expect(faded).toBeGreaterThan(theme.motion.base / 2)
  expect(faded).toBeLessThan(LONG_FADE_MS / 2)
})

test("a mounted Text runs again when a policy value it reads changes, not on what the resolver reads", async (app) => {
  // Text reads its layout in each of its updates, so the reads count them.
  let reads = 0
  let layout = () => {
    reads += 1
    return { width: 200 }
  }
  await app.mount(() => (
    <view>
      <Text layout={layout()}>copy</Text>
      <text>{String(gamepads().some((pad) => pad != null && pad.buttons.length > 0))}</text>
    </view>
  ))
  await app.input([{ type: "gamepad", action: "connect" }])
  await app.settle()
  let before = reads
  await app.input([{ type: "gamepad", action: "set", slot: 0, buttons: ["south"] }])
  // The snapshot did arrive.
  expect(app.find({ text: "true" }).exists).toBe(true)
  await app.input([{ type: "gamepad", action: "set", slot: 0, buttons: [], axes: { leftX: 0.5 } }])
  expect(reads).toBe(before)
  setPolicy({ textScale: 2 })
  await app.frame()
  expect(reads).toBeGreaterThan(before)
  expect(app.find({ text: "copy", kind: "text" }).props.fontSize).toBe(theme.text.body.size * 2)
})

test("policies follow the facts behind the default resolver", async (app) => {
  await app.mount(() => <text>{`${policy.interaction}, ring ${policy.focusRing}`}</text>)
  let shown = app.find({ kind: "text" })
  expect(shown.text).toBe("hybrid, ring false")
  await app.input([{ type: "gamepad", action: "connect" }])
  await app.settle()
  expect(shown.text).toBe("hybrid, ring true")
  await app.tap({ x: 5, y: 5 }, { pointerType: "touch" })
  await app.settle()
  expect(shown.text).toBe("touch, ring true")
  // An override wins, and undefined hands the policy back.
  setPolicy({ focusRing: false })
  await app.settle()
  expect(shown.text).toBe("touch, ring false")
  setPolicy({ focusRing: undefined })
  await app.settle()
  expect(shown.text).toBe("touch, ring true")
})

test("an app's own resolver runs on every read, so one that reads plain state is never held", async (app) => {
  let scale = 2
  let [more, setMore] = createSignal(1)
  setPolicyResolver((caps) => ({ ...defaultPolicyResolver(caps), textScale: scale * more() }))
  let [shown, setShown] = createSignal(["first"])
  await app.mount(() => (
    <view>
      {shown().map((name) => (
        <Text>{name}</Text>
      ))}
    </view>
  ))
  let size = (text: string) => app.find({ text, kind: "text" }).props.fontSize
  expect(size("first")).toBe(theme.text.body.size * 2)
  expect(policy.textScale).toBe(2)
  // Plain state: a read and a mount after the change take it.
  scale = 3
  expect(policy.textScale).toBe(3)
  setShown(["second"])
  await app.frame()
  expect(size("second")).toBe(theme.text.body.size * 3)
  // Reactive state reaches the mounted one.
  setMore(2)
  await app.frame()
  expect(size("second")).toBe(theme.text.body.size * 6)
  // And back to the default resolver, live.
  setPolicyResolver(defaultPolicyResolver)
  await app.frame()
  expect(size("second")).toBe(theme.text.body.size)
  setPolicy({ textScale: 2 })
  await app.frame()
  expect(size("second")).toBe(theme.text.body.size * 2)
})

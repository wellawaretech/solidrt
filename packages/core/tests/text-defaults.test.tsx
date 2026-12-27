// withTextDefaults writes its values as ordinary properties on each <text> and
// <d-text> built in it that does not set them itself: nested providers
// merge per key and `null` clears one, a provider change reaches the nodes
// that do not claim the key, an explicit prop set back to undefined falls
// back to the default, a <span> is left to its <text>, a portaled text keeps
// the defaults of where it was written, no provider writes nothing, and a
// default change rebuilds nothing. The defaults are native properties, so
// this is an app test that reads them back through `node.props` (which
// reports color, family, size, style, weight and line height on a text).

import { test, expect } from "@solidrt/test"
import { children, createMemo, createPortal, createSignal, Loading, parseColor, Show, textDefaults, untrack, withTextDefaults } from "../src/index.ts"
import type { Element, TextDefaultsOptions } from "../src/index.ts"

// The thinnest component over the function, so the cases read as JSX (the
// components package ships one).
let TextDefaults = (props: TextDefaultsOptions & { children?: any }) =>
  withTextDefaults(
    () => props,
    () => children(() => props.children) as unknown as Element,
  )

// Distinct values per role, so a read names where it came from.
const OUTER_SIZE = 30
const INNER_SIZE = 12
const EXPLICIT_SIZE = 40
const NEXT_SIZE = 24
// A line height multiplier, as the text props take it.
const LINE_HEIGHT = 1.5
const OUTER_COLOR = "#ff0000"
const NEXT_COLOR = "#00ff00"
const EXPLICIT_COLOR = "#0000ff"

let packed = (color: unknown) => parseColor(String(color))

// A promise and the function that resolves it, for data that lands on call.
function gate(): { opened: Promise<void>; open: () => void } {
  let open!: () => void
  let opened = new Promise<void>(done => (open = done))
  return { opened, open }
}

test("a text takes the provider's values, and an explicit prop wins over them", async app => {
  await app.mount(() => (
    <TextDefaults color={OUTER_COLOR} fontFamily="mono" fontSize={OUTER_SIZE} lineHeight={LINE_HEIGHT}>
      <text>inherits</text>
      <text color={EXPLICIT_COLOR} fontSize={EXPLICIT_SIZE}>explicit</text>
    </TextDefaults>
  ))
  let inherits = app.find({ text: "inherits" }).props
  expect(packed(inherits.color)).toBe(packed(OUTER_COLOR))
  expect(inherits.fontFamily).toBe("mono")
  expect(inherits.fontSize).toBe(OUTER_SIZE)
  expect(inherits.lineHeight).toBe(LINE_HEIGHT)
  let explicit = app.find({ text: "explicit" }).props
  expect(packed(explicit.color)).toBe(packed(EXPLICIT_COLOR))
  expect(explicit.fontSize).toBe(EXPLICIT_SIZE)
  expect(explicit.fontFamily).toBe("mono")
})

test("nested providers merge per key, and null clears a key to the engine default", async app => {
  await app.mount(() => (
    <TextDefaults color={OUTER_COLOR} fontFamily="mono" fontSize={OUTER_SIZE}>
      <TextDefaults fontSize={INNER_SIZE} color={null}>
        <text>inner</text>
      </TextDefaults>
    </TextDefaults>
  ))
  let inner = app.find({ text: "inner" }).props
  expect(inner.fontSize).toBe(INNER_SIZE)
  expect(inner.fontFamily).toBe("mono")
  expect(inner.color).toBeUndefined()
})

test("a provider change reaches the texts that do not set the key and skips those that do", async app => {
  let [color, setColor] = createSignal(OUTER_COLOR)
  let [size, setSize] = createSignal(OUTER_SIZE)
  await app.mount(() => (
    <TextDefaults color={color()} fontSize={size()}>
      <text>follows</text>
      <text color={EXPLICIT_COLOR}>claims color</text>
    </TextDefaults>
  ))
  setColor(NEXT_COLOR)
  setSize(NEXT_SIZE)
  await app.settle()
  let follows = app.find({ text: "follows" }).props
  expect(packed(follows.color)).toBe(packed(NEXT_COLOR))
  expect(follows.fontSize).toBe(NEXT_SIZE)
  let claims = app.find({ text: "claims color" }).props
  expect(packed(claims.color)).toBe(packed(EXPLICIT_COLOR))
  expect(claims.fontSize).toBe(NEXT_SIZE)
})

test("an explicit prop set back to undefined falls back to the default, and follows it from then on", async app => {
  let [explicit, setExplicit] = createSignal<number | undefined>(EXPLICIT_SIZE)
  let [size, setSize] = createSignal(OUTER_SIZE)
  await app.mount(() => (
    <TextDefaults fontSize={size()}>
      <text fontSize={explicit()}>sized</text>
    </TextDefaults>
  ))
  expect(app.find({ text: "sized" }).props.fontSize).toBe(EXPLICIT_SIZE)
  setExplicit(undefined)
  await app.settle()
  expect(app.find({ text: "sized" }).props.fontSize).toBe(OUTER_SIZE)
  setSize(NEXT_SIZE)
  await app.settle()
  expect(app.find({ text: "sized" }).props.fontSize).toBe(NEXT_SIZE)
})

// A span inherits its run style from its text in Rust; a default written
// on it would break that. Under a larger default size, a span inside a
// text of an explicit small size keeps the line as tall as the same text
// without a span.
test("a span is left to its text, and a d-text takes the defaults", async app => {
  let drawn = app.ref()
  await app.mount(() => (
    <TextDefaults fontSize={OUTER_SIZE} lineHeight={LINE_HEIGHT}>
      <text fontSize={INNER_SIZE}>
        with <span>a span</span>
      </text>
      <text fontSize={INNER_SIZE}>without a span</text>
      <view width={200} height={50}>
        <d-text ref={drawn}>drawn</d-text>
      </view>
    </TextDefaults>
  ))
  let withSpan = app.find({ kind: "text", text: "with a span" }).box
  let without = app.find({ text: "without a span" }).box
  expect(withSpan.height).toBe(without.height)
  expect(drawn.props.fontSize).toBe(OUTER_SIZE)
  expect(drawn.props.lineHeight).toBe(LINE_HEIGHT)
})

test("a portaled text keeps the defaults of where it was written", async app => {
  let [open, setOpen] = createSignal(false)
  await app.mount(() => (
    <view>
      <TextDefaults fontSize={OUTER_SIZE}>
        {/* A function child takes the condition's accessor, unread here. */}
        <Show when={open()}>{(_open) => createPortal(<text position="absolute">overlay</text>)}</Show>
      </TextDefaults>
    </view>
  ))
  setOpen(true)
  await app.settle()
  expect(app.find({ text: "overlay" }).props.fontSize).toBe(OUTER_SIZE)
})

// The keys a text reads back only when written (a plain text also reads
// back its weight, so fontWeight is not one of them).
const WRITTEN_ONLY = ["color", "fontFamily", "fontSize", "fontStyle", "lineHeight"]

test("with no provider a text gets no default key and textDefaults() is empty", async app => {
  let seen: object | undefined
  await app.mount(() => {
    seen = textDefaults()
    return <text>plain</text>
  })
  let plain = app.find({ text: "plain" }).props
  for (let key of WRITTEN_ONLY) expect(plain[key]).toBeUndefined()
  expect(seen).toEqual({})
})

test("textDefaults() reads the merged values at the calling owner", async app => {
  let seen: object | undefined
  let Probe = () => {
    seen = untrack(textDefaults)
    return null
  }
  await app.mount(() => (
    <TextDefaults fontFamily="mono" fontSize={OUTER_SIZE}>
      <TextDefaults fontSize={INNER_SIZE}>
        <Probe />
      </TextDefaults>
    </TextDefaults>
  ))
  expect(seen).toEqual({ fontFamily: "mono", fontSize: INNER_SIZE })
})

// The renderer reads the defaults untracked when it builds a text: a child
// expression and a control-flow callback are tracked or owned scopes, and a
// tracked read there would rebuild the text on every default change.
test("a default change rebuilds no text built in a child expression or a control-flow callback", async app => {
  let [size, setSize] = createSignal(OUTER_SIZE)
  let [visible] = createSignal(true)
  let builds = { expression: 0, callback: 0 }
  await app.mount(() => (
    <TextDefaults fontSize={size()}>
      {visible() ? <text ref={() => (builds.expression += 1)}>expression</text> : null}
      <Show when={visible()}>
        {(_shown) => {
          builds.callback += 1
          return <text>callback</text>
        }}
      </Show>
    </TextDefaults>
  ))
  expect(builds).toEqual({ expression: 1, callback: 1 })
  setSize(NEXT_SIZE)
  await app.settle()
  expect(builds).toEqual({ expression: 1, callback: 1 })
  expect(app.find({ text: "expression" }).props.fontSize).toBe(NEXT_SIZE)
  expect(app.find({ text: "callback" }).props.fontSize).toBe(NEXT_SIZE)
})

// Solid holds a provider's effect while its subtree waits for data, so the
// first value the effect applies need not be the one the texts were built
// with.
test("a default that changes while the subtree waits in a <Loading> reaches the texts built before it", async app => {
  let data = gate()
  let [color, setColor] = createSignal(OUTER_COLOR)
  let [explicit, setExplicit] = createSignal<string | undefined>(EXPLICIT_COLOR)
  await app.mount(() => {
    let loaded = createMemo(async () => {
      await data.opened
      return "loaded"
    })
    return (
      <view>
        <Loading fallback={<text>wait</text>}>
          <TextDefaults color={color()}>
            <text>static</text>
            <text color={explicit()}>handed back</text>
            <text>{loaded()}</text>
          </TextDefaults>
        </Loading>
      </view>
    )
  })
  setColor(NEXT_COLOR)
  setExplicit(undefined)
  await app.settle()
  data.open()
  await app.settle()
  for (let text of ["static", "handed back", "loaded"])
    expect(packed(app.find({ text }).props.color)).toBe(packed(NEXT_COLOR))
})

test("a text built during a held update follows a default that goes back before the update lands", async app => {
  let data = gate()
  let [color, setColor] = createSignal(OUTER_COLOR)
  let [waits, setWaits] = createSignal(false)
  let [explicit, setExplicit] = createSignal<string | undefined>(EXPLICIT_COLOR)
  await app.mount(() => {
    let loaded = createMemo(async () => {
      if (!waits()) return "first"
      await data.opened
      return "second"
    })
    return (
      <view>
        <TextDefaults color={color()}>
          <text>{loaded()}</text>
          <Show when={waits()}>
            <text>late</text>
            <text color={explicit()}>late, handed back</text>
          </Show>
        </TextDefaults>
      </view>
    )
  })
  await app.settle()
  setColor(NEXT_COLOR)
  setWaits(true)
  await app.settle()
  setExplicit(undefined)
  await app.settle()
  setColor(OUTER_COLOR)
  await app.settle()
  data.open()
  await app.settle()
  for (let text of ["second", "late", "late, handed back"])
    expect(packed(app.find({ text }).props.color)).toBe(packed(OUTER_COLOR))
})

// A size the tree refuses.
const REFUSED_SIZE = -5

test("a change the tree refuses halfway leaves no text on the refused values once they go back", async app => {
  let [color, setColor] = createSignal(OUTER_COLOR)
  let [size, setSize] = createSignal(OUTER_SIZE)
  await app.mount(() => (
    <TextDefaults color={color()} fontSize={size()}>
      <text>one</text>
      <text>two</text>
    </TextDefaults>
  ))
  setColor(NEXT_COLOR)
  setSize(REFUSED_SIZE)
  await app.settle()
  setColor(OUTER_COLOR)
  setSize(OUTER_SIZE)
  await app.settle()
  for (let text of ["one", "two"]) {
    let { props } = app.find({ text })
    expect(packed(props.color)).toBe(packed(OUTER_COLOR))
    expect(props.fontSize).toBe(OUTER_SIZE)
  }
})

test("withTextDefaults returns what it builds, builds it once, and leaves the siblings alone", async app => {
  let [size, setSize] = createSignal(OUTER_SIZE)
  let builds = 0
  let isElement = false
  await app.mount(() => {
    let inside = withTextDefaults(
      () => ({ fontSize: size() }),
      () => {
        builds += 1
        // A read in the callback itself is not tracked.
        size()
        return <text>inside</text>
      },
    )
    isElement = typeof inside === "object"
    return (
      <view>
        {inside}
        <text>beside</text>
      </view>
    )
  })
  expect(isElement).toBe(true)
  setSize(NEXT_SIZE)
  await app.settle()
  expect(app.find({ text: "inside" }).props.fontSize).toBe(NEXT_SIZE)
  expect(app.find({ text: "beside" }).props.fontSize).toBeUndefined()
  expect(builds).toBe(1)
})

test("a child expression that calls withTextDefaults is not run again by what the callback reads", async app => {
  let [size, setSize] = createSignal(OUTER_SIZE)
  let builds = 0
  let build = () => {
    builds += 1
    size()
    return <text>inside</text>
  }
  await app.mount(() => <view>{withTextDefaults(() => ({ fontSize: size() }), build)}</view>)
  setSize(NEXT_SIZE)
  await app.settle()
  expect(builds).toBe(1)
  expect(app.find({ text: "inside" }).props.fontSize).toBe(NEXT_SIZE)
})

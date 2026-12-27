// The components Window puts its content under the theme's text defaults:
// a raw <text> in it draws in the body role and the text color, and
// follows a theme switch. A Text with neither `color` nor `muted` takes the
// color of the nearest <TextDefaults>, so a provider on a filled surface
// recolors it; `null` clears a key to the engine default. The values are
// native text properties, so this is an app test. The other keys of a
// provider leave the components as the theme styles them.

import { test, expect } from "@solidrt/test"
import { createSignal, parseColor, Show } from "@solidrt/core"
import { Button, RichTextEditor, Text, TextDefaults, TextInput, Window, lightTheme, plainDocument, setTheme, theme, typeStyle } from "../src/index.ts"

let packed = (color: unknown) => parseColor(String(color))

// A body role no preset has, so a read of it names the switch.
const BODY_SIZE = 27
const BODY_LINE_HEIGHT = 1.25
const BODY_WEIGHT = 600

test("a raw text in a Window takes the theme's body style and text color, and follows a theme switch", async app => {
  await app.mount(() => (
    <Window>
      <text>raw</text>
    </Window>
  ))
  let raw = app.find({ text: "raw" }).props
  let body = typeStyle("body")
  expect(packed(raw.color)).toBe(packed(theme.color.text))
  expect(raw.fontSize).toBe(body.fontSize)
  expect(raw.lineHeight).toBe(body.lineHeight)
  expect(raw.fontWeight).toBe(body.fontWeight)

  setTheme(lightTheme)
  await app.settle()
  expect(packed(app.find({ text: "raw" }).props.color)).toBe(packed(lightTheme.color.text))

  setTheme({ text: { body: { size: BODY_SIZE, lineHeight: BODY_LINE_HEIGHT, weight: BODY_WEIGHT } } })
  await app.settle()
  let switched = app.find({ text: "raw" }).props
  expect(switched.fontSize).toBe(typeStyle("body").fontSize)
  expect(switched.lineHeight).toBe(BODY_LINE_HEIGHT)
  expect(switched.fontWeight).toBe(BODY_WEIGHT)
})

test("a Text without color or muted takes the provider's color; muted and color keep theirs", async app => {
  await app.mount(() => (
    <Window>
      <TextDefaults color={theme.color.onPrimary}>
        <Text>on fill</Text>
        <Text muted>muted</Text>
        <Text color="danger">danger</Text>
      </TextDefaults>
    </Window>
  ))
  expect(packed(app.find({ text: "on fill" }).props.color)).toBe(packed(theme.color.onPrimary))
  expect(packed(app.find({ text: "muted" }).props.color)).toBe(packed(theme.color.textMuted))
  expect(packed(app.find({ text: "danger" }).props.color)).toBe(packed(theme.color.danger))
})

test("a Text outside any provider keeps the theme text color", async app => {
  await app.mount(() => <Text>bare</Text>)
  expect(packed(app.find({ text: "bare" }).props.color)).toBe(packed(theme.color.text))
})

test("null clears a key of the Window's defaults for a subtree", async app => {
  await app.mount(() => (
    <Window>
      <TextDefaults fontSize={null} color={null}>
        <text>engine default</text>
      </TextDefaults>
    </Window>
  ))
  let raw = app.find({ text: "engine default" }).props
  expect(raw.fontSize).toBeUndefined()
  expect(raw.color).toBeUndefined()
  expect(raw.lineHeight).toBe(typeStyle("body").lineHeight)
})

test("a theme set in the same tick as the mount reaches a raw text", async app => {
  let mounted = app.mount(() => (
    <Window>
      <text>raw</text>
    </Window>
  ))
  setTheme(lightTheme)
  await mounted
  await app.settle()
  expect(packed(app.find({ text: "raw" }).props.color)).toBe(packed(lightTheme.color.text))
})

// Letter spacing of a size no label hides, px.
const SPACING = 4
// A narrow width, percent: the letters differ from those at 100.
const STRETCH = 75
// A line of text both fields show, wide enough to wrap when it is drawn
// wider than it was measured.
const LINE = "one two three"
const FIELD_WIDTH = 300

test("a provider's letter spacing, stretch and style leave the components as they are", async app => {
  let content = () => (
    <view alignItems="flex-start">
      <Text>a Text</Text>
      <Button>a Button</Button>
      <TextInput defaultValue={LINE} layout={{ width: FIELD_WIDTH }} />
      <RichTextEditor defaultValue={plainDocument(LINE)} layout={{ width: FIELD_WIDTH }} />
    </view>
  )
  let plain = app.ref()
  let styled = app.ref()
  let raw = app.ref()
  await app.mount(() => (
    <Window>
      <view ref={plain}>{content()}</view>
      <TextDefaults letterSpacing={SPACING} fontStretch={STRETCH} fontStyle="italic">
        <view ref={styled}>{content()}</view>
        <text ref={raw}>raw</text>
      </TextDefaults>
    </Window>
  ))
  await app.settle()
  let expected = plain.pixels()
  let actual = styled.pixels()
  expect(actual.width).toBe(expected.width)
  expect(actual.height).toBe(expected.height)
  expect(actual.data.every((byte, i) => byte === expected.data[i])).toBe(true)
  expect(raw.props.fontStyle).toBe("italic")
})

// The size a <TextDefaults> sets, and the one it changes to.
const FIRST_SIZE = 30
const SECOND_SIZE = 24

test("<TextDefaults> follows its props and its children, and nests", async app => {
  let [size, setSize] = createSignal(FIRST_SIZE)
  let [open, setOpen] = createSignal(false)
  await app.mount(() => (
    <view>
      <TextDefaults fontSize={size()} fontFamily="mono">
        <text>first</text>
        {open() ? <text>second</text> : null}
        <Show when={open()}>
          <TextDefaults fontFamily={null}>
            <text>nested</text>
          </TextDefaults>
        </Show>
      </TextDefaults>
      <text>beside</text>
    </view>
  ))
  expect(app.find({ text: "first" }).props.fontSize).toBe(FIRST_SIZE)
  setOpen(true)
  setSize(SECOND_SIZE)
  await app.settle()
  for (let text of ["first", "second", "nested"]) expect(app.find({ text }).props.fontSize).toBe(SECOND_SIZE)
  expect(app.find({ text: "first" }).props.fontFamily).toBe("mono")
  expect(app.find({ text: "nested" }).props.fontFamily).toBeUndefined()
  expect(app.find({ text: "beside" }).props.fontSize).toBeUndefined()
})

test("an error in a child of the Window is contained at the window, and the child recovers", async app => {
  let [user, setUser] = createSignal<{ name: string } | null>({ name: "Ann" })
  let card = (name: string) => <text>{name}</text>
  await app.mount(() => <Window>{card(user()!.name)}</Window>)
  setUser(null)
  await app.settle()
  expect(app.find({ text: "Something went wrong" }).exists).toBe(false)
  expect(app.find({ text: "Ann" }).exists).toBe(true)
  setUser({ name: "Bob" })
  await app.settle()
  expect(app.find({ text: "Bob" }).props.fontSize).toBe(typeStyle("body").fontSize)
})

test("a function child of <TextDefaults>, and a component that returns one, take the defaults", async app => {
  let Late = () => (() => <text>late</text>) as any
  await app.mount(() => (
    <view>
      <TextDefaults fontSize={FIRST_SIZE}>{() => <text>alone</text>}</TextDefaults>
      <TextDefaults fontSize={FIRST_SIZE}>
        <text>beside</text>
        {() => <text>among others</text>}
        <Late />
      </TextDefaults>
    </view>
  ))
  for (let text of ["alone", "beside", "among others", "late"])
    expect(app.find({ text }).props.fontSize).toBe(FIRST_SIZE)
})

test("a child of <TextDefaults> that throws at mount leaves the elements around it", async app => {
  let broken = (): any => {
    throw new Error("Child failed on purpose")
  }
  await app.mount(() => (
    <view>
      <text>before</text>
      <TextDefaults fontSize={FIRST_SIZE}>
        <text>beside</text>
        {broken()}
      </TextDefaults>
      <text>after</text>
    </view>
  ))
  await app.settle()
  expect(app.find({ text: "Something went wrong" }).exists).toBe(false)
  for (let text of ["before", "after"]) expect(app.find({ text }).exists).toBe(true)
})

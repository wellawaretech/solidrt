// The hidden types of TextInput (password, pin): what the field draws, the
// caret and the clipboard on it, `revealed`, and `endContent`, the place of
// the button that toggles it.

import { test, expect, type Locator } from "@solidrt/test"
import { createSignal, focusedNode, setFocus, startTextInput, textInputActive } from "@solidrt/core"
import { createFocusNav, Pressable, ScrollView, Text, TextInput } from "../src/index.ts"

const FIELD_WIDTH = 240
const DOT = "\u2022"
const FAMILY = "\u{1F468}\u200D\u{1F469}\u200D\u{1F467}"
const CLIPBOARD = { text: "what it held before" }

// A caret position the tests check to within a pixel of rounding.
const PIXEL = 1

function viewportOf(root: Locator): Locator {
  let clips = root.findAll({ kind: "view" }).filter(view => view.props.overflow === "hidden")
  expect(clips.length).toBe(1)
  return clips[0]!
}

test("a password draws one dot per character and never its text", async app => {
  let [value, setValue] = createSignal("s3cret")
  let root = await app.mount(() => (
    <TextInput autoFocus type="password" value={value()} onInput={setValue} layout={{ width: FIELD_WIDTH }} />
  ))
  await app.settle()
  expect(app.find({ text: DOT.repeat(6) }).visible).toBe(true)
  await app.type(FAMILY)
  await app.settle()
  expect(value()).toBe("s3cret" + FAMILY)
  expect(app.find({ text: DOT.repeat(7) }).visible).toBe(true)
  let outline = root.outline({ props: true })
  expect(outline).toContain(DOT)
  expect(outline).not.toContain("s3cret")
  expect(outline).not.toContain(FAMILY)
  // Backspace takes the whole emoji.
  await app.key("Backspace")
  expect(value()).toBe("s3cret")
})

test("a pin is hidden, and a number is not", async app => {
  await app.mount(() => (
    <view flexDirection="column">
      <TextInput type="pin" value="1234" />
      <TextInput type="number" value="567" />
    </view>
  ))
  expect(app.find({ text: DOT.repeat(4) }).visible).toBe(true)
  expect(app.find({ text: "567" }).visible).toBe(true)
})

test("a tap puts the caret between the dots it lands on", async app => {
  let [value, setValue] = createSignal("i" + FAMILY + "Wi")
  let root = await app.mount(() => (
    <TextInput type="password" value={value()} onInput={setValue} layout={{ width: FIELD_WIDTH }} />
  ))
  let dots = app.find({ text: DOT.repeat(4) }).box
  let viewport = viewportOf(root).box
  // After the second dot, the emoji's. The box is one pixel wider than the ink.
  await app.tap({ x: viewport.x + (dots.width - PIXEL) / 2 + PIXEL, y: viewport.y + viewport.height / 2 })
  await app.type("x")
  expect(value()).toBe("i" + FAMILY + "xWi")
})

test("copy and cut leave the clipboard and the hidden text as they were", async app => {
  let [value, setValue] = createSignal("s3cret")
  let [revealed, setRevealed] = createSignal(false)
  let above: string[] = []
  await app.mount(() => (
    <view onKeyDown={e => above.push(e.key)}>
      <TextInput autoFocus type="password" revealed={revealed()} value={value()} onInput={setValue} />
    </view>
  ))
  await app.settle()
  app.setClipboard(CLIPBOARD)
  await app.key("a", { ctrl: true })
  await app.key("c", { ctrl: true })
  await app.key("x", { ctrl: true })
  await app.settle()
  expect(app.clipboard()).toEqual(CLIPBOARD)
  expect(value()).toBe("s3cret")
  expect(above).toEqual([])

  // Paste works on the hidden text.
  await app.key("v", { ctrl: true })
  await app.settle()
  expect(value()).toBe(CLIPBOARD.text)

  // Revealed, copy works.
  setRevealed(true)
  setValue("shown")
  await app.key("a", { ctrl: true })
  await app.key("c", { ctrl: true })
  await app.settle()
  expect(app.clipboard()).toEqual({ text: "shown" })
})

test("revealing keeps the caret in its place in the text", async app => {
  let [value, setValue] = createSignal("ab" + FAMILY + "cd")
  let [revealed, setRevealed] = createSignal(false)
  await app.mount(() => (
    <TextInput autoFocus type="password" revealed={revealed()} value={value()} onInput={setValue} />
  ))
  await app.settle()
  startTextInput()
  await app.key("ArrowLeft")
  await app.key("ArrowLeft")
  setRevealed(true)
  await app.settle()
  expect(app.find({ text: "ab" + FAMILY + "cd" }).visible).toBe(true)
  await app.type("1")
  setRevealed(false)
  await app.settle()
  expect(app.findAll({ text: "ab" }).length).toBe(0)
  await app.type("2")
  expect(value()).toBe("ab" + FAMILY + "12cd")
})

test("a hidden type with multiline throws", async app => {
  let error = await app.mountFails(() => <TextInput type="password" multiline />)
  expect(error.message).toContain("multiline")
})

// A field with a button in its end content that toggles `revealed`.
function RevealField(props: { onSubmit?: () => void; autoFocus?: boolean; buttonRef?: (n: { id: number }) => void }) {
  let [revealed, setRevealed] = createSignal(false)
  return (
    <TextInput
      type="password"
      autoFocus={props.autoFocus}
      defaultValue="s3cret"
      revealed={revealed()}
      onSubmit={props.onSubmit}
      layout={{ width: FIELD_WIDTH }}
      endContent={
        <Pressable focusable ref={props.buttonRef} onPress={() => setRevealed(shown => !shown)}>
          <Text>{revealed() ? "Hide" : "Show"}</Text>
        </Pressable>
      }
    />
  )
}

test("a press on the end content keeps the field's focus and session", async app => {
  await app.mount(() => <RevealField autoFocus />)
  await app.settle()
  startTextInput()
  let field = focusedNode()
  expect(field).not.toBe(null)
  expect(textInputActive()).toBe(true)
  await app.tap(app.find({ text: "Show" }))
  expect(focusedNode()).toBe(field)
  expect(textInputActive()).toBe(true)
  expect(app.find({ text: "s3cret" }).visible).toBe(true)
  await app.tap(app.find({ text: "Hide" }))
  expect(focusedNode()).toBe(field)
  expect(app.findAll({ text: "s3cret" }).length).toBe(0)
})

test("a press on the end content does not focus the field", async app => {
  await app.mount(() => <RevealField />)
  await app.tap(app.find({ text: "Show" }))
  expect(focusedNode()).toBe(null)
  expect(app.find({ text: "s3cret" }).visible).toBe(true)
})

test("a press on the end content does not start a session or blur another field", async app => {
  await app.mount(() => <RevealField autoFocus />)
  await app.settle()
  let field = focusedNode()
  expect(textInputActive()).toBe(false)
  await app.tap(app.find({ text: "Show" }))
  expect(app.find({ text: "s3cret" }).visible).toBe(true)
  expect(focusedNode()).toBe(field)
  expect(textInputActive()).toBe(false)
  // The text itself does start it.
  await app.tap(app.find({ text: "s3cret" }))
  expect(textInputActive()).toBe(true)
})

test("a press on the end content leaves another field its focus", async app => {
  await app.mount(() => (
    <view flexDirection="column">
      <TextInput autoFocus defaultValue="other" />
      <RevealField />
    </view>
  ))
  await app.settle()
  startTextInput()
  let other = focusedNode()
  await app.tap(app.find({ text: "Show" }))
  expect(focusedNode()).toBe(other)
  expect(textInputActive()).toBe(true)
})

test("a key whose control moves the focus back to the field is not the field's", async app => {
  let submits: string[] = []
  let field: { id: number } | undefined
  let button: { id: number } | undefined
  let [value, setValue] = createSignal("abc")
  await app.mount(() => (
    <TextInput
      ref={n => (field = n)}
      value={value()}
      onInput={setValue}
      onSubmit={v => submits.push(v)}
      endContent={
        <view
          focusable
          width={20}
          height={20}
          ref={(n: { id: number }) => (button = n)}
          onKeyDown={() => {
            setValue("")
            setFocus(field!.id)
            startTextInput()
          }}
        />
      }
    />
  ))
  setFocus(button!.id)
  await app.key("Enter")
  expect(submits).toEqual([])
  expect(focusedNode()).toBe(field!.id)
  expect(value()).toBe("")
})

test("a remote moves from the field to its button and presses it", async app => {
  let button: { id: number } | undefined
  function Screen() {
    let nav = createFocusNav()
    return (
      <view {...nav.handlers}>
        <RevealField autoFocus buttonRef={n => (button = n)} />
      </view>
    )
  }
  await app.mount(() => <Screen />)
  await app.settle()
  await app.key("ArrowRight")
  expect(focusedNode()).toBe(button!.id)
  await app.key("Enter")
  await app.settle()
  expect(app.find({ text: "s3cret" }).visible).toBe(true)
})

test("a drag that starts on the end content scrolls the list around it", async app => {
  let presses = 0
  await app.mount(() => (
    <ScrollView layout={{ width: FIELD_WIDTH, height: 100 }}>
      <TextInput endContent={<Pressable onPress={() => presses++}><Text>End</Text></Pressable>} />
      <view height={400} />
    </ScrollView>
  ))
  let end = app.find({ text: "End" })
  let before = end.box
  let from = { x: before.x + before.width / 2, y: before.y + before.height / 2 }
  await app.drag(from, { x: from.x, y: from.y - 60 }, { pointerType: "touch" })
  expect(end.box.y).toBeLessThan(before.y)
  expect(presses).toBe(0)
})

test("a string or a number at the end is text", async app => {
  await app.mount(() => (
    <view flexDirection="column">
      <TextInput type="number" value="72" endContent="kg" />
      <TextInput type="number" value="5" endContent={0} />
    </view>
  ))
  expect(app.find({ text: "kg" }).box.width).toBeGreaterThan(0)
  expect(app.find({ text: "0" }).box.width).toBeGreaterThan(0)
  // A unit is a label of the field: a tap on it is a tap on the field.
  await app.tap(app.find({ text: "kg" }))
  expect(focusedNode()).not.toBe(null)
  expect(textInputActive()).toBe(true)
})

test("a disabled field's end content still works", async app => {
  let presses = 0
  await app.mount(() => (
    <TextInput disabled defaultValue="a" endContent={<Pressable onPress={() => presses++}><Text>End</Text></Pressable>} />
  ))
  await app.tap(app.find({ text: "End" }))
  expect(presses).toBe(1)
  expect(focusedNode()).toBe(null)
})

test("Enter on a control in the end content does not submit", async app => {
  let submits = 0
  let button: { id: number } | undefined
  await app.mount(() => <RevealField onSubmit={() => submits++} buttonRef={n => (button = n)} />)
  setFocus(button!.id)
  await app.key("Enter")
  expect(submits).toBe(0)
  expect(focusedNode()).toBe(button!.id)
})

test("end content that comes and goes leaves the text and its row alone", async app => {
  let [value, setValue] = createSignal("")
  let root = await app.mount(() => (
    <TextInput
      autoFocus
      value={value()}
      onInput={setValue}
      layout={{ width: FIELD_WIDTH }}
      endContent={value().length > 0 && <Text>Clear</Text>}
    />
  ))
  await app.settle()
  let viewport = viewportOf(root)
  let empty = viewport.box
  await app.type("abc")
  await app.settle()
  expect(viewport.box.x).toBe(empty.x)
  expect(viewport.box.width).toBeLessThan(empty.width)
  let clear = app.find({ text: "Clear" }).box
  expect(clear.x).toBeGreaterThan(viewport.box.x + viewport.box.width)
  setValue("")
  await app.settle()
  expect(viewport.box).toEqual(empty)
})
